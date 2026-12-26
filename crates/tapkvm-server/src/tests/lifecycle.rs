//! The command line's entry points, signed-package staging, and the update
//! and firewall pages against a fake root helper (D141): paths the unit tests
//! left to the Docker suite or a device.

use super::api::elevate_pw;
use super::*;
use axum::http::StatusCode as S;
use serde_json::json;

/// `TAPKVM_UPDATE_BASE` / `TAPKVM_UPDATE_KEYS` are process-wide: one test at a time.
static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

async fn admin(app: &Arc<App>) -> Http {
    let mut h = Http::new(app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    elevate_pw(&h).await;
    h
}

fn fresh(name: &str) -> std::path::PathBuf {
    let d = crate::testtmp::dir(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A config file for the command line: everything inside `d`.
fn config_in(d: &std::path::Path) -> std::path::PathBuf {
    let p = d.join("config.toml");
    std::fs::write(
        &p,
        format!(
            "[server]\ndata_dir = \"{}\"\n[network]\nhotspot_password_file = \"{}\"\n",
            d.join("data").display(),
            d.join("hotspot.psk").display()
        ),
    )
    .unwrap();
    std::fs::create_dir_all(d.join("data")).unwrap();
    p
}

async fn cli(args: &[&str]) -> anyhow::Result<()> {
    use clap::Parser;
    let mut v = vec!["tapkvm-server"];
    v.extend_from_slice(args);
    crate::async_main(crate::Cli::try_parse_from(v)?).await
}

/// `init` and `factory-reset` as run from the command line: a first init
/// makes the database, the admin credentials (0600) and a random hotspot
/// password of its own (no default, D141); a second keeps that password; a
/// chosen one replaces it; factory-reset refuses without --yes and while the
/// server holds the data lock, then records itself and deletes the database
/// but keeps the exported audit trail.
#[tokio::test]
async fn init_and_factory_reset_from_the_command_line() {
    use std::os::unix::fs::PermissionsExt;
    let d = fresh("cli-entry");
    let cfg = config_in(&d);
    let c = cfg.to_str().unwrap();
    let creds = d.join("creds.txt");
    cli(&["--config", c, "init", "--credentials-file", creds.to_str().unwrap()]).await.unwrap();
    assert!(d.join("data/tapkvm.db").exists());
    assert_eq!(std::fs::metadata(&creds).unwrap().permissions().mode() & 0o777, 0o600);
    let psk = std::fs::read_to_string(d.join("hotspot.psk")).unwrap();
    let psk = psk.trim();
    assert_eq!(psk.len(), 16, "a random 16-character password");
    assert_ne!(psk, crate::auth::OLD_HOTSPOT_DEFAULT);
    assert_eq!(std::fs::metadata(d.join("hotspot.psk")).unwrap().permissions().mode() & 0o777, 0o600);
    // Each device its own.
    assert_ne!(crate::auth::generate_hotspot_password(), crate::auth::generate_hotspot_password());
    // Again: kept.
    cli(&["--config", c, "init", "--credentials-file", creds.to_str().unwrap()]).await.unwrap();
    assert_eq!(std::fs::read_to_string(d.join("hotspot.psk")).unwrap().trim(), psk);
    // Chosen: replaced; too short: refused.
    cli(&["--config", c, "init", "--credentials-file", creds.to_str().unwrap(), "--hotspot-password", "chosen-one-123"]).await.unwrap();
    assert_eq!(std::fs::read_to_string(d.join("hotspot.psk")).unwrap().trim(), "chosen-one-123");
    assert!(cli(&["--config", c, "init", "--credentials-file", creds.to_str().unwrap(), "--hotspot-password", "short"]).await.is_err());

    let e = cli(&["--config", c, "factory-reset"]).await.unwrap_err();
    assert!(e.to_string().contains("--yes"), "{e}");
    {
        let _held = crate::db::DataLock::try_acquire(&d.join("data")).unwrap().unwrap();
        let e = cli(&["--config", c, "factory-reset", "--yes"]).await.unwrap_err();
        assert!(e.to_string().contains("running"), "{e}");
        assert!(d.join("data/tapkvm.db").exists(), "nothing deleted while the server runs");
    }
    // The tunnel of remote access goes too. While it still runs, the reset changes nothing.
    use crate::netd_tools::host::{
        self,
        script::{Script, machine, put},
    };
    let tunnel = |state: &'static str| {
        let s = Script::new().on("systemctl show -p ActiveState", Ok(state)).on("systemctl", Ok(""));
        let (f, _s, root) = machine(&format!("cli-entry-tunnel-{state}"), s);
        put(&root, crate::netd_tunnel::TOKEN, "t");
        put(&root, crate::netd_tunnel::UNIT_FILE, "unit");
        (f, root.join(crate::netd_tunnel::DIR.trim_start_matches('/')), root.join(crate::netd_tunnel::UNIT_FILE.trim_start_matches('/')))
    };
    let (f, token, _) = tunnel("active");
    assert!(host::with(f, cli(&["--config", c, "factory-reset", "--yes"])).await.is_err());
    assert!(token.exists() && d.join("data/tapkvm.db").exists(), "nothing deleted while the tunnel runs");
    let (f, token, unit) = tunnel("inactive");
    host::with(f, cli(&["--config", c, "factory-reset", "--yes"])).await.unwrap();
    assert!(!token.exists() && !unit.exists(), "the reset left the tunnel");
    assert!(!d.join("data/tapkvm.db").exists());
    let kept: Vec<String> =
        std::fs::read_dir(d.join("data")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(kept.iter().any(|n| n.starts_with("factory-reset-") && n.ends_with(".audit.jsonl")), "{kept:?}");
    // Unknown commands and arguments are refused by the parser.
    assert!(cli(&["--config", c, "no-such-command"]).await.is_err());
    let _ = std::fs::remove_dir_all(&d);
}

/// `init` runs at each update. It gives no account rights that an administrator took away,
/// and it makes no account while somebody can manage the users.
#[tokio::test]
async fn init_leaves_the_accounts_alone_while_somebody_manages_the_users() {
    use crate::perm::{Perm, PermSet};
    let d = fresh("cli-init-roles");
    let cfg = config_in(&d);
    let (c, creds) = (cfg.to_str().unwrap().to_string(), d.join("creds.txt"));
    let init = async || cli(&["--config", &c, "init", "--credentials-file", creds.to_str().unwrap()]).await.unwrap();
    let path = d.join("data/tapkvm.db");
    // The changes of an administrator, saved.
    let change = |f: &dyn Fn(&crate::db::Db)| {
        let db = crate::db::Db::open(&path).unwrap();
        f(&db);
        db.flush().unwrap();
    };
    let state = || {
        let db = crate::db::Db::open(&path).unwrap();
        let users: Vec<(String, String, bool)> = db.list_users().unwrap().into_iter().map(|u| (u.username, u.role, u.disabled)).collect();
        let roles: Vec<String> =
            db.audit_list(0, None, "user.role").unwrap().into_iter().map(|e| format!("{} {}", e.actor, e.target)).collect();
        (users, roles, db.count_admins().unwrap())
    };
    init().await;
    let first = state().0[0].0.clone();
    let id = |db: &crate::db::Db, n: &str| db.user_by_name(n).unwrap().unwrap().id;

    // The owner makes an own administrator, and the installer's account may only watch.
    change(&|db| {
        db.create_user("anna", "h", "admin", "").unwrap();
        db.set_role(id(db, &first), "viewer").unwrap();
    });
    let before = state();
    init().await;
    assert_eq!(state(), before, "an update changes no account");

    // All user managers are in a group of the owner.
    change(&|db| {
        let g = db.create_group("Owners", "", &[Perm::UsersManage, Perm::SettingsManage].into_iter().collect()).unwrap();
        db.set_user_access(id(db, "anna"), &[g], &PermSet::default()).unwrap();
    });
    let before = state();
    init().await;
    assert_eq!(state(), before, "no new administrator");

    // Nobody is left who can manage the users: the installer's account can again, and the trail says so.
    change(&|db| db.delete_user(id(db, "anna")).unwrap());
    init().await;
    let (users, roles, managers) = state();
    assert_eq!((users.len(), managers), (1, 1), "{users:?}");
    assert_eq!(roles, [format!("cli(root) {first} -> admin")]);

    // That account is disabled: it stays so, and there is a new one with a password.
    change(&|db| db.set_disabled(id(db, &first), true).unwrap());
    std::fs::remove_file(&creds).unwrap();
    init().await;
    let (users, _, managers) = state();
    assert_eq!((users.len(), managers), (2, 1), "{users:?}");
    assert!(users.iter().any(|u| u.0 == first && u.2), "{users:?}");
    assert!(creds.exists());
    let _ = std::fs::remove_dir_all(&d);
}

/// A package signed with `key` holding `files`.
fn package(dir: &std::path::Path, key: &tapkvm_pkg::Key, version: &str, files: &[(&str, u32, Vec<u8>)]) -> std::path::PathBuf {
    let p = dir.join(format!("p-{version}-{}.tapkvmpkg", files.len()));
    let src: Vec<tapkvm_pkg::Source> =
        files.iter().map(|(n, m, d)| tapkvm_pkg::Source { path: n.to_string(), mode: *m, data: d.clone() }).collect();
    let target = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    tapkvm_pkg::write(std::fs::File::create(&p).unwrap(), key, version, &target, 1_800_000_000, "abc", &src).unwrap();
    p
}

/// Staging a signed package (D89) without installing anything: a good one
/// becomes a release folder with its manifest; an unknown signer, an older
/// version (unless allowed), a package without the server binary, or a
/// binary that doesn't run here are refused and leave no folder behind.
/// The status shows the trusted keys and the installed/previous releases.
#[test]
fn staging_signed_packages_and_the_update_status() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let d = fresh("update-stage");
    let (base, keys) = (d.join("opt"), d.join("keys"));
    std::fs::create_dir_all(&keys).unwrap();
    let key = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
    let other = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
    std::fs::write(keys.join(format!("{}.pub", key.id())), hex::encode(key.public())).unwrap();
    // SAFETY: tests that read these variables hold ENV.
    unsafe {
        std::env::set_var("TAPKVM_UPDATE_BASE", &base);
        std::env::set_var("TAPKVM_UPDATE_KEYS", &keys);
    }
    let works = b"#!/bin/sh\necho 'tapkvm-server 99.0.0'\n".to_vec();
    let broken = b"#!/bin/sh\necho broken >&2\nexit 3\n".to_vec();
    let releases = || std::fs::read_dir(base.join("releases")).map(|r| r.flatten().count()).unwrap_or(0);

    let good = package(&d, &key, "99.0.0", &[("bin/tapkvm-server", 0o755, works.clone()), ("src/README.md", 0o644, b"hi".to_vec())]);
    let dir = crate::update::stage(&good, false).unwrap();
    assert!(dir.join("bin/tapkvm-server").is_file() && dir.join("src/README.md").is_file());
    let m: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["version"], "99.0.0");
    assert!(m.get("files").is_none(), "the saved manifest drops the file list");
    assert_eq!(releases(), 1);

    for (pkg, why) in [
        (package(&d, &other, "99.0.1", &[("bin/tapkvm-server", 0o755, works.clone())]), "signature"),
        (package(&d, &key, "0.0.1", &[("bin/tapkvm-server", 0o755, works.clone())]), "older"),
        (package(&d, &key, "99.0.2", &[("src/x", 0o644, b"x".to_vec())]), "no server binary"),
        (package(&d, &key, "99.0.3", &[("bin/tapkvm-server", 0o755, broken.clone())]), "does not work here"),
    ] {
        let e = crate::update::stage(&pkg, false).unwrap_err().to_string();
        assert!(e.contains(why) || (why == "signature" && e.to_lowercase().contains("key")), "{why}: {e}");
        assert_eq!(releases(), 1, "{why}: nothing left behind");
    }
    // The command line may go back a version on purpose.
    let old = package(&d, &key, "0.0.1", &[("bin/tapkvm-server", 0o755, works.clone())]);
    assert!(crate::update::stage(&old, true).is_ok());
    // 1.2.0 audit: through the server (the admin page), the root helper never
    // goes below its own floor, whatever the request says.
    let n = releases();
    let e = crate::update::stage_for_server(&old, true).unwrap_err().to_string();
    assert!(e.contains("cannot go back further than 1.2.0") && !e.starts_with('['), "{e}");
    assert_eq!(releases(), n, "nothing left behind");
    let newer = package(&d, &key, "99.0.5", &[("bin/tapkvm-server", 0o755, works.clone())]);
    let staged = crate::update::stage_for_server(&newer, false);
    assert!(staged.is_ok(), "an update is not a downgrade: {staged:?}");
    let _ = std::fs::remove_dir_all(staged.unwrap());
    assert!(crate::update::may_go_back("1.1.8", "1.1.9", "1.1.7"));
    assert!(crate::update::may_go_back("1.1.7", "1.1.9", "1.1.7"));
    assert!(!crate::update::may_go_back("1.1.6", "1.1.9", "1.1.7"));
    assert!(!crate::update::may_go_back("1.1.7-rc.1", "1.1.9", "1.1.7"), "a pre-release is older than its release");
    assert!(crate::update::may_go_back("1.1.10", "1.1.9", "1.1.7"), "not a downgrade at all");

    // Status: keys, and the release links.
    std::os::unix::fs::symlink(&dir, base.join("current")).unwrap();
    let st = crate::update::status();
    assert_eq!(st["keys"], json!([key.id()]));
    assert_eq!(st["current"]["version"], "99.0.0");
    assert_eq!(st["previous"], serde_json::Value::Null);
    assert_eq!(st["busy"], false);
    let e = crate::update::rollback(&d.join("db")).unwrap_err().to_string();
    assert!(e.contains("no previous release"), "{e}");
    unsafe {
        std::env::remove_var("TAPKVM_UPDATE_BASE");
        std::env::remove_var("TAPKVM_UPDATE_KEYS");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// How TapKVM was installed decides how it may be updated (D134).
#[test]
fn the_install_channel_follows_the_package_manager() {
    let d = fresh("channel");
    assert_eq!(crate::update::channel_in(&d, |_| true), "installer");
    std::fs::create_dir_all(d.join("usr/bin")).unwrap();
    std::fs::write(d.join("usr/bin/tapkvm-server"), "").unwrap();
    std::fs::create_dir_all(d.join("var/lib/rpm")).unwrap();
    assert_eq!(crate::update::channel_in(&d, |_| false), "installer", "rpm doesn't own it");
    assert_eq!(crate::update::channel_in(&d, |c| c == ["rpm", "-q", "--quiet", "tapkvm-server"]), "rpm");
    std::fs::create_dir_all(d.join("var/lib/dpkg/info")).unwrap();
    std::fs::write(d.join("var/lib/dpkg/info/tapkvm-server.list"), "").unwrap();
    assert_eq!(crate::update::channel_in(&d, |_| true), "deb");
    let _ = std::fs::remove_dir_all(&d);
}

/// The Update card through the router: the status merges the root helper's
/// answer with this device's history and the GitHub source; applying and
/// going back need elevation, are audited, and report the helper's refusal.
#[tokio::test]
async fn update_page_against_a_fake_root_helper() {
    let n = FakeNetd::start("upd", |r| match r["cmd"].as_str() {
        Some("update_status") => crate::netctl::NetdResponse::ok(json!({ "running_version": "1.0.13", "busy": false })),
        Some("update_rollback") => crate::netctl::NetdResponse::err("there is no previous release to go back to"),
        _ => crate::netctl::NetdResponse::err("unexpected"),
    });
    let (app, _rx, _d) = test_app_netd("upd", &n);
    crate::api::note_version_as(&app, "1.0.12", None);
    crate::api::note_version_as(&app, "1.0.13", None);
    crate::api::note_version_as(&app, "1.0.13", None);
    let a = admin(&app).await;
    let s = a.get("/api/update").await;
    assert_eq!(s.status, S::OK, "{:?}", s.json);
    assert_eq!(s.json["running_version"], "1.0.13");
    let installs = s.json["installs"].as_array().unwrap();
    assert_eq!(installs.len(), 2, "the same version twice is one entry: {installs:?}");
    assert_eq!((installs[0]["version"].as_str(), installs[0]["from"].as_str()), (Some("1.0.13"), Some("1.0.12")));
    assert_eq!(s.json["github"]["built_in"], crate::update_github::BUILT_IN_REPO);
    let r = a.post("/api/update/rollback", json!({})).await;
    assert!(!r.status.is_success());
    assert!(r.json["error"].as_str().unwrap().contains("no previous release"), "{:?}", r.json);
    let audit: Vec<(String, String)> =
        app.db.audit_list(0, None, "update.rollback").unwrap().into_iter().map(|r| (r.action, r.result)).collect();
    assert_eq!(audit, [("update.rollback".to_string(), "failed".to_string())]);
    // Failed releases are remembered by version, at most ten.
    for v in 0..12 {
        crate::api::note_failed_release(&app, &format!("1.1.{v}-1800000000-1"));
    }
    let f = crate::api::failed_releases(&app);
    assert_eq!((f.len(), f.first().map(String::as_str), f.last().map(String::as_str)), (10, Some("1.1.2"), Some("1.1.11")));
    // Without elevation: refused before the helper is asked.
    let mut plain = Http::new(&app);
    plain.login_web("admin", ADMIN_PW.as_str(), None).await;
    let before = n.sent("update_rollback").len();
    assert_eq!(plain.post("/api/update/rollback", json!({})).await.status, S::FORBIDDEN);
    assert_eq!(n.sent("update_rollback").len(), before);
}

/// The firewall page through the router: reading shows the helper's state;
/// a change needs elevation, goes to the helper with the confirmation window,
/// is audited with what changed; confirming keeps it; a refused change is
/// reported and audited as failed.
#[tokio::test]
async fn firewall_page_against_a_fake_root_helper() {
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r2 = refuse.clone();
    let n = FakeNetd::start("fw", move |r| match r["cmd"].as_str() {
        Some("firewall_status") => crate::netctl::NetdResponse::ok(json!({ "active": true, "pending_secs": 0, "backend": "nft" })),
        Some("firewall_apply") if r2.load(std::sync::atomic::Ordering::SeqCst) => crate::netctl::NetdResponse::err("nft refused the rules"),
        Some("firewall_apply") => crate::netctl::NetdResponse::ok(json!({ "pending_secs": 60 })),
        Some("firewall_confirm") => crate::netctl::NetdResponse::ok(json!({})),
        _ => crate::netctl::NetdResponse::err("unexpected"),
    });
    let (app, _rx, _d) = test_app_netd("fw", &n);
    let a = admin(&app).await;
    let g = a.get("/api/firewall").await;
    assert_eq!(g.status, S::OK, "{:?}", g.json);
    let mut plain = Http::new(&app);
    plain.login_web("admin", ADMIN_PW.as_str(), None).await;
    let rules = json!([{ "port": 8080, "proto": "tcp", "from": "10.0.0.0/8", "note": "lab" }]);
    assert_eq!(plain.post("/api/firewall", json!({ "enabled": true, "rules": rules })).await.status, S::FORBIDDEN);
    assert!(n.sent("firewall_apply").is_empty(), "not elevated: the helper isn't asked");
    let r = a.post("/api/firewall", json!({ "enabled": true, "rules": rules })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let sent = n.sent("firewall_apply");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["confirm_secs"], crate::firewall::CONFIRM_SECS);
    assert!(sent[0].to_string().contains("8080"), "the own rule is in the plan: {}", sent[0]);
    let c = a.post("/api/firewall/confirm", json!({})).await;
    assert_eq!((c.status, c.json["confirmed"].as_bool()), (S::OK, Some(true)), "{:?}", c.json);
    // Nothing waiting any more.
    assert_eq!(a.post("/api/firewall/confirm", json!({})).await.json["confirmed"], false);
    // P-C3: the same port from two sources is two rules, and both are kept.
    let two = json!([{ "port": 8080, "proto": "tcp", "from": "10.0.0.0/8", "note": "lab" }, { "port": 8080, "proto": "tcp", "from": "192.168.1.0/24", "note": "office" }]);
    assert_eq!(a.post("/api/firewall", json!({ "enabled": true, "rules": two })).await.status, S::OK);
    assert_eq!(a.post("/api/firewall/confirm", json!({})).await.json["confirmed"], true);
    let custom = a.get("/api/firewall").await.json["custom"].clone();
    let froms: Vec<&str> = custom.as_array().unwrap().iter().filter(|r| r["port"] == 8080).filter_map(|r| r["from"].as_str()).collect();
    assert_eq!(froms, ["10.0.0.0/8", "192.168.1.0/24"], "{custom}");
    // A bad rule never reaches the helper; a refused change is reported.
    let bad = a.post("/api/firewall", json!({ "enabled": true, "rules": [{ "port": 0, "proto": "tcp", "from": "", "note": "" }] })).await;
    assert_eq!(bad.status, S::BAD_REQUEST);
    refuse.store(true, std::sync::atomic::Ordering::SeqCst);
    let no = a.post("/api/firewall", json!({ "enabled": false, "rules": [] })).await;
    assert_eq!(no.status, S::BAD_REQUEST);
    assert!(no.json["error"].as_str().unwrap().contains("nft refused"));
    let audit: Vec<String> =
        app.db.audit_list(0, None, "firewall.").unwrap().into_iter().map(|r| format!("{} {}", r.action, r.result)).collect();
    assert!(audit.contains(&"firewall.change ok".to_string()) && audit.contains(&"firewall.confirm ok".to_string()), "{audit:?}");
    assert!(audit.iter().filter(|a| *a == "firewall.change failed").count() >= 1, "{audit:?}");
}

/// After an update, the card offered the version that now runs as a download until someone
/// pressed *Check now* again: the finding of a check is compared with the running version
/// each time it is shown.
#[tokio::test]
async fn an_old_check_does_not_offer_the_version_that_runs() {
    let n = FakeNetd::start("gh-stale", |_| crate::netctl::NetdResponse::ok(json!({ "busy": false })));
    let (app, _rx, dir) = test_app_netd("gh-stale", &n);
    let a = super::perms::elevated_admin(&app).await;
    let me = env!("CARGO_PKG_VERSION");
    let pkg = json!({ "name": "tapkvm.tapkvmpkg", "size": 5, "url": "https://github.com/o/r/releases/download/x/y" });
    // What a check before the update left behind.
    let found = |latest: &str, package: &serde_json::Value| {
        json!({ "latest": latest, "newer": true, "installable": true, "reinstallable": false, "package": package, "checked": 5 })
            .to_string()
    };
    let last = async |v: String| {
        app.db.set_setting_quiet("update.github_last", &v).unwrap();
        a.get("/api/update").await.json["github"]["last"].clone()
    };
    let l = last(found(me, &pkg)).await;
    assert_eq!((&l["newer"], &l["installable"], &l["reinstallable"]), (&json!(false), &json!(false), &json!(true)), "{l}");
    assert_eq!((&l["checked"], &l["latest"]), (&json!(5), &json!(me)), "the rest stays: {l}");
    let l = last(found("999.0.0", &pkg)).await;
    assert_eq!((&l["newer"], &l["installable"], &l["reinstallable"]), (&json!(true), &json!(true), &json!(false)), "{l}");
    let l = last(found("0.0.1", &pkg)).await;
    assert_eq!((&l["newer"], &l["installable"], &l["reinstallable"]), (&json!(false), &json!(false), &json!(false)), "{l}");
    let l = last(found("999.0.0", &serde_json::Value::Null)).await;
    assert_eq!((&l["newer"], &l["installable"]), (&json!(true), &json!(false)), "no package for this device: {l}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Another web server had port 80 when TapKVM started. Later the port is free.
#[tokio::test]
async fn the_http_page_comes_when_the_port_is_free_again() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (app, _rx) = test_app();
    let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = held.local_addr().unwrap();
    crate::listen_http(app, addr, Duration::from_millis(50)).await;
    drop(held);
    let mut answer = String::new();
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Ok(mut s) = tokio::net::TcpStream::connect(addr).await {
            s.write_all(b"GET / HTTP/1.1\r\nHost: tapkvm.test\r\nConnection: close\r\n\r\n").await.unwrap();
            s.read_to_string(&mut answer).await.unwrap();
            break;
        }
    }
    assert!(answer.starts_with("HTTP/1.1 "), "no answer on the free port: {answer:?}");
}
