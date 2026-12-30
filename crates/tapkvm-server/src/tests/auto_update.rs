//! The update that TapKVM installs by itself (D199): on unless turned off, at night, and
//! never while somebody uses the box.

use super::*;
use crate::netctl::NetdResponse;
use crate::tests::{FakeNetd, test_app_netd};
use serde_json::json;
use std::sync::Arc;

fn night() -> Facts {
    Facts { on: true, held: false, failed: false, clock_trusted: true, hour: 3, busy: None }
}

#[test]
fn it_installs_only_at_night_when_nothing_would_be_interrupted() {
    assert_eq!(decide(night()), Step::Install);
    assert_eq!(decide(Facts { hour: 4, ..night() }), Step::Install);
    for hour in (0..24).filter(|h| ![3, 4].contains(h)) {
        assert!(matches!(decide(Facts { hour, ..night() }), Step::Wait(_)), "{hour}:00");
    }
    assert_eq!(decide(Facts { busy: Some("ann controls the source".into()), ..night() }), Step::Wait("ann controls the source".into()));
    assert!(matches!(decide(Facts { clock_trusted: false, ..night() }), Step::Wait(_)), "the hour is not known");
}

#[test]
fn it_never_installs_when_off_on_hold_or_after_a_failure() {
    assert_eq!(decide(Facts { on: false, ..night() }), Step::Tell);
    assert_eq!(decide(Facts { held: true, ..night() }), Step::Held);
    assert_eq!(decide(Facts { failed: true, ..night() }), Step::Failed);
    // Also by day: it must not promise an installation that never comes.
    assert_eq!(decide(Facts { held: true, hour: 12, ..night() }), Step::Held);
    assert_eq!(decide(Facts { failed: true, hour: 12, ..night() }), Step::Failed);
}

#[test]
fn unset_is_on_and_a_stored_zero_stays_off() {
    let (app, _rx) = crate::tests::test_app();
    assert!(app.db.setting(KEY).unwrap().is_none(), "a new box stores nothing");
    assert!(on(&app));
    assert_eq!(crate::config_schema::find(KEY).unwrap().default, "1", "`admin config` shows the same");
    app.db.set_setting(KEY, "0").unwrap();
    assert!(!on(&app));
    app.db.set_setting(KEY, "1").unwrap();
    assert!(on(&app));
}

fn helper(name: &str, status: serde_json::Value) -> FakeNetd {
    FakeNetd::start(name, move |r| match r["cmd"].as_str() {
        Some("update_status") => NetdResponse::ok(status.clone()),
        Some("update_github_check") => {
            NetdResponse::ok(json!({ "repo": r["repo"], "newer": true, "installable": true, "latest": "99.0.0" }))
        }
        Some("update_github_install") => NetdResponse::ok(json!({ "release": "99.0.0-1" })),
        _ => NetdResponse::err("unexpected"),
    })
}

fn box_with(name: &str, status: serde_json::Value) -> (Arc<App>, FakeNetd, std::path::PathBuf) {
    let n = helper(name, status);
    let (app, _rx, dir) = test_app_netd(name, &n);
    app.db.set_setting("update.github_repo", "acme/kvm").unwrap();
    (app, n, dir)
}

/// A time in the quiet hours, and one outside them.
fn at(quiet: bool) -> i64 {
    (0..24).map(|h| 1_800_000_000 + h * 3600).find(|t| crate::jobs::quiet_hour(crate::jobs::local_hour(*t)) == quiet).unwrap()
}

#[tokio::test]
async fn a_version_waits_for_the_night_and_for_the_people_who_use_the_box() {
    // Other tests open terminals, and those count here.
    let _t = crate::terminal::SLOT_TESTS.lock().await;
    let _c = crate::console::SLOT_TESTS.lock().await;
    let (app, _n, _d) = box_with("auto-wait", json!({ "channel": "installer", "busy": false, "work": [] }));
    let (day, quiet) = (at(false), at(true));
    assert!(!due(&app, quiet, true, None), "nothing was found yet");
    app.db.set_setting(WAITING, "99.0.0 1800000000").unwrap();
    assert!(due(&app, quiet, true, None));
    assert!(!due(&app, day, true, None));
    assert!(!due(&app, quiet, false, None), "the clock is not set");
    assert!(!due(&app, quiet, true, Some(60)), "GitHub is not asked each minute");
    assert!(due(&app, quiet, true, Some(RETRY)));
    // Somebody watches.
    let v = app.hub.register("ann".into(), None, "laptop".into(), "linux".into(), "192.0.2.7".into());
    assert_eq!(in_use(&app).as_deref(), Some("someone watches"));
    assert!(!due(&app, quiet, true, None));
    app.hub.unregister(v.id);
    assert!(due(&app, quiet, true, None));
    // A full-screen display is on day and night too, and it comes back by itself.
    let v = app.hub.register("hall".into(), None, "screen".into(), "linux".into(), "192.0.2.9".into());
    app.hub.mark_display(v.id);
    assert!(due(&app, quiet, true, None));
    app.hub.unregister(v.id);
    // The camera stream of Home Assistant runs day and night.
    let v = app.hub.register("ha".into(), None, "camera".into(), crate::ha::PLATFORM.into(), "192.0.2.8".into());
    assert!(due(&app, quiet, true, None));
    app.hub.unregister(v.id);
    app.recorder.status.lock().unwrap().active = true;
    assert_eq!(in_use(&app).as_deref(), Some("a recording runs"));
    assert!(!due(&app, quiet, true, None));
    app.recorder.status.lock().unwrap().active = false;
    // Turned off, failed here before, or installed in the meantime.
    app.db.set_setting(KEY, "0").unwrap();
    assert!(!due(&app, quiet, true, None));
    app.db.set_setting(KEY, "1").unwrap();
    crate::api::note_failed_release(&app, "99.0.0-1800000000-1");
    assert!(!due(&app, quiet, true, None));
    app.db.set_setting("update.github_failed", "").unwrap();
    app.db.set_setting(WAITING, concat!(env!("CARGO_PKG_VERSION"), " 1800000000")).unwrap();
    assert!(!due(&app, quiet, true, None));
}

/// The whole job against a stand-in for the root helper, at the hour of this computer.
#[tokio::test]
async fn the_job_asks_the_helper_to_install_only_when_the_decision_says_so() {
    let held = json!({ "channel": "deb", "busy": false, "work": [], "package": { "held": true, "in_step": true } });
    let (app, n, _d) = box_with("auto-deb", held);
    for by in ["schedule", "admin"] {
        let said = crate::jobs::update_check(&app, by).await.unwrap();
        assert!(said.contains("99.0.0") && said.contains("hold"), "{said}");
    }
    assert!(n.sent("update_github_install").is_empty());
    assert_eq!(app.db.setting(WAITING).unwrap().unwrap_or_default(), "", "a version on hold waits for nothing");

    let (app, n, _d) = box_with("auto-seen", json!({ "channel": "installer", "busy": false, "work": [] }));
    let _v = app.hub.register("ann".into(), None, "laptop".into(), "linux".into(), "192.0.2.7".into());
    let said = crate::jobs::update_check(&app, "admin").await.unwrap();
    assert!(said.contains("99.0.0"), "{said}");
    assert!(n.sent("update_github_install").is_empty(), "somebody watches: {said}");
    // It waits from the first time it was found, and a person hears of it after days.
    let (version, since) = waiting(&app).unwrap();
    assert_eq!(version, "99.0.0");
    assert!(!waits_long(&app, since + 86_400) && waits_long(&app, since + 3 * 86_400));
    app.db.set_setting(WAITING, "99.0.0 1800000000").unwrap();
    crate::jobs::update_check(&app, "schedule").await.unwrap();
    assert_eq!(waiting(&app).unwrap().1, 1_800_000_000);

    // The helper installs already, or cannot say what it does.
    for status in [json!({ "channel": "installer", "busy": true }), json!({ "channel": "installer", "work": ["lynis_scan"] })] {
        let (app, n, _d) = box_with("auto-busy", status);
        crate::jobs::update_check(&app, "schedule").await.unwrap();
        assert!(n.sent("update_github_install").is_empty());
    }
}

/// The scheduler starts the job for a version that waits, although the job ran a short time ago.
#[tokio::test]
async fn the_scheduler_comes_back_in_the_night() {
    let _t = crate::terminal::SLOT_TESTS.lock().await;
    let _c = crate::console::SLOT_TESTS.lock().await;
    let (app, _n, _d) = box_with("auto-tick", json!({ "channel": "installer", "busy": false, "work": [] }));
    let started = |now: i64| {
        let app = app.clone();
        async move {
            for j in crate::jobs::JOBS {
                app.db.set_setting(&format!("job.{}.last", j.id), &now.to_string()).unwrap();
            }
            let ids: Arc<std::sync::Mutex<Vec<&'static str>>> = Arc::default();
            let i = ids.clone();
            let look = crate::jobs::tick(&app, now, true, move |id| {
                let i = i.clone();
                async move { i.lock().unwrap().push(id) }
            });
            for h in look.await {
                h.await.unwrap();
            }
            ids.lock().unwrap().contains(&"update_check")
        }
    };
    assert!(!started(at(true)).await, "nothing waits");
    app.db.set_setting(WAITING, "99.0.0 1800000000").unwrap();
    assert!(!started(at(false)).await, "by day");
    assert!(started(at(true)).await);
    app.db.set_setting("job.update_check.every", "off").unwrap();
    assert!(!started(at(true)).await, "without the check, nothing installs by itself");
}

/// D224: apt or dnf did not get the last version, for example because GitHub was not there.
#[tokio::test]
async fn the_daily_look_also_brings_the_package_record_up_to_date() {
    let package = |in_step: bool, held: bool, busy: bool| json!({ "channel": "rpm", "busy": busy, "work": [], "package": { "in_step": in_step, "held": held } });
    for (name, status, tries) in [
        ("rec-behind", package(false, false, false), 1),
        ("rec-right", package(true, false, false), 0),
        ("rec-held", package(false, true, false), 0),
        ("rec-works", package(false, false, true), 0),
        ("rec-none", json!({ "channel": "installer", "busy": false, "work": [], "package": null }), 0),
    ] {
        let n = FakeNetd::start(name, move |r| match r["cmd"].as_str() {
            Some("update_status") => NetdResponse::ok(status.clone()),
            Some("update_github_check") => NetdResponse::ok(json!({ "newer": false, "latest": "1.0.0" })),
            Some("update_package_record") => NetdResponse::ok(json!({ "started": true })),
            _ => NetdResponse::err("unexpected"),
        });
        let (app, _rx, _d) = test_app_netd(name, &n);
        app.db.set_setting("update.github_repo", "acme/kvm").unwrap();
        let said = crate::jobs::update_check(&app, "admin").await.unwrap();
        assert_eq!(n.sent("update_package_record").len(), tries, "{name}: {said}");
        assert!(said.starts_with("up to date") && said.contains("package record") == (tries == 1), "{name}: {said}");
    }
}
