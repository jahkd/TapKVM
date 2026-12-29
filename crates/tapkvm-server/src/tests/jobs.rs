//! Jobs, automations (D100), Lynis reports (D101) and hardening kept in
//! place (D102), through the API, against a fake root helper.

use super::*;
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;

async fn admin(app: &Arc<App>) -> Http {
    let mut h = Http::new(app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    h
}

fn audited(app: &App, action: &str, target: &str) -> bool {
    app.db.audit_list(100, None, "").unwrap().iter().any(|r| r.action == action && r.target.starts_with(target))
}

/// Root helper that knows the requests these features send.
fn netd(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("package_updates") => NetdResponse::ok(json!({ "pm": "apt", "updates": [{ "name": "openssl", "version": "3.5.1-1" }] })),
        Some("compliance_fix") => NetdResponse::ok(json!({ "message": "applied" })),
        Some("hardening_reapply") => NetdResponse::ok(json!({ "reapplied": [{ "id": "ssh_harden", "ok": true, "result": "put back" }] })),
        Some("lynis_delete") => NetdResponse::ok(json!({ "deleted": r["id"] })),
        _ => NetdResponse::ok(json!({})),
    })
}

#[tokio::test]
async fn job_schedules_are_validated_and_audited() {
    let n = netd("jobs-sched");
    let (app, _rx, dir) = test_app_netd("jobs-sched", &n);
    let a = admin(&app).await;
    let list = a.get("/api/jobs").await.json;
    let ids: Vec<&str> = list["jobs"].as_array().unwrap().iter().map(|j| j["id"].as_str().unwrap()).collect();
    for id in ["packages", "lynis_update", "lynis_scan", "hardening", "backup", "time_sync", "log_prune", "save_to_sd", "firewall_check"] {
        assert!(ids.contains(&id), "{id} is listed");
    }
    // A security job's schedule is a security change: elevation first.
    let r = a.post("/api/jobs/packages", json!({ "every": "weekly" })).await;
    assert_eq!(r.json["code"], "elevation_required", "{}", r.json);
    assert_eq!(a.post("/api/automations/clock_browser", json!({ "on": false })).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/automations/black_picture", json!({ "on": false })).await.status, S::OK, "an ordinary automation");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/automations/clock_browser", json!({ "on": false })).await.status, S::OK);
    let r = a.post("/api/jobs/packages", json!({ "every": "weekly" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(r.json["schedule"], "weekly");
    assert!(audited(&app, "job.schedule", "packages: weekly"));
    assert_eq!(a.post("/api/jobs/packages", json!({ "every": "hourly" })).await.status, S::BAD_REQUEST, "not a choice for this job");
    assert_eq!(a.post("/api/jobs/backup", json!({ "every": "daily" })).await.status, S::BAD_REQUEST, "timed on its own page");
    assert_eq!(a.post("/api/jobs/nope", json!({ "every": "daily" })).await.status, S::NOT_FOUND);
    // Bookkeeping can't be written through the settings path.
    assert!(crate::config_schema::validate("job.packages.last", "1").is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn package_check_runs_as_a_job_and_the_page_shows_its_result() {
    let n = netd("jobs-pkg");
    let (app, _rx, dir) = test_app_netd("jobs-pkg", &n);
    let a = admin(&app).await;
    // Opening the page doesn't ask the root helper anything (D100).
    let before = a.get("/api/system/packages").await.json;
    assert!(before["checked"].is_null());
    assert!(n.sent("package_updates").is_empty(), "no check on page load");
    assert_eq!(a.post("/api/jobs/packages/run", json!({})).await.status, S::OK);
    eventually("job finished", 10, || crate::jobs::view(&app, crate::jobs::find("packages").unwrap())["last"].is_i64()).await;
    assert_eq!(n.sent("package_updates")[0]["refresh"], true, "the job refreshes the lists");
    let after = a.get("/api/system/packages").await.json;
    assert_eq!(after["updates"][0]["name"], "openssl");
    assert!(after["checked"].is_i64());
    let j = crate::jobs::view(&app, crate::jobs::find("packages").unwrap());
    assert_eq!(j["ok"], true);
    assert_eq!(j["result"], "1 update available");
    assert_eq!(j["history"][0]["by"], "admin");
    assert!(audited(&app, "job.run", "packages"));
    assert_eq!(a.post("/api/jobs/log_prune/run", json!({})).await.status, S::BAD_REQUEST, "runs by itself");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn automation_switches_are_audited_and_only_switches_switch() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    let list = a.get("/api/automations").await.json;
    let bp = list["automations"].as_array().unwrap().iter().find(|x| x["id"] == "black_picture").unwrap().clone();
    assert_eq!((bp["on"].clone(), bp["switch"].clone()), (json!(true), json!(true)));
    let r = a.post("/api/automations/black_picture", json!({ "on": false })).await;
    assert_eq!(r.status, S::OK);
    assert_eq!(r.json["on"], false);
    assert!(!app.setting_bool("auto.black_picture", true));
    assert!(audited(&app, "automation.set", "black_picture: off"));
    assert_eq!(a.post("/api/automations/hdmi_rate", json!({ "on": false })).await.status, S::BAD_REQUEST, "set on its own page");
    assert_eq!(a.post("/api/automations/wifi_watchdog", json!({ "on": false })).await.status, S::BAD_REQUEST, "always on");
}

#[tokio::test]
async fn applied_hardening_is_remembered_and_put_back_with_an_audit_entry() {
    let n = netd("hardening");
    let (app, _rx, dir) = test_app_netd("hardening", &n);
    let a = admin(&app).await;
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "ssh_harden" })).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "ssh_harden" })).await.status, S::OK);
    assert_eq!(crate::jobs::hardening_applied(&app), vec!["ssh_harden".to_string()]);
    // A second fix of the same item isn't listed twice.
    a.post("/api/compliance/fix", json!({ "id": "ssh_harden" })).await;
    assert_eq!(crate::jobs::hardening_applied(&app).len(), 1);
    // The daily job asks the helper to re-apply what drifted, and audits it.
    let r = crate::jobs::run(&app, "hardening", "schedule").await;
    assert_eq!(r.as_deref(), Ok("put back 1 item(s) that had changed"));
    assert_eq!(n.sent("hardening_reapply")[0]["ids"], json!(["ssh_harden"]));
    assert!(audited(&app, "hardening.reapply", "ssh_harden"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn deleting_a_lynis_report_is_elevated_and_audited() {
    let n = netd("lynis-del");
    let (app, _rx, dir) = test_app_netd("lynis-del", &n);
    let a = admin(&app).await;
    assert_eq!(a.req("DELETE", "/api/lynis/reports/1800000000", None).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.req("DELETE", "/api/lynis/reports/1800000000", None).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(n.sent("lynis_delete")[0]["id"], 1800000000);
    assert!(audited(&app, "lynis.report_delete", "1800000000"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_failing_disk_shows_on_the_health_page_and_in_the_security_checks() {
    let n = FakeNetd::start("health", |r| match r["cmd"].as_str() {
        Some("health_probe") => NetdResponse::ok(json!({
            "disks": [{ "name": "sda", "kind": "SSD", "model": "Test SSD", "io_errors": 0, "smart": { "available": true, "passed": false } }],
            "readonly_mounts": [], "ext4_errors": 0, "oom_kills": 0
        })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("health", &n);
    let a = admin(&app).await;
    assert!(a.get("/api/health").await.json["checked"].is_null(), "nothing until the job has run");
    assert_eq!(a.post("/api/jobs/health/run", json!({})).await.status, S::OK);
    eventually("health checked", 10, || crate::health::last(&app).is_some()).await;
    let h = a.get("/api/health").await.json;
    assert_eq!(h["worst"], "fail");
    assert_eq!(h["items"][0]["id"], "disk:sda");
    assert!(h["items"][0]["detail"].as_str().unwrap().contains("SMART says this disk is failing"));
    let checks = a.get("/api/compliance").await.json;
    let c = checks["checks"].as_array().unwrap().iter().find(|c| c["id"] == "health").cloned().unwrap();
    assert_eq!(c["status"], "fail");
    let _ = std::fs::remove_dir_all(dir);
}

/// The read test of the system disk: the result is on the Health page beside the other checks,
/// stays there after the hourly check, and the next run goes on where this one ended.
#[tokio::test]
async fn the_read_test_shows_on_the_health_page() {
    let from = Arc::new(std::sync::Mutex::new(vec![]));
    let seen = from.clone();
    let n = FakeNetd::start("diskread", move |r| match r["cmd"].as_str() {
        Some("health_probe") => NetdResponse::ok(json!({ "disks": [], "readonly_mounts": [], "ext4_errors": 0, "oom_kills": 0 })),
        Some("disk_read_test") => {
            seen.lock().unwrap().push(r["from"].as_u64().unwrap());
            // A part, the rest, and later the whole disk again.
            let (good, bad, next) = match seen.lock().unwrap().len() {
                1 => (20_000_000_000u64, json!([8_388_608]), 20_004_194_304u64),
                2 => (11_995_805_696, json!([]), 0),
                _ => (32_000_000_000, json!([]), 0),
            };
            NetdResponse::ok(json!({ "disk": "/dev/mmcblk0p2", "size": 32_000_000_000u64, "good": good, "bad": bad, "next": next }))
        }
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("diskread", &n);
    let a = admin(&app).await;
    let row = |h: &Value| h["items"].as_array().unwrap().iter().find(|i| i["id"] == "disk_read").cloned();
    crate::jobs::run(&app, "health", "test").await.unwrap();
    assert!(row(&a.get("/api/health").await.json).is_none(), "not before it ran");
    let text = crate::jobs::run(&app, "disk_read", "test").await.unwrap();
    assert!(text.contains("1 place"), "{text}");
    let h = a.get("/api/health").await.json;
    let r = row(&h).expect("a row");
    assert_eq!((r["status"].as_str(), h["worst"].as_str()), (Some("fail"), Some("fail")), "{h}");
    crate::jobs::run(&app, "health", "test").await.unwrap();
    assert_eq!(row(&a.get("/api/health").await.json).unwrap()["status"], "fail", "kept by the hourly check");
    crate::jobs::run(&app, "disk_read", "test").await.unwrap();
    let h = a.get("/api/health").await.json;
    assert_eq!(row(&h).unwrap()["status"], "fail", "the bad place is in the other part: {h}");
    crate::jobs::run(&app, "disk_read", "test").await.unwrap();
    assert_eq!(*from.lock().unwrap(), [0, 20_004_194_304, 0]);
    let h = a.get("/api/health").await.json;
    assert_eq!(row(&h).unwrap()["status"], "ok", "read again, and good: {h}");
    let _ = std::fs::remove_dir_all(dir);
}

/// G27: a Fix button that changes settings has the same effect as the page
/// and the command line. "Camera stream: local network only" must wake the
/// camera stream and the MQTT task, which wait for that signal.
#[tokio::test]
async fn a_settings_fix_applies_like_the_page() {
    let (app, _rx) = test_app();
    app.db.set_setting("ha.rtsp_allow_public", "1").unwrap();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let woken = app.ha.changed.notified();
    tokio::pin!(woken);
    woken.as_mut().enable();
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "rtsp_local_only" })).await.status, S::OK);
    assert!(tokio::time::timeout(std::time::Duration::from_secs(1), woken).await.is_ok(), "the camera stream was told");
    assert_eq!(app.db.setting("ha.rtsp_allow_public").unwrap().as_deref(), Some("0"));
    assert!(audited(&app, "compliance.fix", "rtsp_local_only"));
}

/// G18: the hotspot Fix sends a random password to the root helper and shows
/// it once; the audit trail and the stored settings never hold it.
#[tokio::test]
async fn the_hotspot_fix_shows_a_random_password_once_and_never_stores_it() {
    let n = netd("hotspot-fix");
    let (app, _rx, dir) = test_app_netd("hotspot-fix", &n);
    let a = admin(&app).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.post("/api/compliance/fix", json!({ "id": "hotspot_password_new" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let pw = r.json["secret"].as_str().unwrap().to_string();
    assert!((8..=63).contains(&pw.len()), "fits a WPA2 password");
    assert_eq!(n.sent("set_hotspot")[0]["password"], json!(pw), "the helper got the shown password");
    let again = a.post("/api/compliance/fix", json!({ "id": "hotspot_password_new" })).await;
    assert_ne!(again.json["secret"], json!(pw), "a new one each time");
    let trail = app.db.audit_list(100, None, "").unwrap();
    assert!(trail.iter().any(|t| t.action == "compliance.fix" && t.target == "hotspot_password_new"));
    assert!(trail.iter().all(|t| !t.target.contains(&pw)), "never in the audit trail");
    assert!(app.db.all_settings().unwrap().iter().all(|(_, v)| !v.contains(&pw)), "never in the settings");
    // "Save now" saves and reports it.
    let s = a.post("/api/compliance/fix", json!({ "id": "db_save_now" })).await;
    assert_eq!(s.status, S::OK, "{}", s.json);
    let _ = std::fs::remove_dir_all(dir);
}

/// G25: app sign-ins last as long as the page setting says, and the change is audited.
#[tokio::test]
async fn app_sign_ins_last_as_long_as_the_setting_says() {
    let (app, _rx) = test_app();
    let a = admin(&app).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let body = json!({ "max_hours": 12, "idle_minutes": 30, "elevated_minutes": 20, "app_token_days": 2 });
    assert_eq!(a.post("/api/session-times", body).await.status, S::OK);
    assert_eq!(
        a.post("/api/session-times", json!({ "max_hours": 12, "idle_minutes": 30, "elevated_minutes": 20, "app_token_days": 9999 }))
            .await
            .status,
        S::BAD_REQUEST
    );
    // An older page without the field keeps the value.
    assert_eq!(a.post("/api/session-times", json!({ "max_hours": 12, "idle_minutes": 30, "elevated_minutes": 20 })).await.status, S::OK);
    assert!(
        app.db
            .audit_list(100, None, "")
            .unwrap()
            .iter()
            .any(|r| r.action == "session.times" && r.target.contains("app sign-ins 90→2 days"))
    );
    let mut d = Http::new(&app);
    let r = d.login_device("admin", ADMIN_PW.as_str(), "tv").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let left = r.json["expires"].as_i64().unwrap() - crate::db::unix_now();
    assert!((2 * 86_400 - 60..=2 * 86_400).contains(&left), "{left} s");
}

/// D115: lowering the limit also shortens sign-ins issued under the old one,
/// so "a lost TV is signed out within N days" holds for every TV.
#[tokio::test]
async fn a_shorter_app_limit_applies_to_sign_ins_already_issued() {
    let (app, _rx) = test_app();
    let mut d = Http::new(&app);
    let before = d.login_device("admin", ADMIN_PW.as_str(), "tv").await;
    let left = before.json["expires"].as_i64().unwrap() - crate::db::unix_now();
    assert!(left > 89 * 86_400 && left <= 90 * 86_400, "90 days by default: {left} s");
    let a = admin(&app).await;
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let body = json!({ "max_hours": 12, "idle_minutes": 30, "elevated_minutes": 20, "app_token_days": 3 });
    assert_eq!(a.post("/api/session-times", body).await.status, S::OK);
    let apps = app.db.list_device_sessions().unwrap();
    assert_eq!(apps.len(), 1);
    assert!(apps[0].expires - apps[0].created <= 3 * 86_400, "shortened: {:?}", apps[0]);
    assert!(
        app.db.audit_list(20, None, "").unwrap().iter().any(|r| r.action == "session.times" && r.target.contains("(1 existing shortened)"))
    );
    assert_eq!(d.get("/api/session").await.status, S::OK, "still valid inside the new limit");
    // Raising it again doesn't lengthen anything.
    let body = json!({ "max_hours": 12, "idle_minutes": 30, "elevated_minutes": 20, "app_token_days": 365 });
    assert_eq!(a.post("/api/session-times", body).await.status, S::OK);
    let apps = app.db.list_device_sessions().unwrap();
    assert!(apps[0].expires - apps[0].created <= 3 * 86_400);
}

/// D115: the access review lists every account with its rights, only to an
/// elevated reviewer with both permissions, and each export is audited.
#[tokio::test]
async fn the_access_review_lists_everyone_and_is_audited() {
    let (app, _rx) = test_app();
    let mut d = Http::new(&app);
    assert_eq!(d.login_device("viewer", super::VIEWER_PW.as_str(), "tv").await.status, S::OK);
    let a = admin(&app).await;
    assert_eq!(a.get("/api/access-review").await.status, S::FORBIDDEN, "elevation needed");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.get("/api/access-review").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let users = r.json["users"].as_array().unwrap();
    let admin_row = users.iter().find(|u| u["username"] == "admin").unwrap();
    assert!(admin_row["permissions"].as_array().unwrap().iter().any(|p| p == "users.manage"));
    assert!(admin_row.get("pw_hash").is_none() && !r.json.to_string().contains("$argon2"), "no password hashes");
    assert!(users.iter().any(|u| u["username"] == "viewer"));
    assert_eq!(r.json["app_sign_ins"].as_array().unwrap().len(), 1, "the viewer's TV");
    assert!(r.json["linux_accounts"]["unavailable"].is_string(), "no root helper in tests: said, not hidden");
    assert!(!r.json["groups"].as_array().unwrap().is_empty());
    let c = a.get("/api/access-review?format=csv").await;
    assert_eq!(c.status, S::OK);
    let body = String::from_utf8(c.body).unwrap();
    assert!(body.starts_with("kind,name,status,role,groups,permissions,totp,sudo,created,expires,last_seen,detail\r\n"));
    assert!(body.contains("\r\napp_sign_in,viewer,active,"), "{body}");
    let n = app.db.audit_list(50, None, "").unwrap().iter().filter(|e| e.action == "access.review").count();
    assert_eq!(n, 2, "each export is audited");
    // A viewer can't pull everyone's access.
    let mut v = Http::new(&app);
    let _ = v.login_device("viewer", super::VIEWER_PW.as_str(), "laptop").await;
    assert_eq!(v.get("/api/access-review").await.status, S::FORBIDDEN);
}

/// P-B2: every job with a schedule and every switch says which permission
/// changing it needs (`set_perm`) and which running it needs (`run_perm`),
/// and the API asks exactly that: a user with only the other one is refused.
#[tokio::test]
async fn jobs_and_switches_say_which_permission_changing_them_needs() {
    let (app, _rx) = test_app();
    let a = super::perms::elevated_admin(&app).await;
    let mut users = vec![];
    for (name, perm) in [("onlysettings", "settings.manage"), ("onlysecurity", "security.manage")] {
        let g = a.post("/api/groups", json!({ "name": name, "perms": ["settings.view", perm] })).await;
        assert_eq!(g.status, S::OK, "{}", g.json);
        super::perms::user_in(&app, &a, name, &[g.json["id"].as_i64().unwrap()]).await;
        let h = super::perms::web(&app, name, "user-password-1").await;
        assert_eq!(h.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
        users.push((perm, h));
    }
    let jobs = a.get("/api/jobs").await.json;
    let mut checked = 0;
    for j in jobs["jobs"].as_array().unwrap() {
        let id = j["id"].as_str().unwrap();
        let job = crate::jobs::find(id).unwrap();
        assert_eq!(j["run_perm"], json!(job.run_perm.key()), "{id}");
        if job.choices.is_empty() {
            continue;
        }
        let set_perm = j["set_perm"].as_str().unwrap_or_else(|| panic!("{id}: no set_perm in {j}"));
        for (perm, h) in &users {
            let r = h.post(&format!("/api/jobs/{id}"), json!({ "every": job.default })).await;
            assert_eq!(r.status == S::OK, set_perm == *perm, "{id} (set_perm {set_perm}) as {perm}: {} {}", r.status, r.json);
            if set_perm != *perm {
                assert_eq!(r.status, S::FORBIDDEN, "{id} as {perm}: {}", r.json);
            }
        }
        checked += 1;
    }
    let autos = a.get("/api/automations").await.json;
    for au in autos["automations"].as_array().unwrap().iter().filter(|x| x["switch"] == true) {
        let id = au["id"].as_str().unwrap();
        let set_perm = au["set_perm"].as_str().unwrap_or_else(|| panic!("{id}: no set_perm in {au}"));
        for (perm, h) in &users {
            let r = h.post(&format!("/api/automations/{id}"), json!({ "on": au["on"] })).await;
            assert_eq!(r.status == S::OK, set_perm == *perm, "{id} (set_perm {set_perm}) as {perm}: {} {}", r.status, r.json);
        }
        checked += 1;
    }
    assert!(checked >= 12, "only {checked}");
}

/// A job that changes the device (the clock, the package lists, files) needs a
/// manage permission to run now. Only the read-only checks run with a view
/// permission (D175).
#[test]
fn only_read_only_jobs_run_with_a_view_permission() {
    let read_only = ["health", "restarts", "hardware"];
    for j in crate::jobs::JOBS {
        let key = j.run_perm.key();
        if !read_only.contains(&j.id) {
            assert!(!key.ends_with(".view"), "{} changes the device, but {key} runs it", j.id);
        }
    }
}
