//! Settings pages and updates through the real router (api/settings.rs,
//! api/update.rs): TLS cipher order, video settings,
//! audit forwarding, alert tests, scheduled backups, the input
//! buttons, and the update card's GitHub source, install, upload and
//! going back against a fake root helper.

use super::perms::{elevated_admin, user_in, web};
use super::*;
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;

fn audit_of(app: &App, action: &str) -> Vec<(String, String)> {
    app.db.audit_list(0, None, action).unwrap().into_iter().filter(|r| r.action == action).map(|r| (r.target, r.result)).collect()
}

async fn auditor(app: &Arc<App>) -> Http {
    user_in(app, &elevated_admin(app).await, "aud", &[crate::perm::AUDITOR.id]).await;
    web(app, "aud", "user-password-1").await
}

/// D59: the preferred cipher is a security setting (elevated, audited); every
/// choice stays encrypted.
#[tokio::test]
async fn tls_cipher_order() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let g = a.get("/api/tls/ciphers").await;
    assert_eq!((g.status, g.json["order"].as_str()), (S::OK, Some("auto")));
    assert_eq!(g.json["choices"], json!(["auto", "chacha", "aes"]));
    assert!(g.json["aes_hardware"].is_boolean() && g.json["active"].is_string());
    assert_eq!(a.post("/api/tls/ciphers", json!({ "order": "chacha" })).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/tls/ciphers", json!({ "order": "rot13" })).await.status, S::BAD_REQUEST);
    let r = a.post("/api/tls/ciphers", json!({ "order": "chacha" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(a.get("/api/tls/ciphers").await.json["order"], "chacha");
    assert!(audit_of(&app, "tls.ciphers")[0].0.starts_with("auto → chacha"));
    let aud = auditor(&app).await;
    assert_eq!(aud.get("/api/tls/ciphers").await.status, S::OK, "read-only roles can look");
    assert_eq!(aud.post("/api/tls/ciphers", json!({ "order": "aes" })).await.status, S::FORBIDDEN);
}

#[tokio::test]
async fn video_settings_colour_and_fallback() {
    let (app, mut rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    app.db.set_setting("video.edid_fallback", "1080p25").unwrap();
    assert_eq!(a.post("/api/settings", json!({ "edid_color": "cmyk" })).await.status, S::BAD_REQUEST);
    while rx.try_recv().is_ok() {}
    assert_eq!(a.post("/api/settings", json!({ "edid_color": "rgb", "reset_edid_fallback": true })).await.status, S::OK);
    assert_eq!(app.db.setting("video.edid_color").unwrap().as_deref(), Some("rgb"));
    assert_eq!(app.db.setting("video.edid_fallback").unwrap().as_deref(), Some(""));
    let cmds: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok()).map(|c| format!("{c:?}")).collect();
    assert_eq!(cmds, ["ApplyQuality", "Rescan"], "a new colour format re-sends the EDID");
    let g = a.get("/api/settings").await.json;
    assert_eq!(g["edid_color"], "rgb");
    assert_eq!(audit_of(&app, "settings.change")[0].0, "video.edid_fallback reset, video.edid_color=rgb");
    // The input buttons.
    assert_eq!(a.post("/api/input/restart", json!({})).await.status, S::OK);
    assert_eq!(format!("{:?}", rx.try_recv().unwrap()), "Restart");
    assert_eq!(a.post("/api/input/rescan", json!({})).await.status, S::OK);
    assert_eq!(format!("{:?}", rx.try_recv().unwrap()), "Rescan");
    assert_eq!((audit_of(&app, "input.restart").len(), audit_of(&app, "input.rescan").len()), (1, 1));
    assert_eq!(auditor(&app).await.post("/api/input/restart", json!({})).await.status, S::FORBIDDEN);
    // D142: forcing the one mode is saved, shown and audited.
    assert_eq!(a.post("/api/settings", json!({ "edid_force": true })).await.status, S::OK);
    assert_eq!(app.db.setting("video.edid_force").unwrap().as_deref(), Some("1"));
    assert_eq!(audit_of(&app, "settings.change")[0].0, "video.edid_force=1");
    assert_eq!(a.get("/api/settings").await.json["edid_force"], true);
    assert_eq!(a.post("/api/settings", json!({ "edid_force": false })).await.status, S::OK);
    assert_eq!(app.db.setting("video.edid_force").unwrap().as_deref(), Some("0"));
}

#[tokio::test]
async fn sign_in_rules() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let s = a.get("/api/sign-in-rules").await.json;
    assert_eq!((s["require_totp"].as_bool(), s["limits"]["password_min_length"].clone()), (Some(false), json!([8, 64])));
    assert!(s["password_min_length"].as_u64().unwrap() >= 8);
    assert_eq!(
        a.post("/api/terminal", json!({ "enabled": false, "users": ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"] })).await.status,
        S::BAD_REQUEST
    );
}

/// D114: where audit entries are copied: elevated, checked, and a webhook's
/// secret path never lands in the audit trail.
#[tokio::test]
async fn audit_forwarding_settings() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let g = a.get("/api/audit/forward").await;
    assert_eq!((g.status, g.json["target"].as_str()), (S::OK, Some("")));
    assert!(g.json.get("status").is_some());
    let hook = json!({ "target": "https://hooks.example/s3cr3t/token?k=1" });
    assert_eq!(a.post("/api/audit/forward", hook.clone()).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(a.post("/api/audit/forward", json!({ "target": "http://plain.example/x" })).await.status, S::BAD_REQUEST);
    let r = a.post("/api/audit/forward", json!({ "target": "tls://log.example:6514", "tls_fingerprint": "zz" })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert_eq!(a.post("/api/audit/forward", hook).await.status, S::OK);
    assert_eq!(a.get("/api/audit/forward").await.json["target"], "https://hooks.example/s3cr3t/token?k=1");
    let fp = "ab".repeat(32);
    assert_eq!(
        a.post(
            "/api/audit/forward",
            json!({ "target": " tcp://10.0.0.5:514 ", "tls_fingerprint": fp, "risk_ack": crate::risk::FORWARD_CLEARTEXT })
        )
        .await
        .status,
        S::OK
    );
    assert_eq!(app.db.setting("audit.forward.target").unwrap().as_deref(), Some("tcp://10.0.0.5:514"), "trimmed");
    assert_eq!(a.post("/api/audit/forward", json!({ "target": "" })).await.status, S::OK);
    let rows: Vec<String> = audit_of(&app, "audit.forward").into_iter().map(|r| r.0).collect();
    assert_eq!(rows, ["off", "tcp://10.0.0.5:514", "https://hooks.example/…"]);
    assert!(!app.db.audit_list(0, None, "").unwrap().iter().any(|r| r.target.contains("s3cr3t")));
}

/// G8: the test button needs a destination, reports each channel, and is audited.
#[tokio::test]
async fn alert_test_reports_each_channel() {
    let (app, _rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let r = a.post("/api/alerts/test", json!({})).await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_REQUEST, Some("no alert destination configured")));
    // Nothing listens on port 9 here: the delivery fails, and says so.
    app.db.set_setting("alerts.webhook_url", "https://127.0.0.1:9/hook").unwrap();
    let r = a.post("/api/alerts/test", json!({})).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let res = r.json["results"].as_array().unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!((res[0]["ok"].as_bool(), res[0]["error"].is_string()), (Some(false), true), "{res:?}");
    assert_eq!(audit_of(&app, "alerts.test"), [(String::new(), "failed".to_string())]);
    assert_eq!(auditor(&app).await.post("/api/alerts/test", json!({})).await.status, S::FORBIDDEN);
}

#[tokio::test]
async fn backup_now_and_schedule_through_the_helper() {
    let n = FakeNetd::start("set-backup", |r| match r["cmd"].as_str() {
        Some("backup_to_dir") => NetdResponse::ok(json!({ "name": "b.tapkvmbak", "path": "/x/b.tapkvmbak", "size": 10, "removed": [] })),
        Some("storage_dir") if r["path"].as_str().is_some_and(|p| p.contains("denied")) => NetdResponse::err("not allowed here"),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("set-backup", &n);
    let a = elevated_admin(&app).await;
    let inside = crate::storage_locations::internal_root(&app.cfg.server.data_dir).join("tapkvm").to_string_lossy().into_owned();
    let r = a.post("/api/backup/schedule", json!({ "schedule": "daily", "dir": inside, "keep": 3 })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(n.sent("storage_dir")[0]["path"].as_str(), Some(inside.as_str()), "the helper makes the folder");
    let denied = format!("{inside}/denied");
    assert_eq!(a.post("/api/backup/schedule", json!({ "schedule": "daily", "dir": denied })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/backup/schedule", json!({ "schedule": "daily", "dir": inside, "keep": 0 })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/backup/schedule", json!({ "schedule": "daily" })).await.status, S::BAD_REQUEST, "a folder is needed");
    assert_eq!(a.post("/api/backup/schedule", json!({ "schedule": "off", "dir": "/a/../b" })).await.status, S::BAD_REQUEST);
    assert_eq!(app.db.setting("backup.keep").unwrap().as_deref(), Some("3"), "a refused change keeps the old one");
    // Off with the memory folder: made directly, no helper.
    let ram = crate::storage_locations::ram_root().join("tapkvm-test-backups").to_string_lossy().into_owned();
    assert_eq!(a.post("/api/backup/schedule", json!({ "schedule": "off", "dir": ram })).await.status, S::OK);
    assert!(std::path::Path::new(&ram).is_dir());
    let _ = std::fs::remove_dir_all(&ram);
    a.post("/api/backup/schedule", json!({ "schedule": "weekly", "dir": inside })).await;
    let r = a.post("/api/backup/run", json!({})).await;
    assert_eq!((r.status, r.json["name"].as_str()), (S::OK, Some("b.tapkvmbak")), "{}", r.json);
    assert_eq!(audit_of(&app, "backup.run"), [("b.tapkvmbak".to_string(), "ok".to_string())], "the entry names the backup");
    let _ = std::fs::remove_dir_all(dir);
}

/// Off must not depend on the thing that is broken: a share that is gone.
#[tokio::test]
async fn the_backup_schedule_can_be_turned_off_without_its_share() {
    let n = FakeNetd::start("set-backup-off", |_| NetdResponse::ok(json!({})));
    let (app, _rx, dir) = test_app_netd("set-backup-off", &n);
    let share = json!([{ "name": "gone-nas", "kind": "nfs", "server": "nas.example", "path": "/export" }]);
    app.db.set_setting("shares.list", &share.to_string()).unwrap();
    let on_share = "/mnt/tapkvm/gone-nas/backups";
    app.db.set_setting("backup.schedule", "daily").unwrap();
    app.db.set_setting("backup.dir", on_share).unwrap();
    let a = elevated_admin(&app).await;
    let r = a.post("/api/backup/schedule", json!({ "schedule": "weekly", "dir": on_share })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "a schedule needs its folder: {}", r.json);
    assert_eq!(app.db.setting("backup.schedule").unwrap().as_deref(), Some("daily"));
    let r = a.post("/api/backup/schedule", json!({ "schedule": "off", "dir": on_share })).await;
    assert_eq!((r.status, r.json["schedule"].as_str()), (S::OK, Some("off")), "{}", r.json);
    assert_eq!(app.db.setting("backup.schedule").unwrap().as_deref(), Some("off"));
    let _ = std::fs::remove_dir_all(dir);
}

fn update_helper(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("update_status") => NetdResponse::ok(json!({ "running_version": "1.0.14" })),
        Some("update_github_check") if r["repo"] == "acme/broken" => NetdResponse::err("GitHub said 404"),
        Some("update_github_check") => {
            NetdResponse::ok(json!({ "repo": r["repo"], "newer": true, "latest": "1.0.15", "release": "1.0.15" }))
        }
        Some("update_github_install") if r["repo"] == "acme/broken" => NetdResponse::err("download failed"),
        Some("update_github_install") => {
            assert!(std::path::Path::new(r["db_snapshot"].as_str().unwrap()).exists(), "a database copy goes with the release we leave");
            NetdResponse::ok(json!({ "release": "1.0.15-1800000000-1" }))
        }
        Some("update_apply") => NetdResponse::ok(json!({ "release": "1.0.15-1800000000-2" })),
        Some("update_rollback") => NetdResponse::ok(json!({ "to": "1.0.13-1700000000-1" })),
        _ => NetdResponse::err("unexpected"),
    })
}

/// D199: a box that never saved the choice installs by itself, and each page says so.
#[tokio::test]
async fn automatic_updates_show_as_on_until_an_administrator_turns_them_off() {
    let n = update_helper("upd-auto");
    let (app, _rx, dir) = test_app_netd("upd-auto", &n);
    let a = elevated_admin(&app).await;
    let shown = || async {
        let check = a.get("/api/compliance").await.json;
        let row = check["checks"].as_array().unwrap().iter().find(|c| c["id"] == "self_update").cloned().unwrap();
        (a.get("/api/update").await.json["github"]["auto"].as_bool().unwrap(), row["status"].as_str().unwrap().to_string())
    };
    app.db.set_setting("update.github_repo", "acme/kvm").unwrap();
    assert_eq!(shown().await, (true, "pass".into()));
    assert_eq!(a.post("/api/update/github/settings", json!({ "repo": "acme/kvm", "auto": false })).await.status, S::OK);
    assert_eq!(shown().await, (false, "warn".into()));
    let _ = std::fs::remove_dir_all(dir);
}

/// D133, D138: the GitHub source, the check, and installing from it.
#[tokio::test]
async fn updates_from_github() {
    let n = update_helper("upd-gh");
    let (app, _rx, dir) = test_app_netd("upd-gh", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    app.db.set_setting("update.github_repo", "off").unwrap();
    let r = a.get("/api/update/github").await;
    assert_eq!(r.status, S::BAD_GATEWAY);
    assert!(r.json["error"].as_str().unwrap().contains("no GitHub repository"));
    assert_eq!(a.post("/api/update/github/settings", json!({ "repo": "acme/kvm", "auto": true })).await.json["code"], "elevation_required");
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let r = a.post("/api/update/github", json!({})).await;
    assert_eq!(r.status, S::BAD_GATEWAY, "nothing to install from");
    assert_eq!(a.post("/api/update/github/settings", json!({ "repo": "not a repo", "auto": false })).await.status, S::BAD_REQUEST);
    assert_eq!(a.post("/api/update/github/settings", json!({ "repo": "off", "auto": true })).await.status, S::OK);
    assert_eq!(app.db.setting("update.github_auto").unwrap().as_deref(), Some("0"), "nothing to install by itself from");
    assert_eq!(a.post("/api/update/github/settings", json!({ "repo": " acme/kvm ", "auto": true })).await.status, S::OK);
    assert_eq!(app.db.setting("update.github_auto").unwrap().as_deref(), Some("1"));
    assert_eq!(audit_of(&app, "update.github_settings")[0].0, "repo=acme/kvm, auto=1");
    let c = a.get("/api/update/github").await;
    assert_eq!((c.status, c.json["release"].as_str()), (S::OK, Some("1.0.15")));
    assert!(c.json["checked"].is_u64());
    let st = a.get("/api/update").await.json;
    assert_eq!((st["github"]["repo"].as_str(), st["github"]["auto"].as_bool()), (Some("acme/kvm"), Some(true)));
    assert_eq!(st["github"]["last"]["release"], "1.0.15", "the last check is remembered");
    // 1.0.15: what a check finds is in the audit trail once, not on every look.
    assert_eq!(audit_of(&app, "update.check"), [("acme/kvm".to_string(), "TapKVM 1.0.15 is out".to_string())]);
    assert_eq!(a.get("/api/update/github").await.status, S::OK);
    assert_eq!(audit_of(&app, "update.check").len(), 1, "the same finding again is not repeated");
    assert_eq!(app.db.audit_list(0, None, "update.check").unwrap()[0].actor, "admin", "who asked");
    let i = a.post("/api/update/github", json!({})).await;
    assert_eq!((i.status, i.json["release"].as_str()), (S::OK, Some("1.0.15-1800000000-1")));
    let rows = audit_of(&app, "update.github");
    assert_eq!(rows[0].1, "started");
    assert!(rows[0].0.starts_with("acme/kvm: from ") && rows[0].0.ends_with(" to 1.0.15-1800000000-1"), "{rows:?}");
    // A repository that fails: the check and the install say so.
    app.db.set_setting("update.github_repo", "acme/broken").unwrap();
    let r = a.get("/api/update/github").await;
    assert_eq!((r.status, r.json["error"].as_str()), (S::BAD_GATEWAY, Some("GitHub said 404")));
    assert_eq!(audit_of(&app, "update.check")[0], ("acme/broken".to_string(), "failed: GitHub said 404".to_string()));
    a.get("/api/update/github").await;
    assert_eq!(audit_of(&app, "update.check").len(), 2, "the same failure again is not repeated");
    assert_eq!(a.post("/api/update/github", json!({})).await.status, S::BAD_GATEWAY);
    assert_eq!(audit_of(&app, "update.github")[0].1, "download failed");
    // An auditor reads the card but installs nothing.
    let aud = auditor(&app).await;
    assert_eq!(aud.get("/api/update").await.status, S::OK);
    assert_eq!(aud.post("/api/update/github", json!({})).await.status, S::FORBIDDEN);
    let _ = std::fs::remove_dir_all(dir);
}

/// D142 accepted risks on updates: an older package, and a package manager that
/// looks after this install, are asked about; the acknowledgement reaches the
/// root helper as a flag. A downgrade is asked every time, a package-managed
/// install once.
#[tokio::test]
async fn update_risks_ask_first_and_reach_the_helper_as_flags() {
    let n = FakeNetd::start("upd-risk", |r| match r["cmd"].as_str() {
        Some("update_apply") if r["allow_package_managed"] != true => {
            NetdResponse::err("[update.package_managed] TapKVM was installed from a .deb here: update it with apt")
        }
        Some("update_apply") if r["allow_downgrade"] != true => {
            NetdResponse::err("[update.downgrade] this package is TapKVM 1.0.1, older than the running 1.0.14")
        }
        Some("update_apply") => NetdResponse::ok(json!({ "release": "1.0.1-1800000000-1" })),
        Some("update_github_install") if r["allow_package_managed"] != true => {
            NetdResponse::err("[update.package_managed] TapKVM was installed from a .deb here: update it with apt")
        }
        Some("update_github_install") => NetdResponse::ok(json!({ "release": "1.0.15-1800000000-1" })),
        _ => NetdResponse::err("unexpected"),
    });
    let (app, _rx, dir) = test_app_netd("upd-risk", &n);
    let a = elevated_admin(&app).await;
    let pkg = b"package bytes";
    let r = a.post_raw("/api/update", pkg).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("update.package_managed")), "{:?}", r.json);
    assert!(r.json["reason"].as_str().unwrap().starts_with("TapKVM was installed from a .deb here"), "{:?}", r.json);
    let r = a.post_raw("/api/update?risk_ack=update.package_managed", pkg).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("update.downgrade")), "{:?}", r.json);
    let r = a.post_raw("/api/update?risk_ack=update.downgrade", pkg).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let sent = n.sent("update_apply");
    assert_eq!((sent[0]["allow_package_managed"].as_bool(), sent[0]["allow_downgrade"].as_bool()), (Some(false), Some(false)));
    assert_eq!(sent.last().unwrap()["allow_package_managed"], true, "the package-managed acceptance is kept");
    assert_eq!(sent.last().unwrap()["allow_downgrade"], true);
    // A downgrade asks again; the package-managed question doesn't.
    let r = a.post_raw("/api/update", pkg).await;
    assert_eq!(r.json["risk"], "update.downgrade");
    assert_eq!(audit_of(&app, "risk.accepted").len(), 2);
    // GitHub install: the saved acceptance is enough.
    app.db.set_setting("update.github_repo", "acme/kvm").unwrap();
    let r = a.post("/api/update/github", json!({})).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(n.sent("update_github_install")[0]["allow_package_managed"], true);
    // After a reset it asks again, through the GitHub path too.
    assert_eq!(a.post("/api/risk/reset", json!({ "code": "update.package_managed" })).await.status, S::OK);
    let r = a.post("/api/update/github", json!({})).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("update.package_managed")), "{:?}", r.json);
    let r = a.post("/api/update/github", json!({ "risk_ack": "update.package_managed" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let _ = std::fs::remove_dir_all(dir);
}

/// D142: video beyond the board profile's recommended limits is a risk to
/// accept, kept until it is turned off again; the question writes nothing.
#[tokio::test]
async fn video_beyond_the_board_limit_asks_first_and_is_kept() {
    crate::api::settings::TEST_BOARD_VIDEO
        .with(|t| *t.borrow_mut() = Some(crate::board::Video { max_fps_1080: 0, max_bitrate_kbps: 2500, ..Default::default() }));
    let (app, mut rx) = test_app();
    // The limit is read when the pipeline starts, so a change restarts it.
    let mut restarts = move || {
        let mut n = 0;
        while let Ok(c) = rx.try_recv() {
            n += usize::from(matches!(c, SupervisorCmd::Restart));
        }
        n
    };
    let a = elevated_admin(&app).await;
    let r = a.post("/api/settings", json!({ "beyond_board_limit": true, "audio_enabled": false })).await;
    assert_eq!((r.status, r.json["risk"].as_str()), (S::CONFLICT, Some("video.board_limit")), "{:?}", r.json);
    assert!(r.json["reason"].as_str().unwrap().contains("2500 kbit/s"), "{:?}", r.json);
    assert!(app.db.setting("audio.enabled").unwrap().is_none(), "nothing written on the question");
    assert_eq!(restarts(), 0);
    let r = a.post("/api/settings", json!({ "beyond_board_limit": true, "risk_ack": "video.board_limit" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert!(crate::quality::board_limit_lifted(&app.db));
    assert_eq!(restarts(), 1, "lifted now");
    let g = a.get("/api/settings").await.json;
    assert_eq!((g["board_limit"]["max_bitrate_kbps"].as_u64(), g["board_limit"]["lifted"].as_bool()), (Some(2500), Some(true)));
    // Kept: asked once.
    assert_eq!(a.post("/api/settings", json!({ "beyond_board_limit": true })).await.status, S::OK);
    assert_eq!(restarts(), 0, "nothing changed");
    // Turned off: the record goes, audited; the next time asks again.
    assert_eq!(a.post("/api/settings", json!({ "beyond_board_limit": false })).await.status, S::OK);
    assert_eq!(restarts(), 1, "back within the limit now");
    assert!(!crate::quality::board_limit_lifted(&app.db));
    assert_eq!(audit_of(&app, "risk.reset").len(), 1);
    assert_eq!(a.post("/api/settings", json!({ "beyond_board_limit": true })).await.status, S::CONFLICT);
    // The accepted risk reset on its own page does the same, once.
    a.post("/api/settings", json!({ "beyond_board_limit": true, "risk_ack": "video.board_limit" })).await;
    restarts();
    for n in [1, 0] {
        assert_eq!(a.post("/api/risk/reset", json!({ "code": "video.board_limit" })).await.status, S::OK);
        assert_eq!(restarts(), n);
    }
    // A board without limits has nothing to ask.
    crate::api::settings::TEST_BOARD_VIDEO.with(|t| *t.borrow_mut() = Some(crate::board::Video::default()));
    assert_eq!(a.post("/api/settings", json!({ "beyond_board_limit": true })).await.status, S::OK);
    crate::api::settings::TEST_BOARD_VIDEO.with(|t| *t.borrow_mut() = None);
}

/// D89: an uploaded package and going back, elevated and audited.
#[tokio::test]
async fn update_upload_and_rollback() {
    let n = update_helper("upd-up");
    let (app, _rx, dir) = test_app_netd("upd-up", &n);
    let a = elevated_admin(&app).await;
    let r = a.post_raw("/api/update", b"TKVPKG01 signed bytes").await;
    assert_eq!((r.status, r.json["release"].as_str()), (S::OK, Some("1.0.15-1800000000-2")), "{}", r.json);
    let sent = &n.sent("update_apply")[0];
    assert_eq!(sent["size"], 21);
    assert!(!std::path::Path::new(sent["db_snapshot"].as_str().unwrap()).exists(), "the copy is handed over, then removed here");
    let rows = audit_of(&app, "update.apply");
    assert_eq!(rows[0].1, "started");
    assert!(rows[0].0.ends_with("to 1.0.15-1800000000-2"));
    let r = a.post("/api/update/rollback", json!({})).await;
    assert_eq!(r.status, S::OK);
    assert_eq!(audit_of(&app, "update.rollback"), [("1.0.13-1700000000-1".to_string(), "started".to_string())]);
    // A version installed by an update package is recorded as such (D133).
    let job = crate::update::State {
        status: "applying".into(),
        to: "9.9.9-1800000000-1".into(),
        started: crate::db::unix_now() as u64,
        ..Default::default()
    };
    crate::api::note_version_as(&app, "9.9.9", Some(&job));
    assert!(audit_of(&app, "version.installed")[0].0.ends_with("-> 9.9.9 (update package)"));
    crate::api::note_version_as(&app, "9.9.9", Some(&job));
    assert_eq!(audit_of(&app, "version.installed").len(), 1, "the same version again: nothing new");
    crate::api::note_version_as(&app, "9.9.10", None);
    assert_eq!(audit_of(&app, "version.installed")[0].0, "9.9.9 -> 9.9.10 (installer (SSH, .deb or .rpm))");
    let _ = std::fs::remove_dir_all(dir);
}

// ------------------------------------------------------ integrations (item 13)

/// A saved SMTP or MQTT password can be removed with the explicit clear; an
/// empty field still keeps it; both are audited without the secret.
#[tokio::test]
async fn saved_integration_passwords_can_be_cleared() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let ok = |r: Resp| assert_eq!(r.status, S::OK, "{}", r.json);
    ok(a.post("/api/alerts", json!({ "smtp_url": "smtps://mail.example:465", "smtp_password": "smtp-s3cret" })).await);
    ok(a.post("/api/ha", json!({ "mqtt_host": "ha.lan", "mqtt_password": "mqtt-s3cret" })).await);
    assert_eq!(a.get("/api/alerts").await.json["smtp_password_set"], true);
    assert_eq!(a.get("/api/ha").await.json["mqtt_password_set"], true);
    // Empty = unchanged, on both.
    ok(a.post("/api/alerts", json!({ "smtp_password": "" })).await);
    ok(a.post("/api/ha", json!({ "mqtt_password": "" })).await);
    assert_eq!(a.get("/api/alerts").await.json["smtp_password_set"], true, "empty keeps the SMTP password");
    assert_eq!(a.get("/api/ha").await.json["mqtt_password_set"], true, "empty keeps the MQTT password");
    // The explicit clear.
    ok(a.post("/api/alerts", json!({ "clear_smtp_password": true })).await);
    ok(a.post("/api/ha", json!({ "clear_mqtt_password": true })).await);
    assert_eq!(a.get("/api/alerts").await.json["smtp_password_set"], false);
    assert_eq!(a.get("/api/ha").await.json["mqtt_password_set"], false);
    let rows = app.db.audit_list(0, None, "").unwrap();
    assert!(rows.iter().any(|r| r.action == "alerts.change" && r.target.contains("smtp_password cleared")), "SMTP clear audited");
    assert!(rows.iter().any(|r| r.action == "ha.change" && r.target.contains("mqtt_password cleared")), "MQTT clear audited");
    assert!(!rows.iter().any(|r| r.target.contains("s3cret")));
    // A clear and a new password at once is a contradiction.
    assert_eq!(a.post("/api/alerts", json!({ "clear_smtp_password": true, "smtp_password": "x" })).await.status, S::BAD_REQUEST);
}

/// The same recipient twice is stored once, however often the form is saved.
#[tokio::test]
async fn alert_recipients_are_stored_once() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    for _ in 0..2 {
        let r = a.post("/api/alerts", json!({ "email_to": "a@x.org, A@x.org, b@x.org,a@x.org" })).await;
        assert_eq!(r.status, S::OK, "{}", r.json);
        assert_eq!(a.get("/api/alerts").await.json["email_to"], "a@x.org, b@x.org");
    }
    // The same rule for `tapkvm-server config set`.
    assert_eq!(crate::config_schema::validate("alerts.email_to", "c@y.org, C@y.org").unwrap(), "c@y.org");
}

/// Alert messages and audit entries name users and addresses: sending them
/// without encryption is a risk the admin accepts first (D142), asked when the
/// destination changes to a clear-text one.
#[tokio::test]
async fn clear_text_delivery_is_a_risk_to_accept() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let code = crate::risk::FORWARD_CLEARTEXT;
    for (path, body) in [
        ("/api/alerts", json!({ "webhook_url": "http://hooks.lan/x" })),
        ("/api/alerts", json!({ "ntfy_url": "http://ntfy.lan/t" })),
        ("/api/alerts", json!({ "syslog_target": "logs.lan" })),
        ("/api/audit/forward", json!({ "target": "tcp://logs.lan:601" })),
        ("/api/audit/forward", json!({ "target": "udp://logs.lan:514" })),
    ] {
        let r = a.post(path, body.clone()).await;
        assert_eq!(
            (r.status, r.json["code"].as_str(), r.json["risk"].as_str()),
            (S::CONFLICT, Some("risk_required"), Some(code)),
            "{path} {body}"
        );
        let mut acked = body.clone();
        acked["risk_ack"] = json!(code);
        let r = a.post(path, acked).await;
        assert_eq!(r.status, S::OK, "{path} {body}: {}", r.json);
        // Saving the form again with the same destination doesn't ask again.
        assert_eq!(a.post(path, body.clone()).await.status, S::OK, "{path} {body} unchanged");
    }
    assert_eq!(audit_of(&app, "risk.accepted").len(), 5);
    // Encrypted destinations never ask.
    assert_eq!(a.post("/api/alerts", json!({ "webhook_url": "https://hooks.example/x" })).await.status, S::OK);
    assert_eq!(a.post("/api/audit/forward", json!({ "target": "tls://logs.example:6514" })).await.status, S::OK);
    assert_eq!(audit_of(&app, "risk.accepted").len(), 5);
}

/// Class-wide: no value of a setting marked `secret` in the schema comes back
/// from any GET route, to an admin or an auditor, nor lands in the audit
/// trail or the event log. Secret keys are read from the schema, so a new one
/// is covered without touching this test.
#[tokio::test]
async fn no_secret_setting_leaves_through_a_get_route() {
    let (app, _rx) = test_app();
    let secrets: Vec<&str> = crate::config_schema::SCHEMA.iter().filter(|k| k.secret).map(|k| k.key).collect();
    assert!(secrets.contains(&"alerts.smtp_password") && secrets.contains(&"ha.mqtt_password"));
    let marker = |k: &str| format!("SECRETMARK{}", k.replace('.', "x"));
    let a = elevated_admin(&app).await;
    // Through the pages that set them, so their audit rows are written too.
    assert_eq!(a.post("/api/alerts", json!({ "smtp_password": marker("alerts.smtp_password") })).await.status, S::OK);
    assert_eq!(a.post("/api/ha", json!({ "mqtt_password": marker("ha.mqtt_password") })).await.status, S::OK);
    for k in &secrets {
        app.db.set_setting(k, &marker(k)).unwrap();
    }
    let aud = auditor(&app).await;
    let routes = super::access::get_routes();
    assert!(routes.iter().any(|p| p == "/api/alerts") && routes.iter().any(|p| p == "/api/ha"));
    let mut checked = 0;
    for path in &routes {
        if super::access::NOT_JSON_GETS.iter().any(|(p, _)| p == path) {
            continue;
        }
        for (who, h) in [("admin", &a), ("auditor", &aud)] {
            let r = h.get(path).await;
            let body = String::from_utf8_lossy(&r.body);
            for (i, k) in secrets.iter().enumerate() {
                assert!(!body.contains(&marker(k)), "GET {path} as {who} returns the secret setting number {i} of the list above");
            }
            checked += 1;
        }
    }
    assert!(checked > 40, "only {checked} GETs checked");
    let audit = app.db.audit_list(0, None, "").unwrap();
    let mut events: Vec<String> = app.events.take_pending().into_iter().map(|e| e.message).collect();
    events.extend(app.db.query_events("info", "", 10_000, None).unwrap().into_iter().map(|e| e.message));
    for (i, k) in secrets.iter().enumerate() {
        assert!(!audit.iter().any(|r| r.target.contains(&marker(k))), "secret setting number {i} of the list above is in the audit trail");
        assert!(!events.iter().any(|m| m.contains(&marker(k))), "secret setting number {i} of the list above is in the event log");
    }
}

/// Item 16 F6: a secret is stored byte for byte (spaces at the edges are part
/// of a password); only line breaks and NUL are refused, since the alert
/// mailer's configuration is line based. Other text is still trimmed. Every
/// key marked `secret` in the schema is covered.
#[tokio::test]
async fn secrets_are_kept_byte_for_byte() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let r = a.post("/api/alerts", json!({ "smtp_password": " p w ", "webhook_url": " https://hooks.example/x " })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let c = crate::alerts::AlertCfg::load(&app);
    assert_eq!((c.smtp_password.as_str(), c.webhook_url.as_str()), (" p w ", "https://hooks.example/x"));
    for bad in ["a\nb", "a\rb", "a\0b"] {
        assert_eq!(a.post("/api/alerts", json!({ "smtp_password": bad })).await.status, S::BAD_REQUEST, "{bad:?}");
    }
    assert_eq!(crate::alerts::AlertCfg::load(&app).smtp_password, " p w ", "nothing written on a refusal");
    for k in crate::config_schema::SCHEMA.iter().filter(|k| k.secret) {
        assert_eq!(crate::config_schema::validate(k.key, " a b\tc ").as_deref(), Ok(" a b\tc "), "{}", k.key);
        assert!(crate::config_schema::validate(k.key, "a\nb").is_err(), "{}", k.key);
    }
}

/// Item 16 F9: the API refuses a firewall note it would have to change, and
/// says which field and which characters.
#[tokio::test]
async fn firewall_note_refused_with_the_reason() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let r = a
        .post("/api/firewall", json!({ "enabled": false, "rules": [{ "port": 8080, "proto": "tcp", "from": "", "note": "Plex (media)" }] }))
        .await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert!(r.json["error"].as_str().unwrap_or("").contains("note:"), "{}", r.json);
}

/// Item 16 F10: the keyboard/mouse numbers take any whole number in range
/// (45 s is fine for the keep-awake), and an empty field (null) means the
/// default, not 0 or 1.
#[tokio::test]
async fn kvm_numbers_take_any_value_in_range_and_null_is_the_default() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let r = a.post("/api/kvm", json!({ "jiggle_secs": 45, "type_delay_ms": 25, "rel_scale": 0.15, "usb_ma": 333 })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let n = |k: &str, d: u32| app.setting_u32(k, d);
    assert_eq!((n("kvm.jiggle_secs", 0), n("kvm.type_delay_ms", 10), crate::kvm::KvmSettings::load(&app).usb_ma), (45, 25, 333));
    let r = a
        .post("/api/kvm", json!({ "jiggle_secs": null, "type_delay_ms": null, "rel_scale": null, "usb_ma": null, "rel_step": null }))
        .await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let s = crate::kvm::KvmSettings::load(&app);
    assert_eq!((n("kvm.jiggle_secs", 0), n("kvm.type_delay_ms", 10), s.rel_step), (0, 10, 8), "the defaults");
    assert!((s.rel_scale - 1.0).abs() < 1e-9 && s.usb_ma == 100, "speed 1.0, current by power (own supply: 100 mA)");
    let audit = app.db.audit_list(5, None, "kvm.change").unwrap();
    assert!(audit.iter().any(|r| r.target.contains("type_delay_ms=default")), "the reset is audited");
}

/// P-C4: the values set by hand survive a spell of Automatic: the page gets
/// them back (`manual`) when Automatic is turned off again.
#[tokio::test]
async fn storage_keeps_the_manual_values_while_automatic() {
    let n = FakeNetd::start("set-storage", |_| NetdResponse::ok(json!({})));
    let (app, _rx, dir) = test_app_netd("set-storage", &n);
    let a = elevated_admin(&app).await;
    let manual = json!({ "flush_minutes": 47, "security_flush_seconds": 33, "journal_on_sd": false, "journal_sync_minutes": 15, "journal_max_mb": 64 });
    let mut body = manual.clone();
    body["auto"] = json!(false);
    let r = a.post("/api/storage", body.clone()).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    let mut auto = body.clone();
    auto["auto"] = json!(true);
    assert_eq!(a.post("/api/storage", auto).await.status, S::OK);
    let g = a.get("/api/storage").await;
    assert_eq!(g.json["auto"], true);
    assert_eq!(g.json["settings"], g.json["recommended"], "automatic: the recommendation is in force");
    assert_eq!(g.json["manual"], manual, "the hand-set values are kept for later: {}", g.json);
    // Turning Automatic off with the kept values changes nothing of them.
    assert_eq!(a.post("/api/storage", body).await.status, S::OK);
    assert_eq!(crate::storage::StorageSettings::load_manual(&app), serde_json::from_value(manual.clone()).unwrap());
    let g = a.get("/api/storage").await;
    assert_eq!((g.json["auto"].as_bool(), &g.json["settings"]), (Some(false), &manual));
    let _ = std::fs::remove_dir_all(dir);
}

/// P-C16: /api/settings checks every field before it writes any: one bad
/// value changes nothing, sends nothing to the video pipeline and audits
/// nothing.
#[tokio::test]
async fn video_settings_are_checked_before_anything_is_written() {
    let (app, mut rx) = test_app();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    app.db.set_setting("quality.auto", "1").unwrap();
    for bad in [
        json!({ "quality_auto": false, "budget_kbps": 10 }),
        json!({ "quality_auto": false, "pinned_level": 9 }),
        json!({ "audio_enabled": false, "edid_profile": "4k" }),
        json!({ "edid_force": true, "edid_color": "cmyk" }),
    ] {
        let r = a.post("/api/settings", bad.clone()).await;
        assert_eq!(r.status, S::BAD_REQUEST, "{bad}: {}", r.json);
    }
    assert_eq!(app.db.setting("quality.auto").unwrap().as_deref(), Some("1"), "nothing written");
    assert_eq!(app.db.setting("audio.enabled").unwrap(), None);
    assert_eq!(app.db.setting("video.edid_force").unwrap(), None);
    assert!(rx.try_recv().is_err(), "nothing sent to the pipeline");
    assert!(audit_of(&app, "settings.change").is_empty(), "nothing audited");
    // A good one still goes through.
    assert_eq!(a.post("/api/settings", json!({ "quality_auto": false, "budget_kbps": 8000 })).await.status, S::OK);
    assert_eq!(app.db.setting("quality.auto").unwrap().as_deref(), Some("0"));
}

/// GC5, root-helper half: the hotspot password and a Wi-Fi password go to
/// the helper and nowhere else: not in the answer, a GET route, the audit
/// trail or the event log.
#[tokio::test]
async fn wifi_and_hotspot_passwords_never_come_back() {
    let n = FakeNetd::start("set-gc5", |r| match r["cmd"].as_str() {
        Some("status") => {
            NetdResponse::ok(json!({ "mode": "client", "ssid": "Home", "hotspot_ssid": "TapKVM-Setup-AB12", "saved": ["Home"] }))
        }
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("set-gc5", &n);
    let a = elevated_admin(&app).await;
    let (hs, wifi) = ("SECRETMARKhotspotpw", "SECRETMARKwifipw");
    for (path, body) in [
        ("/api/hotspot", json!({ "password": hs, "ssid": "Spot" })),
        ("/api/wifi/connect", json!({ "ssid": "Attic", "password": wifi, "hidden": true })),
    ] {
        let r = a.post(path, body).await;
        assert_eq!(r.status, S::OK, "{path}: {}", r.json);
        let text = String::from_utf8_lossy(&r.body);
        assert!(!text.contains(hs) && !text.contains(wifi), "{path} answers with the password");
    }
    assert_eq!(n.sent("set_hotspot")[0]["password"], hs, "the helper gets it");
    assert_eq!(n.sent("connect")[0]["password"], wifi);
    let aud = auditor(&app).await;
    for path in super::access::get_routes() {
        if super::access::NOT_JSON_GETS.iter().any(|(p, _)| *p == path) {
            continue;
        }
        for h in [&a, &aud] {
            let body = String::from_utf8_lossy(&h.get(&path).await.body).into_owned();
            assert!(!body.contains(hs) && !body.contains(wifi), "GET {path} returns a Wi-Fi password");
        }
    }
    assert!(app.db.audit_list(0, None, "").unwrap().iter().all(|r| !r.target.contains("SECRETMARK")), "audit trail");
    let mut events: Vec<String> = app.events.take_pending().into_iter().map(|e| e.message).collect();
    events.extend(app.db.query_events("info", "", 10_000, None).unwrap().into_iter().map(|e| e.message));
    assert!(events.iter().all(|m| !m.contains("SECRETMARK")), "event log");
    let _ = std::fs::remove_dir_all(dir);
}

/// GC8, in-process half: settings changed through the pages are read back
/// the same after the server starts again on the saved database. (The
/// firewall and fail2ban limits live with the root helper: tests/e2e/e2e.sh
/// checks those across a real restart.)
#[tokio::test]
async fn settings_survive_a_restart() {
    let n = FakeNetd::start("set-persist", |_| NetdResponse::ok(json!({})));
    let dir = crate::testtmp::dir("appn-set-persist");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket = n.path.to_string_lossy().into_owned();
    cfg.server.data_dir = dir.clone();
    let file = dir.join("tapkvm.db");
    let storage = json!({ "flush_minutes": 41, "security_flush_seconds": 37, "journal_on_sd": true, "journal_sync_minutes": 25, "journal_max_mb": 96 });
    // (route, body, [(pointer in the GET answer, value)])
    type Case<'a> = (&'a str, serde_json::Value, Vec<(&'a str, serde_json::Value)>);
    let cases: Vec<Case> = vec![
        (
            "/api/settings",
            json!({ "quality_auto": false, "pinned_level": 2, "budget_kbps": 7000, "audio_enabled": false, "edid_color": "rgb", "edid_force": true }),
            vec![
                ("/quality_auto", json!(false)),
                ("/pinned_level", json!(2)),
                ("/budget_kbps", json!(7000)),
                ("/audio_enabled", json!(false)),
                ("/edid_color", json!("rgb")),
                ("/edid_force", json!(true)),
            ],
        ),
        (
            "/api/storage",
            {
                let mut b = storage.clone();
                b["auto"] = json!(false);
                b
            },
            vec![("/settings", storage.clone()), ("/auto", json!(false)), ("/manual", storage.clone())],
        ),
        (
            "/api/session-times",
            json!({ "max_hours": 6, "idle_minutes": 20, "elevated_minutes": 10, "app_token_days": 30 }),
            vec![
                ("/settings/max_hours", json!(6)),
                ("/settings/idle_minutes", json!(20)),
                ("/settings/elevated_minutes", json!(10)),
                ("/settings/app_token_days", json!(30)),
            ],
        ),
        ("/api/sign-in-rules", json!({ "password_min_length": 12 }), vec![("/password_min_length", json!(12))]),
        ("/api/stream/plain", json!({ "enabled": false, "port": 8555 }), vec![("/port", json!(8555))]),
        (
            "/api/console",
            json!({ "enabled": false, "port": "/dev/ttyUSB1", "baud": 9600 }),
            vec![("/port", json!("/dev/ttyUSB1")), ("/baud", json!(9600))],
        ),
        (
            "/api/kvm",
            json!({ "jiggle_secs": 120, "type_delay_ms": 20, "layout": "de", "rel_scale": 2.5 }),
            vec![("/jiggle_secs", json!(120)), ("/type_delay_ms", json!(20)), ("/layout", json!("de")), ("/rel_scale", json!(2.5))],
        ),
    ];
    let read = |j: &serde_json::Value, p: &str| -> serde_json::Value {
        let v = j.pointer(p).cloned().unwrap_or_default();
        // Numbers stored as text come back as numbers; 2.5 may be "2.5".
        match v.as_str().and_then(|s| s.parse::<f64>().ok()) {
            Some(x) if p == "/rel_scale" => json!(x),
            _ => v,
        }
    };
    {
        let (app, _rx) = test_app_with_db(cfg.clone(), crate::db::Db::open(&file).unwrap());
        let a = elevated_admin(&app).await;
        for (path, body, want) in &cases {
            let r = a.post(path, body.clone()).await;
            assert_eq!(r.status, S::OK, "POST {path}: {}", r.json);
            let g = a.get(path).await;
            for (p, v) in want {
                assert_eq!(&read(&g.json, p), v, "GET {path} {p} right after saving: {}", g.json);
            }
        }
        app.db.flush().unwrap();
    }
    // The next start, on what was saved.
    let (app, _rx) = test_app_with_db(cfg, crate::db::Db::open(&file).unwrap());
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    for (path, _, want) in &cases {
        let g = a.get(path).await;
        assert_eq!(g.status, S::OK, "GET {path}");
        for (p, v) in want {
            assert_eq!(&read(&g.json, p), v, "GET {path} {p} after the restart: {}", g.json);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The server's own limits for each key of pure.js FORM_LIMITS.schema (item
/// 16 GF3): the settings schema, or the constant of the route that checks it.
fn schema_limits(page: &serde_json::Value) -> serde_json::Value {
    let f2b = crate::netd_tools::F2B_LIMITS;
    let mut out = serde_json::Map::new();
    for key in page.as_object().expect("FORM_LIMITS.schema").keys() {
        let v = match key.as_str() {
            "fail2ban.maxretry" => json!([f2b.maxretry.0, f2b.maxretry.1]),
            "fail2ban.findtime_min" => json!([f2b.findtime_min.0, f2b.findtime_min.1]),
            "fail2ban.bantime_min" => json!([f2b.bantime_min.0, f2b.bantime_min.1]),
            "firewall.port" => json!([1, u16::MAX]),
            "recording.max_minutes" => json!([0, crate::api::ops::REC_MAX_MINUTES]),
            // A weekday name or a date: the dates that the server takes.
            "sysupdates.day" => {
                let ok: Vec<u32> = (0..=99).filter(|d| crate::config_schema::validate("sysupdates.day", &d.to_string()).is_ok()).collect();
                json!([ok[0], ok[ok.len() - 1]])
            }
            k => match crate::config_schema::find(k).map(|x| x.kind) {
                Some(crate::config_schema::Kind::Int { min, max }) => json!([min, max]),
                // As JSON.stringify writes them: 10.0 is 10.
                Some(crate::config_schema::Kind::Float { min, max }) => {
                    let n = |x: f64| if x.fract() == 0.0 { json!(x as i64) } else { json!(x) };
                    json!([n(min), n(max)])
                }
                _ => panic!("FORM_LIMITS.schema {k}: no server limit to compare with"),
            },
        };
        out.insert(key.clone(), v);
    }
    serde_json::Value::Object(out)
}

/// GC9: the limits the page checks (pure.js `FORM_LIMITS`, and the fields'
/// min/max in index.html) are the server's: fail2ban, the shortest
/// password, the hotspot password, the accept-risk reason, the uplink budget.
#[tokio::test]
async fn the_page_and_the_server_check_the_same_limits() {
    let mut c = super::js::page();
    let page: serde_json::Value = serde_json::from_str(&super::js::js(&mut c, "FORM_LIMITS")).unwrap();
    let pair = |a: i64, b: i64| json!([a, b]);
    let Some(crate::config_schema::Kind::Int { min, max }) = crate::config_schema::find("auth.password_min_length").map(|k| k.kind) else {
        panic!("auth.password_min_length is a number")
    };
    let f2b = crate::netd_tools::F2B_LIMITS;
    let want = json!({
        "fail2ban": {
            "maxretry": pair(f2b.maxretry.0.into(), f2b.maxretry.1.into()),
            "findtime_min": pair(f2b.findtime_min.0.into(), f2b.findtime_min.1.into()),
            "bantime_min": pair(f2b.bantime_min.0.into(), f2b.bantime_min.1.into()),
            "ignoreip": f2b.ignoreip_max,
        },
        "password_min_length": pair(min, max),
        "hotspot_pass": pair(crate::netd::HOTSPOT_PASS_LEN.0 as i64, crate::netd::HOTSPOT_PASS_LEN.1 as i64),
        "lynis_note": pair(crate::api::LYNIS_NOTE_LEN.0 as i64, crate::api::LYNIS_NOTE_LEN.1 as i64),
        "budget_kbps": pair(crate::api::BUDGET_KBPS.0.into(), crate::api::BUDGET_KBPS.1.into()),
        "schema": schema_limits(&page["schema"]),
    });
    assert_eq!(page, want, "pure.js FORM_LIMITS");
    // The fields say the same (the browser's own limits on typing).
    let html = include_str!("../../web/index.html");
    let field = |sel: &str| -> (i64, i64) {
        let at = html.find(sel).unwrap_or_else(|| panic!("{sel}"));
        let tag = &html[html[..at].rfind('<').unwrap()..at + html[at..].find('>').unwrap()];
        let attr =
            |n: &str| tag.split(&format!(" {n}=\"")).nth(1).and_then(|x| x.split('"').next()).and_then(|x| x.parse().ok()).unwrap_or(-1);
        (attr("min"), attr("max"))
    };
    for (sel, (lo, hi)) in [
        ("name=\"maxretry\"", f2b.maxretry),
        ("name=\"findtime_min\"", f2b.findtime_min),
        ("name=\"bantime_min\"", f2b.bantime_min),
        ("id=\"q-budget\"", crate::api::BUDGET_KBPS),
    ] {
        assert_eq!(field(sel), (i64::from(lo), i64::from(hi)), "{sel}");
    }
    assert_eq!(field("id=\"sr-min\""), (min, max));
}

/// Item 16 GF3 (3): every number limit of pure.js FORM_LIMITS.schema at its
/// edges through the route the page posts to: one below is refused, the
/// lowest and the highest are taken, one above is refused. Keys checked
/// elsewhere are listed with the reason.
#[tokio::test]
async fn form_limits_hold_at_the_edges_of_each_route() {
    let mut c = super::js::page();
    let table: serde_json::Value = serde_json::from_str(&super::js::js(&mut c, "FORM_LIMITS.schema")).unwrap();
    // key -> (route, body field)
    let routes: &[(&str, &str, &str)] = &[
        ("auth.password_min_length", "/api/sign-in-rules", "password_min_length"),
        ("quality.budget_kbps", "/api/settings", "budget_kbps"),
        ("kvm.jiggle_secs", "/api/kvm", "jiggle_secs"),
        ("kvm.type_delay_ms", "/api/kvm", "type_delay_ms"),
        ("kvm.usb_ma", "/api/kvm", "usb_ma"),
        ("kvm.rel_scale", "/api/kvm", "rel_scale"),
        ("power.press_ms", "/api/power", "press_ms"),
        ("power.long_ms", "/api/power", "long_ms"),
        ("ha.rtsp_port", "/api/ha", "rtsp_port"),
        ("ha.mqtt_port", "/api/ha", "mqtt_port"),
    ];
    let elsewhere: &[(&str, &str)] = &[
        ("backup.keep", "the backup schedule needs a real folder: api_more.rs and e2e"),
        ("fail2ban.maxretry", "the root helper checks it: netd_tools.rs F2B_LIMITS tests, e2e"),
        ("fail2ban.findtime_min", "the root helper checks it: netd_tools.rs F2B_LIMITS tests, e2e"),
        ("fail2ban.bantime_min", "the root helper checks it: netd_tools.rs F2B_LIMITS tests, e2e"),
        ("firewall.port", "a u16 in the request (0 refused by firewall::validate_rule, 65536 by the JSON type)"),
        ("power.button_line", "needs a GPIO chip from the root helper: kvm.rs power tests"),
        ("power.reset_line", "needs a GPIO chip from the root helper: kvm.rs power tests"),
        ("power.led_line", "needs a GPIO chip from the root helper: kvm.rs power tests"),
        ("stream.plain_port", "starts a listener: interactions.rs port tests"),
        ("sysupdates.day", "text in the request (a weekday name or a date): os_updates/window.rs tests"),
        ("recording.max_minutes", "longer is cut to REC_MAX_MINUTES, not refused (0 = no limit)"),
    ];
    for key in table.as_object().unwrap().keys() {
        assert!(
            routes.iter().any(|r| r.0 == key) || elsewhere.iter().any(|e| e.0 == key),
            "FORM_LIMITS.schema {key}: no edge test and no reason"
        );
    }
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    for (key, route, field) in routes {
        let (lo, hi) = (table[key][0].as_f64().unwrap(), table[key][1].as_f64().unwrap());
        let step = if lo.fract() != 0.0 || hi.fract() != 0.0 || *key == "kvm.rel_scale" { 0.05 } else { 1.0 };
        let num = |x: f64| if step == 1.0 { json!(x as i64) } else { json!(x) };
        for (v, ok) in [(lo - step, false), (lo, true), (hi, true), (hi + step, false)] {
            let r = a.post(route, json!({ *field: num(v) })).await;
            assert_eq!(r.status.is_success(), ok, "{route} {field}={v}: {} {}", r.status, r.json);
        }
    }
}

/// Reinstalling the release that runs (D163): a body with `reinstall` reaches the
/// root helper as a flag, the trail names it a reinstall, and the permission and
/// fresh password are the update's own.
#[tokio::test]
async fn reinstall_the_running_release_from_github() {
    let n = update_helper("upd-re");
    let (app, _rx, dir) = test_app_netd("upd-re", &n);
    app.db.set_setting("update.github_repo", "acme/kvm").unwrap();
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(a.post("/api/update/github", json!({ "reinstall": true })).await.json["code"], "elevation_required");
    let aud = auditor(&app).await;
    assert_eq!(aud.post("/api/update/github", json!({ "reinstall": true })).await.status, S::FORBIDDEN);
    assert_eq!(a.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let i = a.post("/api/update/github", json!({ "reinstall": true })).await;
    assert_eq!(i.status, S::OK, "{}", i.json);
    let sent = n.sent("update_github_install");
    assert_eq!(sent.last().unwrap()["reinstall"], true, "{sent:?}");
    let rows = audit_of(&app, "update.github.reinstall");
    assert_eq!(rows.len(), 1, "a reinstall is its own entry: {rows:?}");
    assert_eq!(rows[0].1, "started");
    assert!(audit_of(&app, "update.github").is_empty(), "not recorded as an update");
    // An ordinary install says reinstall false.
    a.post("/api/update/github", json!({})).await;
    assert_eq!(n.sent("update_github_install").last().unwrap()["reinstall"], false);
    let _ = std::fs::remove_dir_all(dir);
}

/// D192: the alert at an address change is a choice of its own, off by default. The
/// general level does not turn it on.
#[tokio::test]
async fn the_address_alert_is_off_until_an_admin_turns_it_on() {
    use crate::alerts::AlertCfg;
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let e = crate::events::Event {
        ts: crate::events::now_ms(),
        level: "info".into(),
        source: crate::addrwatch::SOURCE.into(),
        message: "the network address changed from 192.168.1.20 to 192.168.1.35".into(),
    };
    assert_eq!(a.get("/api/alerts").await.json["address_change"], "0");
    assert_eq!(a.post("/api/alerts", json!({ "min_level": "warn" })).await.status, S::OK);
    assert!(!AlertCfg::load(&app).wants(&e), "off by default");
    assert_eq!(a.post("/api/alerts", json!({ "address_change": "maybe" })).await.status, S::BAD_REQUEST);
    let r = a.post("/api/alerts", json!({ "address_change": "1" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(a.get("/api/alerts").await.json["address_change"], "1");
    assert!(AlertCfg::load(&app).wants(&e));
    assert!(!AlertCfg::load(&app).wants(&crate::events::Event { source: "input".into(), ..e }), "only this event");
    assert!(crate::config_schema::validate("alerts.address_change", "on").is_ok(), "the command line has it too");
}

/// A scheduled backup deletes old ones, so starting one needs the right and
/// the elevation of a backup made by hand.
#[tokio::test]
async fn starting_the_scheduled_backup_needs_elevation() {
    let n = FakeNetd::start("set-backup-elev", |_| NetdResponse::ok(json!({ "name": "b.tapkvmbak", "size": 1, "removed": [] })));
    let (app, _rx, dir) = test_app_netd("set-backup-elev", &n);
    let a = web(&app, "admin", ADMIN_PW.as_str()).await;
    let r = a.post("/api/backup/run", json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (S::FORBIDDEN, Some("elevation_required")), "{}", r.json);
    assert!(n.sent("backup_to_dir").is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// The addresses of alerts, time sources and collectors can hold a key: in the
/// path, the query or the sign-in part. Only the host is written down, at each
/// place that changes one: the pages, the command line and the start.
#[tokio::test]
async fn keys_in_addresses_never_reach_the_audit_trail_the_log_or_the_forwarded_copy() {
    use tracing_subscriber::prelude::*;
    const KEY: &str = "zq7k3y";
    let log = crate::events::EventLog::new();
    let _sub = tracing::subscriber::set_default(tracing_subscriber::registry().with(crate::events::EventLayer { log: log.clone() }));
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let bad = format!("https://u:{KEY}@hooks.example:8443/{KEY}/x?t={KEY}");
    let next = format!("https://next.example/{KEY}");
    let commit = |k: &str, v: Option<&str>| crate::control::Ctl::ConfigCommit { changes: vec![(k.into(), v.map(String::from))] };
    for (field, first, second) in [
        ("webhook_url", bad.clone(), next.clone()),
        ("ntfy_url", format!("https://ntfy.example/{KEY}"), format!("https://ntfy.example?auth={KEY}")),
        ("smtp_url", format!("smtps://u:{KEY}@mail.example:465"), format!("smtps://mail.example/{KEY}")),
    ] {
        let key = format!("alerts.{field}");
        for v in [first.as_str(), second.as_str(), ""] {
            let r = a.post("/api/alerts", json!({ field: v })).await;
            assert_eq!(r.status, S::OK, "{field}: {}", r.json);
        }
        for v in [Some(first.as_str()), Some(second.as_str()), None] {
            crate::control::execute(&app.db, Some(&app), commit(&key, v)).await.unwrap();
        }
    }
    for v in [bad.as_str(), next.as_str(), ""] {
        assert_eq!(a.post("/api/audit/forward", json!({ "target": v })).await.status, S::OK);
    }
    for v in [Some(bad.as_str()), Some(next.as_str()), None] {
        crate::control::execute(&app.db, Some(&app), commit("audit.forward.target", v)).await.unwrap();
    }
    let time = format!("https://time.example/{KEY}?k={KEY}");
    let both = format!("{next},{time}");
    assert_eq!(a.post("/api/clock/settings", json!({ "https_sources": [next, time] })).await.status, S::OK);
    for v in [Some(both.as_str()), None] {
        crate::control::execute(&app.db, Some(&app), commit("clock.https_sources", v)).await.unwrap();
    }
    app.db.set_setting("clock.https_sources", &format!("{both},{time}")).unwrap();
    crate::timefix::clean_saved_lists(&app);
    // A collector address with a sign-in part never worked: it is refused.
    let r = a.post("/api/audit/forward", json!({ "target": format!("tls://u:{KEY}@log.example:6514") })).await;
    assert_eq!(r.status, S::BAD_REQUEST);

    let rows = app.db.audit_list(0, None, "").unwrap();
    for r in &rows {
        assert!(!r.target.contains(KEY) && !r.result.contains(KEY), "{}: {} {}", r.action, r.target, r.result);
    }
    let events = log.take_pending();
    assert!(events.iter().any(|e| e.message.contains("clock.https_sources")), "the log was read");
    for e in &events {
        assert!(!e.message.contains(KEY), "{}", e.message);
    }
    // The host stays readable, for the old and the new value.
    let has = |s: &str| rows.iter().any(|r| r.target.contains(s));
    assert!(has("alerts.webhook_url: https://hooks.example:8443/… → https://next.example/…"));
    assert!(has("alerts.webhook_url=https://hooks.example:8443/…"));
    assert!(has("alerts.smtp_url=smtps://mail.example:465") && has("alerts.webhook_url: https://next.example/… → (default)"));
    // The copy that leaves the device is made from the same entries.
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    app.db.set_setting("audit.forward.target", &format!("udp://127.0.0.1:{}", sock.local_addr().unwrap().port())).unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(crate::audit_forward::QUEUE);
    let task = tokio::spawn(crate::audit_forward::run(app.clone(), rx));
    let mut buf = [0u8; 4096];
    let mut named = 0;
    for r in rows {
        let (id, ts, actor, ip, action, target, result) = (r.id, r.ts, r.actor, r.ip, r.action, r.target, r.result);
        tx.send(crate::audit_forward::Record { id, ts, actor, ip, action, target, result, hash: r.hash }).await.unwrap();
        let n = tokio::time::timeout(std::time::Duration::from_secs(10), sock.recv(&mut buf)).await.unwrap().unwrap();
        let sent = String::from_utf8_lossy(&buf[..n]).into_owned();
        assert!(!sent.contains(KEY), "{sent}");
        named += usize::from(sent.contains("hooks.example:8443/…"));
    }
    assert!(named >= 4, "the entries went out: {named}");
    task.abort();
}

/// The error of the last message (factory reset) names the collector only.
#[tokio::test]
async fn a_collector_that_does_not_answer_is_named_without_its_key() {
    crate::testtmp::need_tool("curl");
    let (app, _rx) = test_app();
    let mute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = mute.local_addr().unwrap().port();
    app.db.set_setting("audit.forward.target", &format!("https://u:zq7k3y@127.0.0.1:{port}/zq7k3y?k=zq7k3y")).unwrap();
    app.db.audit("system", "", "system.factory_reset", "test", "ok").unwrap();
    let r = app.db.audit_list(1, None, "").unwrap().remove(0);
    let rec = crate::audit_forward::Record {
        id: r.id,
        ts: r.ts,
        actor: r.actor,
        ip: r.ip,
        action: r.action,
        target: r.target,
        result: r.result,
        hash: r.hash,
    };
    let e = crate::audit_forward::send_now(&app.db, &rec, std::time::Duration::from_millis(300)).await.unwrap_err();
    assert!(e.contains("no answer") && e.contains(&format!("127.0.0.1:{port}")) && !e.contains("zq7k3y"), "{e}");
}

/// The page, the schema and what runs agree on the level that alerts.
#[tokio::test]
async fn alert_defaults_are_those_of_the_schema() {
    let (app, _rx) = test_app();
    let c = serde_json::json!({
        "min_level": crate::alerts::AlertCfg::load(&app).min_level,
        "address_change": if crate::alerts::AlertCfg::load(&app).address_change { "1" } else { "0" },
    });
    for (k, v) in c.as_object().unwrap() {
        assert_eq!(crate::config_schema::find(&format!("alerts.{k}")).unwrap().default, v.as_str().unwrap(), "{k}");
    }
}

/// The accepted board limit belongs to one board: the card in another board
/// asks again. An answer from before that is of the board that it ran in.
#[tokio::test]
async fn the_accepted_board_limit_stays_with_its_board() {
    use crate::quality::board_limit_lifted;
    let here = crate::boxid::this_board();
    let old = "risk.video.board_limit";
    let (app, _rx) = test_app();
    app.db.set_setting(&format!("{old}.Another board"), "{}").unwrap();
    assert!(!board_limit_lifted(&app.db), "accepted for another board");
    let a = elevated_admin(&app).await;
    // An old answer, on the board of the last run.
    for (last, lifted) in [(Some("Board A"), false), (Some(here), true), (None, true)] {
        let (app, _rx) = test_app();
        app.db.set_setting(old, "{\"by\":\"x\"}").unwrap();
        if let Some(l) = last {
            app.db.set_setting("hw.last_board", l).unwrap();
        }
        assert_eq!(board_limit_lifted(&app.db), lifted, "{last:?}");
        assert_eq!(app.db.setting(old).unwrap(), None, "moved to its board");
        let k = format!("{old}.{}", last.unwrap_or(here));
        assert_eq!(app.db.setting(&k).unwrap().as_deref(), Some("{\"by\":\"x\"}"), "{last:?}");
    }
    // The page resets the answer for the board that it lists.
    let r = a.post("/api/risk/reset", json!({ "code": "video.board_limit", "target": "Another board" })).await;
    assert_eq!(r.json["was_accepted"], true);
    // After a restore: a backup that does not name its board brings no answer.
    for (last, kept) in [(None, false), (Some(here), true)] {
        let db = crate::db::Db::open_in_memory().unwrap();
        db.set_setting(old, "{}").unwrap();
        if let Some(l) = last {
            db.set_setting("hw.last_board", l).unwrap();
        }
        crate::restore_sync::after_restore(&db, None);
        assert_eq!(board_limit_lifted(&db), kept, "{last:?}");
        assert_eq!(db.audit_list(0, None, "risk.reset").unwrap().len(), usize::from(!kept));
    }
}
