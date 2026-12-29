//! The bell (D161): long actions as tasks with live steps, and alerts, each
//! shown to whoever started it and to anyone holding the permission it needs.

use super::perms::{elevated_admin, user_in, web};
use super::*;
use crate::events::Event;
use crate::netctl::NetdResponse;
use crate::perm::{OPERATOR, SECURITY_OFFICER, SYSTEM_ADMIN};
use axum::http::StatusCode as S;
use serde_json::json;

const PW: &str = "user-password-1";

/// A helper whose remote-access switch takes a while (cloudflared downloading on
/// a Pi Zero W) and reports a step meanwhile.
fn slow_tunnel(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match (r["cmd"].as_str(), r["action"].as_str()) {
        (Some("tunnel"), Some("on")) => {
            std::thread::sleep(Duration::from_millis(1500));
            NetdResponse::ok(json!({ "connected": true, "message": "the tunnel is connected to Cloudflare" }))
        }
        (Some("progress"), _) => NetdResponse::ok(json!({ "step": "Downloading cloudflared 2026.12.2", "progress": 40 })),
        (Some("tunnel"), _) => NetdResponse::ok(json!({ "running": true, "connected": true })),
        _ => NetdResponse::ok(json!({})),
    })
}

/// As [`slow_tunnel`], but the switch ends when the test says so (or after a
/// minute), so a slow machine cannot end the task before its step is seen.
fn held_tunnel(name: &str) -> (FakeNetd, std::sync::mpsc::Sender<()>) {
    let (end, ended) = std::sync::mpsc::channel::<()>();
    let ended = std::sync::Mutex::new(ended);
    let n = FakeNetd::start(name, move |r| match (r["cmd"].as_str(), r["action"].as_str()) {
        (Some("tunnel"), Some("on")) => {
            let _ = ended.lock().unwrap().recv_timeout(Duration::from_secs(60));
            NetdResponse::ok(json!({ "connected": true, "message": "the tunnel is connected to Cloudflare" }))
        }
        (Some("progress"), _) => NetdResponse::ok(json!({ "step": "Downloading cloudflared 2026.12.2", "progress": 40 })),
        (Some("tunnel"), _) => NetdResponse::ok(json!({ "running": true, "connected": true })),
        _ => NetdResponse::ok(json!({})),
    });
    (n, end)
}

fn on() -> Value {
    json!({ "enabled": true, "host": "kvm.example.com", "token": "made-up-token-for-the-bell-test" })
}

/// The bell's items for this session.
async fn bell(h: &Http) -> Vec<Value> {
    let r = h.get("/api/notices").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    r.json["items"].as_array().cloned().unwrap_or_default()
}

async fn item(h: &Http, id: i64) -> Option<Value> {
    bell(h).await.into_iter().find(|n| n["id"] == id)
}

/// Wait until `id` has left "running" for `h`.
async fn finished(h: &Http, id: i64) -> Value {
    for _ in 0..200 {
        if let Some(n) = item(h, id).await
            && n["state"] != "running"
        {
            return n;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("task {id} did not finish");
}

/// Turning remote access on answers at once with a task. The starter and other
/// security managers see it running, with the helper's step, then its result;
/// an operator (no security permission) never sees it. The audit trail has the
/// outcome as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_action_is_a_task_seen_by_who_may_see_it() {
    let (n, end) = held_tunnel("bell-task");
    let (app, _rx, dir) = test_app_netd("bell-task", &n);
    let a = elevated_admin(&app).await;
    user_in(&app, &a, "sec", &[SECURITY_OFFICER.id]).await;
    user_in(&app, &a, "ops", &[OPERATOR.id]).await;
    user_in(&app, &a, "sys", &[SYSTEM_ADMIN.id]).await;

    let t0 = Instant::now();
    let r = a.post("/api/tunnel", on()).await;
    assert_eq!(r.status, S::ACCEPTED, "{}", r.json);
    assert!(t0.elapsed() < Duration::from_millis(1000), "the request does not wait for the helper");
    let id = r.json["task"].as_i64().expect("a task id");

    let mine = item(&a, id).await.expect("the starter sees the task");
    assert_eq!((mine["kind"].clone(), mine["state"].clone()), (json!("task"), json!("running")), "{mine}");
    assert!(mine["title"].as_str().unwrap().contains("Remote access"), "{mine}");
    assert_eq!(mine["actor"], "admin");
    // The helper runs on its own thread: a loaded test machine can take a while.
    eventually("the helper's step reaches the bell", 30, || {
        app.db.notice(id).ok().flatten().is_some_and(|n| n.step == "Downloading cloudflared 2026.12.2" && n.progress == Some(40))
    })
    .await;

    let sec = web(&app, "sec", PW).await;
    assert!(item(&sec, id).await.is_some(), "a security officer may see remote-access work");
    let ops = web(&app, "ops", PW).await;
    assert!(bell(&ops).await.is_empty(), "an operator sees nothing");
    let sys = web(&app, "sys", PW).await;
    assert!(item(&sys, id).await.is_none(), "a system admin without SecurityManage does not see it");

    end.send(()).unwrap();
    let done = finished(&a, id).await;
    assert_eq!(done["state"], "ok", "{done}");
    assert!(done["result"].as_str().unwrap().contains("connected"), "{done}");
    assert!(done["finished"].as_i64().unwrap() >= done["created"].as_i64().unwrap());
    assert!(crate::tunnel::enabled(&app), "the setting follows the helper's answer");
    let audit: Vec<_> = app.db.audit_list(0, None, "tunnel.on").unwrap().into_iter().map(|r| r.result).collect();
    assert_eq!(audit, ["ok"]);
    assert!(
        !format!("{:?}", app.db.audit_list(0, None, "").unwrap()).contains("made-up-token"),
        "the token reaches neither the bell nor the audit trail"
    );
    assert!(!format!("{:?}", bell(&a).await).contains("made-up-token"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A second press while the first runs gets the running task back instead of
/// starting another (the cause of 1.0.18's "os error 2" on the Pi Zero W).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pressing_again_while_it_runs_returns_the_same_task() {
    let n = slow_tunnel("bell-twice");
    let (app, _rx, dir) = test_app_netd("bell-twice", &n);
    let a = elevated_admin(&app).await;
    let first = a.post("/api/tunnel", on()).await.json["task"].as_i64().unwrap();
    let r = a.post("/api/tunnel", on()).await;
    assert_eq!(r.status, S::ACCEPTED, "{}", r.json);
    assert_eq!(r.json["task"].as_i64(), Some(first), "{}", r.json);
    finished(&a, first).await;
    assert_eq!(n.sent("tunnel").iter().filter(|r| r["action"] == "on").count(), 1, "the helper was asked once");
    let _ = std::fs::remove_dir_all(dir);
}

async fn unread(h: &Http) -> i64 {
    h.get("/api/status").await.json["notices"]["unread"].as_i64().unwrap()
}

/// Read and dismissed are each user's own; nobody can mark what they may not see.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn read_and_dismiss_are_per_user() {
    let n = slow_tunnel("bell-marks");
    let (app, _rx, dir) = test_app_netd("bell-marks", &n);
    let a = elevated_admin(&app).await;
    user_in(&app, &a, "sec", &[SECURITY_OFFICER.id]).await;
    user_in(&app, &a, "ops", &[OPERATOR.id]).await;
    let id = a.post("/api/tunnel", on()).await.json["task"].as_i64().unwrap();
    finished(&a, id).await;
    let sec = web(&app, "sec", PW).await;
    let ops = web(&app, "ops", PW).await;
    assert_eq!((unread(&a).await, unread(&sec).await, unread(&ops).await), (1, 1, 0));

    assert_eq!(a.post("/api/notices/read", json!({ "ids": [id] })).await.status, S::OK);
    assert_eq!((unread(&a).await, unread(&sec).await), (0, 1));
    assert_eq!(item(&a, id).await.unwrap()["read"], true);

    assert_eq!(a.post("/api/notices/dismiss", json!({ "ids": [id] })).await.status, S::OK);
    assert!(item(&a, id).await.is_none(), "dismissed for the admin");
    assert!(item(&sec, id).await.is_some(), "still there for the security officer");

    let r = ops.post("/api/notices/dismiss", json!({ "ids": [id] })).await;
    assert_eq!(r.status, S::NOT_FOUND, "an operator cannot touch what they may not see: {}", r.json);
    let r = ops.post("/api/notices/read", json!({ "ids": [id] })).await;
    assert_eq!(r.status, S::NOT_FOUND);

    assert_eq!(sec.post("/api/notices/dismiss", json!({ "all": true })).await.status, S::OK);
    assert!(bell(&sec).await.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// Important warnings and errors become alerts for the people who handle them;
/// the same alert again counts up instead of adding an item, and routine
/// warnings (an unstable HDMI input) stay out of the bell.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn important_events_become_alerts_for_those_who_handle_them() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    user_in(&app, &a, "sec", &[SECURITY_OFFICER.id]).await;
    user_in(&app, &a, "ops", &[OPERATOR.id]).await;
    let ev = |level: &str, source: &str, message: &str| Event {
        ts: crate::events::now_ms(),
        level: level.into(),
        source: source.into(),
        message: message.into(),
    };
    crate::bell::start(app.clone(), &[]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    app.events.push(ev("WARN", "monitor", "input unstable: no frame for 805 ms. Clients hold the last frame"));
    app.events.push(ev("WARN", "tunnel", "remote access: the tunnel lost its connection to Cloudflare"));
    app.events.push(ev("WARN", "health", "health: Storage nearly full: 95% of / used"));
    app.events.push(ev("WARN", "health", "health: Storage nearly full: 96% of / used"));
    let sec = web(&app, "sec", PW).await;
    let ops = web(&app, "ops", PW).await;
    eventually("two alerts stored", 30, || app.db.notices_all().map(|v| v.len() == 2).unwrap_or(false)).await;

    let titles = |v: Vec<Value>| v.into_iter().map(|n| n["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let s = titles(bell(&sec).await);
    assert!(s.iter().any(|t| t.contains("tunnel lost its connection")), "{s:?}");
    assert!(s.iter().any(|t| t.contains("Storage nearly full")), "{s:?}");
    let o = titles(bell(&ops).await);
    assert!(o.iter().any(|t| t.contains("Storage nearly full")), "operators watch the dashboard: {o:?}");
    assert!(!o.iter().any(|t| t.contains("tunnel")), "remote access is for security managers: {o:?}");
    assert!(!s.iter().chain(o.iter()).any(|t| t.contains("input unstable")), "routine warnings stay out");
    let disk = bell(&sec).await.into_iter().find(|n| n["title"].as_str().unwrap().contains("Storage")).unwrap();
    assert_eq!((disk["kind"].clone(), disk["state"].clone(), disk["count"].clone()), (json!("alert"), json!("warn"), json!(2)), "{disk}");
    assert!(disk["title"].as_str().unwrap().contains("96%"), "the newest wording is kept: {disk}");
}

/// The database and the audit trail are checked before the bell listens. What this start
/// found reaches the bell all the same, for the people who handle it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn errors_of_the_start_reach_the_bell() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    user_in(&app, &a, "sec", &[SECURITY_OFFICER.id]).await;
    user_in(&app, &a, "sys", &[SYSTEM_ADMIN.id]).await;
    let ev = |level: &str, source: &str, message: &str| Event {
        ts: crate::events::now_ms(),
        level: level.into(),
        source: source.into(),
        message: message.into(),
    };
    app.events.push(ev("error", "db", "database tapkvm.db failed verification"));
    app.events.push(ev("error", "tapkvm_server", crate::AUDIT_BROKEN));
    app.events.push(ev("warn", "tls", "a warning of each start stays in the log"));
    let start = app.events.take_start_errors();
    assert_eq!(start.len(), 2);
    crate::bell::start(app.clone(), &start);
    app.events.push(ev("error", "db", "later"));
    assert!(app.events.take_start_errors().is_empty(), "only the start");
    let titles = |v: Vec<Value>| v.into_iter().map(|n| n["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let sys = titles(bell(&web(&app, "sys", PW).await).await);
    let sec = titles(bell(&web(&app, "sec", PW).await).await);
    assert!(sys.iter().any(|t| t.contains("failed verification")), "{sys:?}");
    assert!(sec.iter().any(|t| t.starts_with("audit trail")), "{sec:?}");
    assert!(!sec.iter().any(|t| t.contains("failed verification")), "{sec:?}");
}

/// A scheduled job that fails is an alert for whoever may run that job; a job
/// started from the page is a task of its starter.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn jobs_reach_the_bell() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    user_in(&app, &a, "ops", &[OPERATOR.id]).await;
    crate::jobs::record(&app, "update_check", false, "GitHub did not answer", 10, "schedule");
    let alerts = bell(&a).await;
    assert!(
        alerts.iter().any(|n| n["kind"] == "alert" && n["title"].as_str().unwrap().contains("Look for updates") && n["state"] == "error"),
        "{alerts:?}"
    );
    let ops = web(&app, "ops", PW).await;
    assert!(bell(&ops).await.is_empty(), "update checks are for system managers");

    let r = a.post("/api/jobs/health/run", json!({})).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let id = r.json["task"].as_i64().expect("a task for the run");
    let n = finished(&a, id).await;
    assert_eq!(n["kind"], "task");
    assert!(n["title"].as_str().unwrap().contains("health"), "{n}");
}

/// Finished items go after 30 days or past the newest 200; running tasks stay.
/// A task left running by a restart is marked interrupted at start.
#[tokio::test]
async fn retention_and_restarts() {
    let (app, _rx) = test_app();
    let db = &app.db;
    let now = crate::events::now_ms();
    let running = db.notice_task("admin", "system.manage", "Restore a backup", "#system").unwrap();
    let old = db.notice_alert("system.manage", "error", "an old problem", "old").unwrap();
    db.notice_backdate(old, now - 31 * 86_400_000).unwrap();
    for i in 0..205 {
        db.notice_alert("system.manage", "warn", &format!("problem {i}"), &format!("k{i}")).unwrap();
    }
    db.notices_prune(now, 30, 200).unwrap();
    let all = db.notices_all().unwrap();
    assert!(all.iter().all(|n| n.id != old), "older than 30 days: gone");
    assert!(all.iter().any(|n| n.id == running), "a running task is never pruned");
    assert_eq!(all.iter().filter(|n| n.state != "running").count(), 200);

    db.notices_interrupted().unwrap();
    let r = db.notice(running).unwrap().unwrap();
    assert_eq!(r.state, "failed");
    assert!(r.result.contains("restarted"), "{}", r.result);
}

/// SQLite gives the number of a deleted user to the next one, and a name can be used again.
/// Neither gives the new person the bell of the old one.
#[tokio::test]
async fn a_new_account_does_not_get_the_bell_of_a_deleted_one() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let alert = app.db.notice_alert("system.manage", "warn", "The storage is full", "storage").unwrap();
    for by_page in [true, false] {
        let old = user_in(&app, &a, "sam", &[SYSTEM_ADMIN.id]).await;
        let h = web(&app, "sam", PW).await;
        assert_eq!(h.post("/api/notices/dismiss", json!({ "ids": [alert] })).await.status, S::OK);
        assert!(item(&h, alert).await.is_none(), "sam dismissed it");
        let task = app.db.notice_task("sam", "security.manage", "Turn remote access on", "").unwrap();
        app.db.notice_finish(task, false, "a secret detail").unwrap();
        if by_page {
            assert_eq!(a.req("DELETE", &format!("/api/users/{old}"), None).await.status, S::OK);
        } else {
            let c = crate::control::Ctl::UserDel { name: "SAM".into() };
            crate::control::execute(&app.db, Some(&app), c).await.unwrap();
        }
        // The same number, another person: the alert is new for them.
        assert_eq!(user_in(&app, &a, "carol", &[SYSTEM_ADMIN.id]).await, old, "the number is used again");
        let carol = web(&app, "carol", PW).await;
        assert_eq!(item(&carol, alert).await.expect("the alert")["read"], false);
        // The same name, with fewer rights: the tasks of the first sam stay hidden.
        user_in(&app, &a, "sam", &[OPERATOR.id]).await;
        let sam = web(&app, "sam", PW).await;
        assert!(item(&sam, task).await.is_none(), "the task of another person");
        assert!(item(&a, task).await.is_some(), "a security manager still sees it");
        for n in ["sam", "carol"] {
            let id = app.db.user_by_name(n).unwrap().unwrap().id;
            app.db.delete_user(id).unwrap();
        }
    }
}

/// Marks that an older version left behind go with the next clean-up.
#[test]
fn marks_of_accounts_that_are_gone_are_removed() {
    let db = crate::db::Db::open_in_memory().unwrap();
    let u = db.create_user("anna", "h", "admin", "").unwrap();
    let id = db.notice_alert("system.manage", "warn", "x", "x").unwrap();
    db.notices_mark(u, &[id], true).unwrap();
    db.notices_mark(77, &[id], true).unwrap();
    db.notices_prune(crate::events::now_ms(), 30, 200).unwrap();
    assert_eq!(db.query_one_string("SELECT group_concat(user_id) || '' FROM notice_marks").unwrap(), u.to_string());
}
