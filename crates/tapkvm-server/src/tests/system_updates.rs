//! The monthly system updates (D197) against a scripted root helper: when they
//! start, how their end is recorded, the restart after them, and who may do what.

use super::perms::{elevated_admin, user_in, web};
use super::stream::{device_token, next_ctl, send, serve};
use super::*;
use crate::netctl::NetdResponse;
use crate::os_updates::{self as job, Env, NotStarted, Schedule, restart, window::Window};
use crate::system_updates::*;
use axum::http::StatusCode as S;
use serde_json::json;
use tapkvm_proto::Control;

/// What the helper answers.
#[derive(Clone, Default)]
struct Helper {
    status: Status,
    /// `system_updates_start`: a refusal, or an error.
    refused: Option<Refusal>,
    start_error: Option<String>,
    /// `reboot`: an error.
    reboot_error: Option<String>,
    /// `update_status`: what else works.
    work: Vec<String>,
    tunnel: bool,
    security: SecurityUpdates,
}

struct Rig {
    app: Arc<App>,
    netd: FakeNetd,
    helper: Arc<Mutex<Helper>>,
    /// The next window of the job.
    w: Window,
    mono: Instant,
    /// Stands in for the admin page's port.
    port: Option<std::net::TcpListener>,
    _rx: mpsc::Receiver<SupervisorCmd>,
}

impl Rig {
    /// The job is on, with the usual window. Its schedule was seen before the window.
    async fn new(name: &str) -> Self {
        let helper: Arc<Mutex<Helper>> = Default::default();
        let h = helper.clone();
        let netd = FakeNetd::start(&format!("osu-{name}"), move |r| {
            let mut h = h.lock().unwrap();
            match r["cmd"].as_str().unwrap_or("") {
                "system_updates_start" => {
                    if let Some(e) = &h.start_error {
                        return NetdResponse::err(e.clone());
                    }
                    if let Some(r) = &h.refused {
                        return NetdResponse::ok(json!(Start { id: None, refused: Some(r.clone()) }));
                    }
                    let id = h.status.run.as_ref().map_or(1000, |r| r.id + 1);
                    h.status.run = Some(Run { id, pm: "apt".into(), boot_id: "boot-1".into(), ..Default::default() });
                    h.status.running = true;
                    NetdResponse::ok(json!(Start { id: Some(id), refused: None }))
                }
                "system_updates_status" => NetdResponse::ok(json!(h.status)),
                "system_updates_log" => {
                    NetdResponse::ok(json!(Log { id: 1000, lines: vec!["Setting up openssl".into()], truncated: false, runs: vec![1000] }))
                }
                "security_updates_status" => NetdResponse::ok(json!(h.security)),
                "reboot" => match &h.reboot_error {
                    Some(e) => NetdResponse::err(e.clone()),
                    None => NetdResponse::ok(json!({})),
                },
                "update_status" => NetdResponse::ok(json!({ "work": h.work })),
                "tunnel" => NetdResponse::ok(json!({ "connected": h.tunnel })),
                _ => NetdResponse::ok(json!({})),
            }
        });
        let dir = crate::testtmp::dir(&format!("osu-app-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::default();
        cfg.network.netd_socket = netd.path.to_string_lossy().into_owned();
        cfg.server.data_dir = dir.clone();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        cfg.server.https_port = port.local_addr().unwrap().port();
        // Plain files stand in for the keyboard and mouse of the source.
        cfg.kvm.keyboard_dev = dir.join("hidg0").to_string_lossy().into_owned();
        cfg.kvm.mouse_dev = dir.join("hidg1").to_string_lossy().into_owned();
        std::fs::write(&cfg.kvm.keyboard_dev, b"").unwrap();
        std::fs::write(&cfg.kvm.mouse_dev, b"").unwrap();
        let (app, _rx) = test_app_with(cfg);
        app.db.set_setting(job::KEY_EVERY, "monthly").unwrap();
        let now = 1_800_000_000;
        let w = Schedule::load(&app).next(now);
        let rig = Self { app, netd, helper, w, mono: Instant::now(), port: Some(port), _rx };
        job::settle(&rig.app, &rig.env(w.start - 86_400));
        rig
    }

    /// Nothing speaks against anything, at `now`.
    fn env(&self, now: i64) -> Env {
        let mono = self.mono + Duration::from_secs((now - self.w.start).max(0) as u64);
        Env { now, mono, trusted: true, boot: "boot-1".into(), uptime: 86_400, backup: None, jobs: false, power: Some(vec![]) }
    }

    fn starts(&self) -> usize {
        self.netd.sent("system_updates_start").len()
    }

    fn reboots(&self) -> usize {
        self.netd.sent("reboot").len()
    }

    /// The run ends: `need` is why the device must restart.
    fn end(&self, status: RunStatus, message: &str, need: &[&str], at: i64) {
        let mut h = self.helper.lock().unwrap();
        h.status.running = false;
        let run = h.status.run.as_mut().unwrap();
        (run.status, run.message, run.finished) = (status, message.into(), at);
        run.restart = RestartNeed { needed: !need.is_empty(), reasons: need.iter().map(|s| s.to_string()).collect() };
    }

    /// A run of the schedule that ends well and needs a restart. The time after it.
    async fn run_needs_restart(&self) -> i64 {
        let t = self.w.start + 60;
        job::schedule(&self.app, &self.env(t)).await;
        assert_eq!(self.starts(), 1);
        self.end(RunStatus::Done, "3 packages updated", &["a new kernel is installed"], t + 60);
        assert!(job::follow(&self.app, &self.env(t + 60)).await.unwrap().ended.unwrap().ok);
        t + 120
    }

    async fn look(&self, now: i64) {
        restart::look(&self.app, &self.env(now)).await;
    }

    fn counting(&self) -> bool {
        self.app.os_updates.countdown.borrow().is_some()
    }

    fn audits(&self, action: &str) -> Vec<(String, String, String)> {
        let all = self.app.db.audit_list(0, None, action).unwrap();
        all.into_iter().filter(|r| r.action == action).map(|r| (r.actor, r.target, r.result)).collect()
    }

    fn history(&self) -> Vec<Value> {
        let row = crate::jobs::view(&self.app, crate::jobs::find(job::ID).unwrap());
        row["history"].as_array().cloned().unwrap_or_default()
    }

    fn bell(&self, key: &str) -> usize {
        self.app.db.notices_all().unwrap().iter().filter(|n| n.key == key).count()
    }
}

/// The events of the server while it lives: errors go to the bell and the outgoing alerts.
fn events() -> (Arc<events::EventLog>, tracing::subscriber::DefaultGuard) {
    use tracing_subscriber::prelude::*;
    let log = events::EventLog::new();
    let sub = tracing::subscriber::set_default(tracing_subscriber::registry().with(events::EventLayer { log: log.clone() }));
    (log, sub)
}

fn alarms(log: &events::EventLog) -> Vec<String> {
    let all = log.take_pending();
    let alarms = all.into_iter().filter(|e| e.level == "error");
    alarms.inspect(|e| assert!(crate::bell::alert_for(e).is_some(), "{} {}", e.source, e.message)).map(|e| e.message).collect()
}

// ------------------------------------------------------------------ the schedule

#[tokio::test]
async fn off_by_default_and_never_due_when_turned_on() {
    let r = Rig::new("due").await;
    r.app.db.set_setting(job::KEY_EVERY, "off").unwrap();
    job::schedule(&r.app, &r.env(r.w.start + 60)).await;
    // Turned on inside the window: not this one.
    r.app.db.set_setting(job::KEY_EVERY, "monthly").unwrap();
    for t in (r.w.start + 120..r.w.end + 600).step_by(60) {
        job::schedule(&r.app, &r.env(t)).await;
    }
    assert_eq!(r.starts(), 0);
    let next = Schedule::load(&r.app).next(r.w.end);
    job::schedule(&r.app, &r.env(next.start - 60)).await;
    assert_eq!(r.starts(), 0);
    job::schedule(&r.app, &r.env(next.start)).await;
    assert_eq!(r.starts(), 1);
    assert_eq!(crate::config_schema::find(job::KEY_EVERY).unwrap().default, "off");
}

#[tokio::test]
async fn one_run_in_a_window_and_none_for_a_window_missed_while_off() {
    let r = Rig::new("once").await;
    let t = r.w.start + 60;
    job::schedule(&r.app, &r.env(t)).await;
    job::schedule(&r.app, &r.env(t + 60)).await;
    r.end(RunStatus::Done, "Nothing to update", &[], t + 90);
    job::follow(&r.app, &r.env(t + 100)).await;
    for n in 2..100 {
        job::schedule(&r.app, &r.env(t + n * 60)).await;
    }
    assert_eq!(r.starts(), 1);
    assert_eq!(r.history().len(), 1);
    assert_eq!(r.history()[0]["by"], "schedule");
    // Off during the next window: nothing after it, and the run is not made up for.
    let next = Schedule::load(&r.app).next(r.w.end);
    let (log, _sub) = events();
    job::schedule(&r.app, &r.env(next.end + 60)).await;
    assert_eq!(r.starts(), 1);
    assert!(alarms(&log).is_empty());
}

#[tokio::test]
async fn an_untrusted_or_wrong_clock_starts_nothing_and_blocks_nothing_later() {
    let r = Rig::new("clock").await;
    let bad = Env { trusted: false, ..r.env(r.w.start + 60) };
    job::schedule(&r.app, &bad).await;
    let no = job::start(&r.app, &bad, "admin", "192.0.2.1", None).await.unwrap_err();
    assert!(matches!(no, NotStarted::Refused(f) if f.code == "clock"));
    assert_eq!(r.starts(), 0);
    // A clock ten years ahead once, then right again.
    job::schedule(&r.app, &r.env(r.w.start + 3650 * 86_400)).await;
    r.helper.lock().unwrap().status = Default::default();
    let before = r.starts();
    let next = Schedule::load(&r.app).next(r.w.end);
    job::schedule(&r.app, &r.env(r.w.end + 60)).await;
    job::follow(&r.app, &r.env(r.w.end + 60)).await;
    job::schedule(&r.app, &r.env(next.start + 60)).await;
    assert_eq!(r.starts(), before + 1);
}

// ------------------------------------------------------------------ refusals

/// Each reason not to start: it is no run, it is tried again in the window,
/// the audit has it once, and the window that ends without a run is an alert.
#[tokio::test]
async fn a_refusal_is_no_run_and_is_tried_again() {
    let r = Rig::new("refuse").await;
    let (log, _sub) = events();
    let mut t = r.w.start;
    let mut step = || {
        t += 60;
        t
    };
    // This server knows these.
    r.app.recorder.status.lock().unwrap().active = true;
    job::schedule(&r.app, &r.env(step())).await;
    job::schedule(&r.app, &r.env(step())).await;
    r.app.recorder.status.lock().unwrap().active = false;
    let low = Env { power: Some(vec!["under-voltage now".into()]), ..r.env(step()) };
    job::schedule(&r.app, &low).await;
    let backup = Env { backup: Some("a manual backup is being made".into()), ..r.env(step()) };
    job::schedule(&r.app, &backup).await;
    assert_eq!(r.starts(), 0, "the helper was not asked");
    // The helper knows these.
    for code in ["space", "pm_busy", "tapkvm_update", "package_work"] {
        r.helper.lock().unwrap().refused = Some(Refusal::new(code, format!("not now: {code}")));
        job::schedule(&r.app, &r.env(step())).await;
        job::schedule(&r.app, &r.env(step())).await;
    }
    let codes: Vec<String> = r.audits("system.updates_refused").into_iter().rev().map(|a| a.1).collect();
    assert_eq!(codes, ["recording", "power", "backup", "space", "pm_busy", "tapkvm_update", "package_work"], "each once");
    assert!(r.audits("system.updates_start").is_empty() && r.history().is_empty(), "no run");
    assert!(alarms(&log).is_empty());
    assert_eq!(job::state(&r.app).refused.unwrap().code, "package_work");
    // The reason is gone: it starts, still in the window.
    r.helper.lock().unwrap().refused = None;
    let n = r.starts();
    job::schedule(&r.app, &r.env(step())).await;
    assert_eq!(r.starts(), n + 1);
    assert_eq!(r.audits("system.updates_start"), [("system".into(), "1000".into(), "ok".into())]);
}

#[tokio::test]
async fn a_window_without_a_run_is_an_alert() {
    let r = Rig::new("missed").await;
    let (log, _sub) = events();
    r.helper.lock().unwrap().refused = Some(Refusal::new("space", "too little free space"));
    job::schedule(&r.app, &r.env(r.w.start + 60)).await;
    job::schedule(&r.app, &r.env(r.w.end + 60)).await;
    job::schedule(&r.app, &r.env(r.w.end + 120)).await;
    let a = alarms(&log);
    assert!(a.len() == 1 && a[0].contains("too little free space"), "{a:?}");
    assert_eq!(r.audits("system.updates_missed").len(), 1);
}

/// The board may say that the voltage was low at some time: only "now" counts.
#[tokio::test]
async fn low_voltage_in_the_past_does_not_refuse() {
    let r = Rig::new("volt").await;
    let past = Env { power: Some(vec!["under-voltage occurred".into(), "throttled now".into()]), ..r.env(r.w.start + 60) };
    job::schedule(&r.app, &past).await;
    assert_eq!(r.starts(), 1);
}

// ------------------------------------------------------------------ the end

/// The package manager was busy for the whole wait: again later in the window.
#[tokio::test]
async fn a_busy_lock_is_tried_again_in_the_window() {
    let r = Rig::new("busy").await;
    let (log, _sub) = events();
    let t = r.w.start + 60;
    job::schedule(&r.app, &r.env(t)).await;
    r.end(RunStatus::Busy, "apt is used by another program", &[], t + 900);
    assert!(!job::follow(&r.app, &r.env(t + 900)).await.unwrap().ended.unwrap().ok);
    job::schedule(&r.app, &r.env(t + 960)).await;
    assert_eq!(r.starts(), 1, "not at once");
    job::schedule(&r.app, &r.env(t + 2700)).await;
    assert_eq!(r.starts(), 2);
    assert!(r.history().is_empty() && alarms(&log).is_empty(), "no failed run");
}

/// By hand, a run without an installation changes nothing for the window that had its run.
#[tokio::test]
async fn a_run_by_hand_does_not_open_the_window_again() {
    let r = Rig::new("hand").await;
    let t = r.w.start + 60;
    job::schedule(&r.app, &r.env(t)).await;
    r.end(RunStatus::Done, "ok", &[], t + 60);
    job::follow(&r.app, &r.env(t + 60)).await;
    job::start(&r.app, &r.env(t + 120), "admin", "192.0.2.1", None).await.unwrap();
    r.end(RunStatus::Busy, "apt is used by another program", &[], t + 180);
    job::follow(&r.app, &r.env(t + 180)).await;
    job::schedule(&r.app, &r.env(t + 3000)).await;
    assert_eq!(r.starts(), 2);
    assert_eq!(r.history()[0]["by"], "admin", "the person sees the result");
}

/// Over a limit nothing is stopped: it is said once, and the real end is
/// recorded later, also by a server that started in between.
#[tokio::test]
async fn a_slow_run_is_reported_and_its_end_recorded_after_a_restart_of_the_server() {
    let r = Rig::new("slow").await;
    let t = r.w.start + 60;
    job::schedule(&r.app, &r.env(t)).await;
    r.helper.lock().unwrap().status.still_running = Some("still running: installing the updates".into());
    for n in 0..5 {
        let f = job::follow(&r.app, &r.env(t + 4 * 3600 + n)).await.unwrap();
        assert!(f.ended.is_none() && f.status.running);
    }
    assert_eq!(r.audits("system.updates_slow").len(), 1);
    assert!(r.history().is_empty() && r.audits("system.updates_end").is_empty());
    let known = r
        .netd
        .requests
        .lock()
        .unwrap()
        .iter()
        .all(|q| ["system_updates_start", "system_updates_status"].contains(&q["cmd"].as_str().unwrap_or("")));
    assert!(known, "nothing stops the run");
    // Another server process with the same database.
    r.end(RunStatus::Done, "12 packages updated", &[], t + 5 * 3600);
    let (other, _rx2) = test_app_with({
        let mut c = Config::default();
        c.network.netd_socket = r.netd.path.to_string_lossy().into_owned();
        c
    });
    let saved = r.app.db.setting(job::KEY_STATE).unwrap().unwrap();
    other.db.set_setting(job::KEY_STATE, &saved).unwrap();
    let env = r.env(t + 9 * 3600);
    assert!(job::follow(&other, &env).await.unwrap().ended.unwrap().ok);
    assert!(job::follow(&other, &env).await.unwrap().ended.is_none(), "once");
    let h = crate::jobs::view(&other, crate::jobs::find(job::ID).unwrap());
    assert_eq!(h["last"], t + 5 * 3600, "the real end");
    assert_eq!(h["history"][0]["by"], "schedule", "and who started it");
}

/// The answer to the start was lost, but the run works.
#[tokio::test]
async fn a_run_that_this_server_does_not_know_is_followed() {
    let r = Rig::new("adopt").await;
    let t = r.w.start - 5000;
    r.helper.lock().unwrap().status =
        Status { running: true, run: Some(Run { id: t, boot_id: "boot-1".into(), ..Default::default() }), ..Default::default() };
    job::follow(&r.app, &r.env(t + 60)).await;
    assert_eq!(job::state(&r.app).run, Some(t));
    r.end(RunStatus::Done, "ok", &[], t + 100);
    assert!(job::follow(&r.app, &r.env(t + 120)).await.unwrap().ended.is_some());
    assert_eq!(r.history().len(), 1);
}

#[tokio::test]
async fn an_interrupted_or_failed_run_is_an_alert() {
    for (name, status) in [("cut", RunStatus::Interrupted), ("fail", RunStatus::Failed)] {
        let r = Rig::new(name).await;
        let (log, _sub) = events();
        let t = r.w.start + 60;
        job::schedule(&r.app, &r.env(t)).await;
        r.end(status, "the installation did not end", &[], if status == RunStatus::Interrupted { 0 } else { t + 60 });
        assert!(!job::follow(&r.app, &r.env(t + 120)).await.unwrap().ended.unwrap().ok);
        let a = alarms(&log);
        assert!(a.len() == 1 && a[0].contains("the installation did not end"), "{a:?}");
        assert_eq!(r.audits("system.updates_end").len(), 1);
        assert_eq!(r.history()[0]["ok"], false);
        // It had its run: the next one is in the next window.
        job::schedule(&r.app, &r.env(t + 4000)).await;
        assert_eq!(r.starts(), 1);
    }
}

/// A run that was called cut off can still work. Its real end counts, with its restart.
#[tokio::test]
async fn the_real_end_replaces_a_false_one() {
    let r = Rig::new("late-end").await;
    let t = r.w.start + 60;
    job::schedule(&r.app, &r.env(t)).await;
    let id = job::state(&r.app).run.unwrap();
    r.end(RunStatus::Interrupted, "cut off while starting", &[], 0);
    assert!(!job::follow(&r.app, &r.env(t + 1)).await.unwrap().ended.unwrap().ok);
    assert!(job::follow(&r.app, &r.env(t + 2)).await.unwrap().ended.is_none(), "recorded once");
    {
        let mut h = r.helper.lock().unwrap();
        h.status.running = true;
        h.status.run.as_mut().unwrap().status = RunStatus::Running;
    }
    job::follow(&r.app, &r.env(t + 3)).await;
    assert_eq!(job::state(&r.app).run, Some(id));
    r.end(RunStatus::Done, "3 packages updated", &["a new kernel is installed"], t + 600);
    let end = job::follow(&r.app, &r.env(t + 600)).await.unwrap().ended.expect("the real end");
    assert!(end.ok && end.id == id, "{end:?}");
    let st = job::state(&r.app);
    assert!(st.restart.is_some() && st.run.is_none(), "{st:?}");
    let last = r.audits("system.updates_end").into_iter().find(|a| a.1.contains("done")).unwrap();
    assert_eq!(last.0, r.audits("system.updates_start").first().unwrap().0);
    assert_eq!(r.history()[0]["by"], "schedule", "still the run of the schedule: {:?}", r.history());
    assert!(job::follow(&r.app, &r.env(t + 700)).await.unwrap().ended.is_none(), "once");
    job::schedule(&r.app, &r.env(t + 700)).await;
    assert_eq!(r.starts(), 1, "the window had its run");
}

#[tokio::test]
async fn a_start_that_fails_is_one_failed_run() {
    let r = Rig::new("nostart").await;
    let (log, _sub) = events();
    // The helper still has the run of last month.
    r.helper.lock().unwrap().status.run =
        Some(Run { id: 5, status: RunStatus::Done, finished: 9, message: "last month".into(), ..Default::default() });
    job::follow(&r.app, &r.env(r.w.start - 100)).await;
    r.helper.lock().unwrap().start_error = Some("systemd-run failed".into());
    for n in 1..5 {
        job::schedule(&r.app, &r.env(r.w.start + n * 60)).await;
        job::follow(&r.app, &r.env(r.w.start + n * 60)).await;
    }
    assert_eq!(r.starts(), 1);
    assert_eq!(r.history().len(), 2, "last month's, and the failure: {:?}", r.history());
    assert_eq!(alarms(&log).len(), 1);
}

#[tokio::test]
async fn two_starts_at_once_are_one_run() {
    let r = Rig::new("two").await;
    let env = r.env(r.w.start + 60);
    let (a, b) = tokio::join!(job::start(&r.app, &env, "admin", "-", None), job::start(&r.app, &env, "admin2", "-", None));
    assert!(a.is_ok() != b.is_ok());
    assert_eq!(r.starts(), 1);
}

/// The second start is refused and must not take the first one's place: the
/// window had its run, and the trail names who started it.
#[tokio::test]
async fn a_second_start_does_not_forget_who_asked_first() {
    let r = Rig::new("second").await;
    let t = r.w.start + 60;
    let env = r.env(t);
    let (first, second) = tokio::join!(job::schedule(&r.app, &env), job::start(&r.app, &env, "admin", "192.0.2.1", None));
    let () = first;
    assert!(second.is_err() && r.starts() == 1);
    r.end(RunStatus::Done, "ok", &[], t + 60);
    job::follow(&r.app, &r.env(t + 60)).await;
    assert_eq!(r.history()[0]["by"], "schedule");
    job::schedule(&r.app, &r.env(t + 3000)).await;
    assert_eq!(r.starts(), 1, "one run in the window");
}

/// A refusal of the helper keeps an earlier start whose answer was lost.
#[tokio::test]
async fn a_refused_start_keeps_the_one_with_a_lost_answer() {
    let r = Rig::new("lost").await;
    let t = r.w.start + 60;
    let mut st = serde_json::to_value(job::state(&r.app)).unwrap();
    st["asked"] = json!({ "by": "schedule", "at": t, "window": r.w });
    r.app.db.set_setting(job::KEY_STATE, &st.to_string()).unwrap();
    r.helper.lock().unwrap().refused = Some(Refusal::new("package_work", "the start of the system updates runs"));
    assert!(job::start(&r.app, &r.env(t + 5), "admin", "192.0.2.1", None).await.is_err());
    r.helper.lock().unwrap().status =
        Status { running: true, run: Some(Run { id: t, boot_id: "boot-1".into(), ..Default::default() }), ..Default::default() };
    job::follow(&r.app, &r.env(t + 10)).await;
    assert_eq!(r.audits("system.updates_start"), [("system".into(), t.to_string(), "ok".into())]);
    r.end(RunStatus::Done, "ok", &[], t + 60);
    job::follow(&r.app, &r.env(t + 60)).await;
    assert_eq!(r.history()[0]["by"], "schedule");
}

/// The clock was not trusted for the whole window: nothing could run, and
/// that is an alert as soon as the time is right again.
#[tokio::test]
async fn a_window_with_an_untrusted_clock_is_an_alert() {
    let r = Rig::new("blind").await;
    let (log, _sub) = events();
    let blind = |t| Env { trusted: false, ..r.env(t) };
    for t in (r.w.start..r.w.end).step_by(600) {
        job::schedule(&r.app, &blind(t)).await;
    }
    assert!(alarms(&log).is_empty());
    job::schedule(&r.app, &r.env(r.w.end + 60)).await;
    job::schedule(&r.app, &r.env(r.w.end + 120)).await;
    let a = alarms(&log);
    assert!(a.len() == 1 && a[0].contains("the clock is not trusted"), "{a:?}");
    assert_eq!(r.audits("system.updates_missed").len(), 1);
    // Not trusted again, outside a window: nothing was missed.
    job::schedule(&r.app, &blind(r.w.end + 1000)).await;
    job::schedule(&r.app, &r.env(r.w.end + 9000)).await;
    assert!(alarms(&log).is_empty());
    assert_eq!(r.starts(), 0);
}

/// A job that is off missed nothing, and its card gives no reason.
#[tokio::test]
async fn a_job_that_is_off_misses_no_window() {
    let r = Rig::new("blindoff").await;
    r.app.db.set_setting(job::KEY_EVERY, "off").unwrap();
    job::schedule(&r.app, &r.env(r.w.start - 600)).await;
    job::schedule(&r.app, &Env { trusted: false, ..r.env(r.w.start) }).await;
    job::schedule(&r.app, &r.env(r.w.end + 60)).await;
    assert!(job::state(&r.app).refused.is_none());
}

/// The right time comes back inside the window: the run starts, and nothing was missed.
#[tokio::test]
async fn a_clock_that_is_right_again_in_the_window_starts_the_run() {
    let r = Rig::new("blindshort").await;
    let (log, _sub) = events();
    job::schedule(&r.app, &Env { trusted: false, ..r.env(r.w.start) }).await;
    job::schedule(&r.app, &r.env(r.w.start + 1200)).await;
    assert_eq!(r.starts(), 1);
    r.end(RunStatus::Done, "ok", &[], r.w.start + 1300);
    job::follow(&r.app, &r.env(r.w.start + 1300)).await;
    // The clock is lost after the run: this window had its run.
    job::schedule(&r.app, &Env { trusted: false, ..r.env(r.w.start + 1400) }).await;
    job::schedule(&r.app, &r.env(r.w.end + 60)).await;
    assert!(alarms(&log).is_empty());
}

// ------------------------------------------------------------------ the restart

fn needed(r: &Rig) {
    r.app.db.set_setting(job::KEY_RESTART, "needed").unwrap();
}

/// A run that says "no restart needed" never restarts: the helper decides
/// about kernels, and this server does not guess.
#[tokio::test]
async fn a_false_kernel_message_restarts_nothing() {
    let r = Rig::new("nokernel").await;
    needed(&r);
    let t = r.w.start + 60;
    job::schedule(&r.app, &r.env(t)).await;
    r.end(RunStatus::Done, "linux-image-rpi-v8 updated, the running kernel is the newest of its kind", &[], t + 60);
    job::follow(&r.app, &r.env(t + 60)).await;
    for n in 2..60 {
        r.look(t + n * 60).await;
    }
    assert!(!r.counting() && r.reboots() == 0 && job::state(&r.app).restart.is_none());
}

#[tokio::test]
async fn needed_restarts_once_for_a_run_after_the_countdown() {
    let r = Rig::new("restart").await;
    needed(&r);
    let t = r.run_needs_restart().await;
    r.look(t).await;
    assert!(r.counting());
    match restart::notice(&r.app, true) {
        Some(Control::RestartNotice { seconds: Some(_), reason, can_postpone: true }) => assert!(reason.contains("kernel")),
        n => panic!("{n:?}"),
    }
    r.look(t + 299).await;
    assert_eq!(r.reboots(), 0);
    // During the countdown, no new run starts.
    assert!(job::start(&r.app, &r.env(t + 299), "admin", "-", None).await.is_err());
    r.look(t + 301).await;
    assert_eq!(r.reboots(), 1);
    let p = job::state(&r.app).restart.unwrap();
    assert_eq!(p.attempts, 1, "on the disk before the restart");
    assert!(!r.audits("system.reboot").is_empty());
    // The restart did not solve it (the same boot, or a kernel that does not start): never again by itself.
    for w in [r.w, Schedule::load(&r.app).next(r.w.end)] {
        for now in (w.start.max(t + 400)..w.end).step_by(300) {
            r.look(now).await;
        }
    }
    assert_eq!(r.reboots(), 1);
    assert_eq!(r.bell(restart::NOTICE), 1, "a person decides now");
}

#[tokio::test]
async fn a_failed_restart_is_an_alert_and_not_repeated() {
    let r = Rig::new("nodown").await;
    needed(&r);
    let (log, _sub) = events();
    r.helper.lock().unwrap().reboot_error = Some("refused".into());
    let t = r.run_needs_restart().await;
    for n in 0..20 {
        r.look(t + n * 301).await;
    }
    assert_eq!(r.reboots(), 1);
    assert_eq!(alarms(&log).len(), 1);
}

/// Everything that holds a restart back, before the countdown and in it.
#[tokio::test]
async fn nobody_loses_a_connection() {
    let r = Rig::new("inuse").await;
    needed(&r);
    let t = r.run_needs_restart().await;
    // Someone watches.
    let viewer = r.app.hub.register("anna".into(), None, "laptop".into(), "windows".into(), "192.0.2.7".into());
    r.look(t).await;
    assert!(!r.counting());
    // Home Assistant and a full-screen display do not count.
    let _ha = r.app.hub.register("ha".into(), None, "ha".into(), crate::ha::PLATFORM.into(), "192.0.2.8".into());
    r.app.hub.mark_display(viewer.id);
    r.look(t + 5).await;
    assert!(r.counting());
    // A new viewer in the countdown stops it.
    let second = r.app.hub.register("ben".into(), None, "phone".into(), "android".into(), "192.0.2.9".into());
    r.look(t + 10).await;
    assert!(!r.counting());
    assert_eq!(r.audits("system.restart_stopped").len(), 1);
    r.app.hub.unregister(second.id);
    // A recording.
    r.app.recorder.status.lock().unwrap().active = true;
    r.look(t + 15).await;
    assert!(!r.counting());
    r.app.recorder.status.lock().unwrap().active = false;
    // Other work, an update of TapKVM, a device that just started, a wrong clock.
    restart::look(&r.app, &Env { jobs: true, ..r.env(t + 20) }).await;
    restart::look(&r.app, &Env { uptime: 600, ..r.env(t + 20) }).await;
    restart::look(&r.app, &Env { trusted: false, ..r.env(t + 20) }).await;
    restart::look(&r.app, &Env { backup: Some("a backup".into()), ..r.env(t + 20) }).await;
    r.helper.lock().unwrap().work = vec!["update".into()];
    r.look(t + 20).await;
    assert!(!r.counting());
    r.helper.lock().unwrap().work.clear();
    r.look(t + 25).await;
    assert!(r.counting());
    // Checked again at the end.
    restart::look(&r.app, &Env { jobs: true, ..r.env(t + 330) }).await;
    assert!(!r.counting() && r.reboots() == 0);
}

/// Taking control always blocks, also from a full-screen display.
#[tokio::test]
async fn control_blocks_the_restart() {
    let r = Rig::new("control").await;
    needed(&r);
    let t = r.run_needs_restart().await;
    r.look(t).await;
    assert!(r.counting());
    r.app.db.set_setting("kvm.enabled", "1").unwrap();
    let v = r.app.hub.register("anna".into(), None, "tv".into(), "web".into(), "192.0.2.7".into());
    r.app.hub.mark_display(v.id);
    r.app.kvm.take(&r.app, v.id, "anna", "192.0.2.7").unwrap();
    r.look(t + 5).await;
    assert!(!r.counting());
    r.look(t + 400).await;
    assert_eq!(r.reboots(), 0);
    assert!(job::state(&r.app).restart.is_some(), "it waits");
    r.app.kvm.release(&r.app, None, "test");
}

#[tokio::test]
async fn a_restart_only_in_the_window_and_an_alert_after_three() {
    let r = Rig::new("windows").await;
    needed(&r);
    let (log, _sub) = events();
    r.run_needs_restart().await;
    let _viewer = r.app.hub.register("anna".into(), None, "laptop".into(), "linux".into(), "192.0.2.7".into());
    let mut w = r.w;
    for n in 1..=3 {
        r.look(w.end - 600).await;
        assert!(alarms(&log).is_empty(), "window {n}");
        r.look(w.end + 60).await;
        w = Schedule::load(&r.app).next(w.end + 60);
    }
    let a = alarms(&log);
    assert!(a.len() == 1 && a[0].contains("anna watches"), "{a:?}");
    r.app.hub.unregister(_viewer.id);
    r.look(w.start - 60).await;
    r.look(w.end - 100).await;
    assert!(!r.counting(), "outside, and without room for the countdown");
    r.look(w.start + 5).await;
    assert!(r.counting());
}

/// With the job on, each window has a new run. The windows without the restart add up all the same.
#[tokio::test]
async fn three_windows_with_a_run_and_no_restart_are_an_alert() {
    let r = Rig::new("eachrun").await;
    needed(&r);
    let (log, _sub) = events();
    let viewer = r.app.hub.register("anna".into(), None, "laptop".into(), "linux".into(), "192.0.2.7".into());
    let mut w = r.w;
    for n in 1..=3 {
        r.look(w.start + 5).await;
        job::schedule(&r.app, &r.env(w.start + 60)).await;
        assert_eq!(r.starts(), n);
        r.end(RunStatus::Done, "3 packages updated", &["a new kernel is installed"], w.start + 600);
        job::follow(&r.app, &r.env(w.start + 600)).await;
        r.look(w.start + 700).await;
        assert!(alarms(&log).is_empty(), "window {n}");
        r.look(w.end + 60).await;
        w = Schedule::load(&r.app).next(w.end + 60);
    }
    let a = alarms(&log);
    assert!(a.len() == 1 && a[0].contains("3 windows") && a[0].contains("anna watches"), "{a:?}");
    // A run that needs no restart ends the count.
    r.app.hub.unregister(viewer.id);
    job::schedule(&r.app, &r.env(w.start + 60)).await;
    r.end(RunStatus::Done, "ok", &[], w.start + 600);
    job::follow(&r.app, &r.env(w.start + 600)).await;
    r.look(w.start + 700).await;
    job::start(&r.app, &r.env(w.start + 800), "admin", "-", None).await.unwrap();
    r.end(RunStatus::Done, "ok", &["a new kernel is installed"], w.start + 900);
    job::follow(&r.app, &r.env(w.start + 900)).await;
    let env = r.env(w.start + 900);
    let v = restart::view(&r.app, &Schedule::load(&r.app), &job::state(&r.app), &env);
    assert_eq!(v["pending"]["missed"], 0, "{v}");
}

/// Runs that end too late for the countdown: nothing was asked, and the alert still says why.
#[tokio::test]
async fn an_alert_for_runs_that_end_too_late_has_a_reason() {
    let r = Rig::new("latealert").await;
    needed(&r);
    let (log, _sub) = events();
    let mut w = r.w;
    for _ in 1..=3 {
        job::schedule(&r.app, &r.env(w.start + 60)).await;
        r.end(RunStatus::Done, "ok", &["a new kernel is installed"], w.end - 120);
        job::follow(&r.app, &r.env(w.end - 120)).await;
        r.look(w.end - 110).await;
        r.look(w.end + 60).await;
        w = Schedule::load(&r.app).next(w.end + 60);
    }
    let a = alarms(&log);
    assert!(a.len() == 1 && a[0].contains("no time was left in the window"), "{a:?}");
}

#[tokio::test]
async fn never_and_ask_do_not_restart() {
    for mode in ["never", "ask"] {
        let r = Rig::new(mode).await;
        r.app.db.set_setting(job::KEY_RESTART, mode).unwrap();
        let t = r.run_needs_restart().await;
        for n in 0..60 {
            r.look(t + n * 60).await;
        }
        assert!(!r.counting() && r.reboots() == 0, "{mode}");
        assert_eq!(r.bell(restart::NOTICE), usize::from(mode == "ask"), "{mode}");
    }
}

// ------------------------------------------------------------------ postpone

#[tokio::test]
async fn postpone_three_times_in_a_window() {
    let r = Rig::new("postpone").await;
    r.app.db.set_setting(job::KEY_TO, "11:00").unwrap();
    needed(&r);
    job::settle(&r.app, &r.env(r.w.start - 1000));
    let mut t = r.run_needs_restart().await;
    for n in 0..3 {
        r.look(t).await;
        assert!(r.counting(), "{n}");
        restart::postpone(&r.app, &r.env(t), "anna", "192.0.2.7", restart::Until::Hour).unwrap();
        assert!(!r.counting());
        r.look(t + 3599).await;
        assert!(!r.counting(), "not before the hour is over");
        t += 3600;
    }
    r.look(t).await;
    assert!(r.counting());
    assert!(matches!(restart::notice(&r.app, true), Some(Control::RestartNotice { can_postpone: false, .. })));
    assert!(restart::postpone(&r.app, &r.env(t), "anna", "192.0.2.7", restart::Until::Hour).is_err());
    assert!(r.counting(), "a refused request changes nothing");
    let next = Schedule::load(&r.app).next(r.w.end + 86_400);
    assert_eq!(restart::postpone(&r.app, &r.env(t), "admin", "192.0.2.1", restart::Until::Window).unwrap(), next.start);
    r.look(t + 60).await;
    assert!(!r.counting());
    r.look(next.start + 5).await;
    assert!(r.counting());
    restart::postpone(&r.app, &r.env(next.start + 6), "anna", "192.0.2.7", restart::Until::Hour).expect("a new window, a new count");
    assert_eq!(r.audits("system.restart_postponed").len(), 5);
}

/// A postponed restart never comes at the end of an old countdown.
#[tokio::test]
async fn a_countdown_that_was_postponed_ends() {
    let r = Rig::new("late").await;
    needed(&r);
    let t = r.run_needs_restart().await;
    r.look(t).await;
    assert!(r.counting());
    // The state as a postpone leaves it, with the countdown still there.
    let mut st = serde_json::to_value(job::state(&r.app)).unwrap();
    st["restart"]["after"] = json!(t + 3600);
    r.app.db.set_setting(job::KEY_STATE, &st.to_string()).unwrap();
    r.look(t + 301).await;
    assert!(!r.counting() && r.reboots() == 0);
    r.look(t + 3605).await;
    assert!(r.counting() && r.reboots() == 0, "a new countdown, and no restart without it");
}

/// The right is checked for each request, over HTTPS and over the stream.
#[tokio::test]
async fn who_may_postpone() {
    let r = Rig::new("rights").await;
    needed(&r);
    let t = r.run_needs_restart().await;
    let a = elevated_admin(&r.app).await;
    user_in(&r.app, &a, "looks", &[crate::perm::AUDITOR.id]).await;
    let v = web(&r.app, "looks", "user-password-1").await;
    let addr = serve(r.app.clone()).await;
    let token = device_token(&r.app, "tv").await;
    r.look(t).await;
    assert!(r.counting());
    // The banner is for everybody, the button is not.
    let s = v.get("/api/status").await.json;
    assert_eq!(s["restart_notice"]["can_postpone"], false, "{s}");
    assert_eq!(a.get("/api/status").await.json["restart_notice"]["can_postpone"], true);
    let url = "/api/jobs/system_updates/postpone";
    assert_eq!(v.post(url, json!({ "until": "hour" })).await.status, S::FORBIDDEN);
    assert!(r.counting());
    // An app that connects in the countdown gets the notice.
    let mut ws = super::stream::authed(addr, &token).await;
    let c = notice(&mut ws).await;
    assert!(matches!(c, Control::RestartNotice { seconds: Some(1..=600), can_postpone: false, .. }), "{c:?}");
    send(&mut ws, Control::PostponeRestart).await;
    let c = notice(&mut ws).await;
    assert!(matches!(c, Control::RestartNotice { seconds: Some(_), can_postpone: false, .. }), "refused: {c:?}");
    assert!(r.counting());
    assert_eq!(a.post(url, json!({ "until": "hour" })).await.status, S::OK);
    assert!(!r.counting());
    let c = notice(&mut ws).await;
    assert!(matches!(c, Control::RestartNotice { seconds: None, .. }), "the end: {c:?}");
    assert_eq!(r.audits("system.restart_postponed")[0].0, "admin");
    assert_eq!(a.post(url, json!({ "until": "year" })).await.status, S::UNPROCESSABLE_ENTITY);
}

async fn notice(ws: &mut super::stream::Ws) -> Control {
    loop {
        if let c @ Control::RestartNotice { .. } = next_ctl(ws).await {
            return c;
        }
    }
}

// ------------------------------------------------------------------ after the start

#[tokio::test]
async fn the_check_after_the_restart() {
    let mut r = Rig::new("after").await;
    r.app.addresses.list.send_replace(vec!["192.0.2.10:8443".into()]);
    let (log, _sub) = events();
    r.run_needs_restart().await;
    // The same start of the system: only the server restarted.
    restart::after_start(&r.app, &r.env(r.w.end), Duration::ZERO).await;
    assert!(r.audits("system.updates_checked").is_empty());
    let boot = |n: u32| Env { boot: format!("boot-{n}"), ..r.env(r.w.end) };
    let (two, three) = (boot(2), boot(3));
    restart::after_start(&r.app, &two, Duration::ZERO).await;
    assert!(job::state(&r.app).restart.is_none(), "done");
    let c = job::state(&r.app).checked.unwrap();
    assert!(c.ok, "{c:?}");
    assert!(alarms(&log).is_empty());
    let told = r.app.db.notices_all().unwrap();
    assert!(told.iter().any(|n| n.title.contains("restarted after system updates") && n.state == "ok"));
    restart::after_start(&r.app, &two, Duration::ZERO).await;
    assert_eq!(r.audits("system.updates_checked").len(), 1, "once");
    // The next month: the port does not answer, and the tunnel is down.
    r.helper.lock().unwrap().status.run.as_mut().unwrap().id += 1;
    job::follow(&r.app, &r.env(r.w.end)).await;
    r.port = None;
    // Bound and not listening: it refuses, and no other test can take the number and answer.
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.set_reuseaddr(true).unwrap();
    closed.bind(([127, 0, 0, 1], r.app.cfg.server.https_port).into()).unwrap();
    r.app.db.set_setting(crate::tunnel::KEY_ENABLED, "1").unwrap();
    restart::after_start(&r.app, &three, Duration::ZERO).await;
    let c = job::state(&r.app).checked.unwrap();
    assert!(!c.ok && c.text.contains("admin page") && c.text.contains("remote access"), "{c:?}");
    assert_eq!(alarms(&log).len(), 1);
}

// ------------------------------------------------------------------ the API

const URL: &str = "/api/jobs/system_updates";

#[tokio::test]
async fn the_schedule_over_the_api() {
    let r = Rig::new("api").await;
    let a = web(&r.app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post(URL, json!({ "every": "monthly" })).await.json["code"], "elevation_required");
    let a = elevated_admin(&r.app).await;
    let ok = json!({ "every": "monthly", "day": "last-friday", "from": "23:00", "to": "01:30", "restart": "needed" });
    let j = a.post(URL, ok).await;
    assert_eq!(j.status, S::OK, "{}", j.json);
    assert_eq!((&j.json["day"], &j.json["from"], &j.json["to"]), (&json!("last-friday"), &json!("23:00"), &json!("01:30")));
    assert_eq!(j.json["job"]["schedule"], "monthly");
    assert!(j.json["next"].as_i64().unwrap() > db::unix_now());
    let sched = r.audits("job.schedule");
    assert!(sched[0].1.contains("last Friday") && sched[0].1.contains("restart needed"), "{sched:?}");
    for bad in [
        json!({}),
        json!({ "day": "32" }),
        json!({ "from": "25:00" }),
        json!({ "restart": "always" }),
        json!({ "every": "daily" }),
        json!({ "from": "03:00", "to": "03:20" }),
        json!({ "day": "1", "to": "x" }),
    ] {
        assert_eq!(a.post(URL, bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    assert_eq!(a.get(URL).await.json["day"], "last-friday", "a refused request stores nothing");
    r.helper.lock().unwrap().status.unsupported = Some("no package manager".into());
    assert_eq!(a.post(URL, json!({ "every": "monthly" })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post(URL, json!({ "every": "off" })).await.status, S::OK);
}

/// Every way to the schedule, *Run now* and the restart choice needs
/// `system.manage` and elevation, also with another spelling of the address.
#[tokio::test]
async fn no_other_way_to_the_schedule_with_less_rights() {
    let r = Rig::new("ways").await;
    r.app.db.set_setting(job::KEY_EVERY, "off").unwrap();
    let a = elevated_admin(&r.app).await;
    // Everything but the right to manage the system.
    let perms: Vec<&str> = crate::perm::Perm::ALL.iter().map(|p| p.key()).filter(|k| *k != "system.manage").collect();
    let id = user_in(&r.app, &a, "most", &[]).await;
    assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "perms": perms })).await.status, S::OK);
    let most = web(&r.app, "most", "user-password-1").await;
    assert_eq!(most.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
    let plain = web(&r.app, "admin", ADMIN_PW.as_str()).await;
    let before = r.app.db.all_settings().unwrap().into_iter().filter(|(k, _)| k.starts_with("sysupdates.") || k == job::KEY_EVERY);
    let before: Vec<_> = before.collect();
    let monthly = json!({ "every": "monthly" });
    for (path, body) in [
        ("/api/jobs/system_updates", json!({ "every": "monthly", "restart": "needed" })),
        ("/api/jobs/system%5Fupdates", monthly.clone()),
        ("/api/jobs/%73ystem_updates", monthly.clone()),
        ("/api/jobs/system_updates/run", json!({})),
        ("/api/jobs/system%5Fupdates/run", json!({})),
        ("/api/jobs/system_updates/restart", json!({})),
        ("/api/backups/restore", json!({ "name": "x.tapkvmbak" })),
        ("/api/backups/restore/apply", json!({ "token": "x", "identity": "keep" })),
        ("/api/system/restore", json!({})),
    ] {
        let j = most.post(path, body.clone()).await;
        assert_eq!(j.status, S::FORBIDDEN, "{path}: {}", j.json);
        let j = plain.post(path, body).await;
        assert_eq!(j.json["code"], "elevation_required", "{path}: {} {}", j.status, j.json);
    }
    // The general settings route and the switches do not know these keys.
    let keys = json!({ "sysupdates.restart": "needed", "job.system_updates.every": "monthly" });
    let _ = most.post("/api/settings", keys).await;
    for id in ["system_updates", "job.system_updates.every", "sysupdates.restart"] {
        assert_eq!(most.post(&format!("/api/automations/{id}"), json!({ "on": true })).await.status, S::NOT_FOUND, "{id}");
    }
    let after = r.app.db.all_settings().unwrap().into_iter().filter(|(k, _)| k.starts_with("sysupdates.") || k == job::KEY_EVERY);
    assert_eq!(after.collect::<Vec<_>>(), before);
    assert_eq!(r.starts() + r.reboots(), 0);
    // `admin config`, also `import`: root only.
    let commit = crate::control::Ctl::ConfigCommit { changes: vec![(job::KEY_RESTART.into(), Some("needed".into()))] };
    assert!(crate::control::root_only(&commit) && !crate::control::peer_allowed(&commit, 1000, 999));
    // With the rights, the other spelling has the same checks as the usual one.
    r.helper.lock().unwrap().status.unsupported = Some("no package manager".into());
    assert_eq!(a.post("/api/jobs/system%5Fupdates", monthly.clone()).await.status, S::BAD_REQUEST);
    r.helper.lock().unwrap().status.unsupported = None;
    let j = a.post("/api/jobs/system%5Fupdates", monthly).await;
    assert_eq!((j.status, &j.json["schedule"]), (S::OK, &json!("monthly")), "{}", j.json);
}

/// What a job's schedule needs is what the list says, for each job.
#[tokio::test]
async fn each_schedule_needs_the_right_that_the_list_names() {
    let (app, _rx) = test_app();
    let plain = web(&app, "admin", ADMIN_PW.as_str()).await;
    for j in crate::jobs::JOBS.iter().filter(|j| !j.choices.is_empty()) {
        let weak = crate::jobs::set_perm(&format!("job.{}.every", j.id)) == crate::perm::Perm::SettingsManage;
        let r = plain.post(&format!("/api/jobs/{}", j.id), json!({ "every": "off" })).await;
        assert_eq!(r.json["code"] != "elevation_required", weak, "{}: {}", j.id, r.json);
    }
}

#[tokio::test]
async fn run_now_and_its_log_over_the_api() {
    let r = Rig::new("apirun").await;
    *r.app.clock.synced_override.lock().unwrap() = Some(Some(true));
    let a = elevated_admin(&r.app).await;
    user_in(&r.app, &a, "aud", &[crate::perm::AUDITOR.id]).await;
    let aud = web(&r.app, "aud", "user-password-1").await;
    assert_eq!(aud.get(URL).await.status, S::OK, "reading as the other jobs");
    assert_eq!(aud.get(&format!("{URL}/log")).await.json["lines"][0], "Setting up openssl");
    for path in ["", "/run", "/restart"] {
        assert_eq!(aud.post(&format!("{URL}{path}"), json!({})).await.status, S::FORBIDDEN, "{path}");
    }
    r.helper.lock().unwrap().refused = Some(Refusal::new("space", "too little free space"));
    let mut j = a.post(&format!("{URL}/run"), json!({})).await;
    // A test beside this one can make a backup: that is a refusal too.
    for _ in 0..200 {
        if !j.json["error"].as_str().unwrap_or("").contains("backup") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        j = a.post(&format!("{URL}/run"), json!({})).await;
    }
    assert_eq!((j.status, &j.json["error"]), (S::BAD_REQUEST, &json!("too little free space")));
    r.helper.lock().unwrap().refused = None;
    let mut j = a.post(&format!("{URL}/run"), json!({})).await;
    for _ in 0..200 {
        if j.status == S::OK {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        j = a.post(&format!("{URL}/run"), json!({})).await;
    }
    assert_eq!(j.status, S::OK, "{}", j.json);
    {
        let mut h = r.helper.lock().unwrap();
        h.status.run.as_mut().unwrap().changes =
            vec![Change { name: "openssl".into(), old: Some("3.5.1".into()), new: Some("3.5.2".into()) }];
    }
    r.end(RunStatus::Done, "1 package updated", &[], db::unix_now());
    let task = j.json["task"].as_i64().unwrap();
    eventually("the bell item ends", 10, || r.app.db.notice(task).unwrap().is_some_and(|n| n.state == "ok")).await;
    let d = a.get(URL).await.json;
    assert_eq!(d["helper"]["run"]["changes"][0]["new"], "3.5.2", "{d}");
    assert_eq!(d["job"]["history"][0]["by"], "admin");
    assert_eq!(r.audits("system.updates_start")[0].0, "admin");
}

#[tokio::test]
async fn restart_now_asks_when_someone_uses_the_device() {
    let r = Rig::new("apirestart").await;
    let a = elevated_admin(&r.app).await;
    let url = format!("{URL}/restart");
    assert_eq!(a.post(&url, json!({})).await.status, S::BAD_REQUEST, "no restart waits");
    r.run_needs_restart().await;
    let v = r.app.hub.register("anna".into(), None, "laptop".into(), "linux".into(), "192.0.2.7".into());
    let j = a.post(&url, json!({})).await;
    assert_eq!((j.status, &j.json["code"]), (S::CONFLICT, &json!("risk_required")), "{}", j.json);
    assert!(j.json.to_string().contains("anna watches"), "{}", j.json);
    assert_eq!(r.reboots(), 0);
    let j = a.post(&url, json!({ "risk_ack": "reboot.in_use" })).await;
    assert!(j.status == S::OK || j.json.to_string().contains("reboot.unsaved"), "{}", j.json);
    if j.status != S::OK {
        // Each answer counts only for its own question.
        let j = a.post(&url, json!({ "risk_ack": "reboot.unsaved" })).await;
        assert_eq!((j.status, &j.json["risk"]), (S::CONFLICT, &json!("reboot.in_use")), "{}", j.json);
        assert_eq!(a.post(&url, json!({ "risk_ack": "reboot.in_use,reboot.unsaved" })).await.status, S::OK);
    }
    assert_eq!(r.reboots(), 1);
    assert!(r.audits("system.reboot").iter().any(|x| x.0 == "admin"));
    r.app.hub.unregister(v.id);
}

/// The row never says "security updates only" unless the system is set so.
#[tokio::test]
async fn the_security_row_says_what_the_system_installs() {
    for (n, scope, only) in [(0, Scope::Security, true), (1, Scope::More, false), (2, Scope::All, false), (3, Scope::Unknown, false)] {
        let r = Rig::new(&format!("sec{n}")).await;
        r.helper.lock().unwrap().security = SecurityUpdates {
            available: true,
            on: true,
            program: "unattended-upgrades".into(),
            scope,
            last_run: Some(1_800_000_000),
            last_ok: Some(true),
            next_run: Some(1_800_080_000),
            ..Default::default()
        };
        let a = web(&r.app, "admin", ADMIN_PW.as_str()).await;
        let list = a.get("/api/jobs").await.json;
        let row = list["jobs"].as_array().unwrap().iter().find(|j| j["id"] == job::SECURITY_ID).unwrap().clone();
        assert_eq!(row["what"].as_str().unwrap().contains("security updates only"), only, "{row}");
        assert_eq!((&row["schedule"], &row["last"], &row["ok"]), (&json!("on"), &json!(1_800_000_000), &json!(true)));
        assert_eq!(row["next"], 1_800_080_000);
    }
    let r = Rig::new("secno").await;
    let a = web(&r.app, "admin", ADMIN_PW.as_str()).await;
    let list = a.get("/api/jobs").await.json;
    let row = list["jobs"].as_array().unwrap().iter().find(|j| j["id"] == job::SECURITY_ID).unwrap().clone();
    assert_eq!(row["schedule"], "not available");
}

// ------------------------------------------------------------------ the command line

/// `admin updates …` does what the page does, and the trail names root.
#[tokio::test]
async fn the_command_line_has_the_whole_job() {
    use crate::control::{Ctl, execute};
    let r = Rig::new("cli").await;
    *r.app.clock.synced_override.lock().unwrap() = Some(Some(true));
    let run = |line: &str| {
        use clap::Parser;
        let cli = crate::Cli::try_parse_from(["tapkvm-server", "admin", "updates"].into_iter().chain(line.split(' ')));
        let crate::Cmd::Admin(args) = cli.unwrap_or_else(|e| panic!("{line}: {e}")).cmd else { panic!("{line}") };
        let c = crate::cli::ctl_of(args);
        // As the socket sends it.
        let c: Ctl = serde_json::from_value(serde_json::to_value(c).unwrap()).unwrap();
        let app = r.app.clone();
        async move { execute(&app.db, Some(&app), c).await.map_err(|e| e.to_string()) }
    };
    let d = run("schedule monthly --day last-friday --from 23:00 --to 01:30 --restart needed").await.unwrap();
    assert_eq!((&d["day"], &d["from"], &d["restart"]["mode"]), (&json!("last-friday"), &json!("23:00"), &json!("needed")));
    assert_eq!(r.audits("job.schedule")[0].0, "cli(root)");
    assert_eq!(run("schedule --day 15").await.unwrap()["job"]["schedule"], "monthly", "only the given value changes");
    assert!(run("schedule --day 32").await.is_err());
    assert!(run("schedule --from 03:00 --to 03:10").await.unwrap_err().contains("at least 30 minutes"));
    assert_eq!(run("log").await.unwrap()["lines"][0], "Setting up openssl");
    assert!(run("restart").await.unwrap_err().contains("no restart is waiting"));
    assert!(run("postpone").await.unwrap_err().contains("no restart is waiting"));

    r.helper.lock().unwrap().refused = Some(Refusal::new("space", "too little free space"));
    // A test beside this one can make a backup: that is a refusal too.
    let mut e = run("run").await.unwrap_err();
    for _ in 0..200 {
        if !e.contains("backup") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        e = run("run").await.unwrap_err();
    }
    assert_eq!(e, "too little free space");
    r.helper.lock().unwrap().refused = None;
    assert_eq!(r.starts(), 1, "the refused one");

    // A run of the schedule that needs a restart.
    job::settle(&r.app, &r.env(r.w.start - 86_400));
    r.app.db.set_setting(job::KEY_RESTART, "ask").unwrap();
    for _ in 0..200 {
        if run("run").await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The command looks at the real start of this system.
    r.helper.lock().unwrap().status.run.as_mut().unwrap().boot_id = Env::live(&r.app).boot;
    r.end(RunStatus::Done, "3 packages updated", &["a new kernel is installed"], db::unix_now());
    let d = run("status").await.unwrap();
    assert_eq!(d["restart"]["pending"]["reason"], "a new kernel is installed", "{d}");
    assert_eq!(r.audits("system.updates_start")[0].0, "cli(root)");
    assert!(run("postpone").await.unwrap()["after"].as_i64().unwrap() > db::unix_now() + 3000);
    assert!(run("postpone --window").await.is_ok());
    assert_eq!(r.audits("system.restart_postponed").len(), 2);
    let v = r.app.hub.register("anna".into(), None, "laptop".into(), "linux".into(), "192.0.2.7".into());
    let e = run("restart").await.unwrap_err();
    assert!(e.contains("anna watches") && e.contains("--force"), "{e}");
    assert_eq!(r.reboots(), 0);
    // The test database is in memory: there is no disk to save to.
    let done = run("restart --force").await;
    assert!(done.is_ok() || done.as_ref().unwrap_err().contains("Could not save"), "{done:?}");
    assert_eq!(r.reboots(), usize::from(done.is_ok()));
    assert!(r.audits("system.reboot").iter().any(|x| x.0 == "cli(root)"));
    r.app.hub.unregister(v.id);
}
