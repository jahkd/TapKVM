//! `tapkvm-server admin …` in process (D34, D64): the command line against a
//! stopped server (it edits the database file under the data lock and saves
//! it verified) and against a running one over the real control socket, with
//! a fake root helper behind the commands that need one.

use super::*;
use crate::cli::AdminArgs;
use crate::control::{self, Ctl};
use crate::netctl::NetdResponse;
use axum::http::StatusCode;
use serde_json::json;

fn args(a: &[&str]) -> AdminArgs {
    use clap::Parser;
    #[derive(Parser)]
    struct T {
        #[command(flatten)]
        a: AdminArgs,
    }
    T::try_parse_from(std::iter::once("admin").chain(a.iter().copied())).unwrap_or_else(|e| panic!("{a:?}: {e}")).a
}

/// A stopped server's data folder and the config pointing at it.
fn stopped(name: &str) -> (Config, std::path::PathBuf) {
    let dir = crate::testtmp::dir(&format!("cli-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.server.data_dir = dir.clone();
    cfg.network.netd_socket.clear();
    (cfg, dir)
}

/// Run `admin` with `--socket` pointing at `sock` (missing: the server is stopped).
async fn admin_at(cfg: &Config, sock: &std::path::Path, a: &[&str]) -> anyhow::Result<()> {
    let mut all = vec!["--socket", sock.to_str().unwrap()];
    all.extend_from_slice(a);
    crate::cli::run(cfg.clone(), args(&all)).await
}

fn file_db(cfg: &Config) -> db::Db {
    db::Db::open(&cfg.db_path()).unwrap()
}

fn audited(db: &db::Db, action: &str) -> Vec<String> {
    db.audit_list(0, None, action).unwrap().into_iter().filter(|r| r.action == action).map(|r| r.target).collect()
}

fn staged(dir: &std::path::Path) -> Vec<(String, Option<String>)> {
    std::fs::read_to_string(dir.join("config-staged.json")).ok().map(|s| serde_json::from_str(&s).unwrap()).unwrap_or_default()
}

/// Server stopped: every account, device, audit, log, settings and macro
/// command works on the database file, is audited as root, and is saved.
#[tokio::test]
async fn the_command_line_edits_the_database_file_when_the_server_is_stopped() {
    let (cfg, dir) = stopped("offline");
    let sock = dir.join("run").join("control.sock");
    let run = |a: &'static [&'static str]| {
        let (cfg, sock) = (cfg.clone(), sock.clone());
        async move { admin_at(&cfg, &sock, a).await }
    };
    run(&["--offline", "user", "add", "boss", "--role", "admin", "--password", "correct-horse-battery"]).await.unwrap();
    // No socket there: the same as --offline.
    run(&["user", "add", "tv"]).await.unwrap();
    {
        let db = file_db(&cfg);
        let boss = db.user_by_name("boss").unwrap().unwrap();
        assert_eq!(boss.role, "admin");
        assert!(crate::auth::verify_password(&boss.pw_hash, "correct-horse-battery"));
        assert_eq!(db.user_by_name("tv").unwrap().unwrap().role, "viewer");
        assert_eq!(audited(&db, "user.create"), ["tv (viewer)", "boss (admin)"], "saved to the file, newest first");
    }
    let group = file_db(&cfg).list_groups().unwrap().into_iter().map(|g| g.name).find(|n| n.to_lowercase().contains("view")).unwrap();
    for a in [
        vec!["user", "passwd", "tv", "--password", "another-long-pass-1"],
        vec!["user", "role", "tv", "admin"],
        vec!["user", "role", "tv", "viewer"],
        vec!["user", "groups", "tv", group.as_str()],
        vec!["user", "disable", "tv"],
        vec!["user", "enable", "tv"],
        vec!["user", "logout", "tv"],
        vec!["totp", "status", "boss"],
        vec!["totp", "reset", "boss"],
        vec!["device", "list"],
        vec!["audit", "verify"],
        vec!["audit", "list", "--limit", "5"],
        vec!["logs", "--level", "warn"],
        vec!["settings"],
        vec!["settings", "set", "quality.auto", "0"],
        vec!["status"],
        vec!["--json", "status"],
        vec!["user", "list"],
        vec!["flush"],
    ] {
        let mut full = vec!["--socket", sock.to_str().unwrap()];
        full.extend(a.iter().copied());
        crate::cli::run(cfg.clone(), args(&full)).await.unwrap_or_else(|e| panic!("{a:?}: {e:#}"));
    }
    {
        let db = file_db(&cfg);
        let tv = db.user_by_name("tv").unwrap().unwrap();
        assert!(crate::auth::verify_password(&tv.pw_hash, "another-long-pass-1"));
        assert!(!tv.disabled && tv.role == "viewer");
        assert_eq!(db.setting("quality.auto").unwrap().as_deref(), Some("0"));
        for a in
            ["user.password_reset", "user.role", "user.access", "user.disable", "user.enable", "sessions.revoke", "totp.reset", "db.flush"]
        {
            assert!(!audited(&db, a).is_empty(), "{a} not in the saved audit trail");
        }
        assert!(db.audit_verify().unwrap().ok);
    }
    // Macros are kept in the database too (D73).
    let f = dir.join("m.txt");
    std::fs::write(&f, "Ctrl+Alt+Delete\nwait 100\ntype hello\n").unwrap();
    let fs = f.to_str().unwrap().to_string();
    let s = sock.to_str().unwrap().to_string();
    crate::cli::run(cfg.clone(), args(&["--socket", &s, "kvm", "macro-set", "Login", &fs])).await.unwrap();
    run(&["kvm", "macros"]).await.unwrap();
    run(&["kvm", "macros", "Login"]).await.unwrap();
    assert_eq!(crate::kvm::typing::macros_of(&file_db(&cfg)).len(), 1);
    assert!(run(&["kvm", "macros", "Nope"]).await.unwrap_err().to_string().contains("no macro"));
    run(&["kvm", "macro-rm", "Login"]).await.unwrap();
    assert!(crate::kvm::typing::macros_of(&file_db(&cfg)).is_empty());
    assert!(run(&["kvm", "macro-rm", "Login"]).await.is_err(), "already gone");
    // Refusals.
    assert!(run(&["user", "del", "boss"]).await.unwrap_err().to_string().contains("last admin"));
    assert!(run(&["user", "add", "boss"]).await.unwrap_err().to_string().contains("already exists"));
    assert!(run(&["user", "passwd", "nobody"]).await.unwrap_err().to_string().contains("no such user"));
    assert!(run(&["device", "revoke", "99"]).await.unwrap_err().to_string().contains("no device"));
    // Live-only commands say why they can't run.
    let e = run(&["pair", "boss"]).await.unwrap_err().to_string();
    assert!(e.contains("needs root") || e.contains("not running"), "{e}");
    let e = run(&["--offline", "firewall", "status"]).await.unwrap_err().to_string();
    assert!(e.contains("needs root") || e.contains("not running"), "{e}");
    run(&["user", "del", "tv"]).await.unwrap();
    assert!(file_db(&cfg).user_by_name("tv").unwrap().is_none());
    // A server holding the data folder: never edited underneath it.
    let lock = db::DataLock::try_acquire(&dir).unwrap().unwrap();
    let e = run(&["user", "list"]).await.unwrap_err().to_string();
    assert!(e.contains("does not edit the database"), "{e}");
    drop(lock);
    let _ = std::fs::remove_dir_all(dir);
}

/// D64: `config set` stages next to the control socket (checked at once),
/// `changes`/`revert`/`delete` edit the staging, `commit` applies all at once
/// and clears it; `get`, `show`, `export` and `import` work on the file too.
#[tokio::test]
async fn config_staging_round_trip_with_the_server_stopped() {
    let (cfg, dir) = stopped("config");
    let sock = dir.join("control.sock");
    let run = |a: Vec<&str>| {
        let (cfg, sock) = (cfg.clone(), sock.clone());
        let a: Vec<String> = a.into_iter().map(String::from).collect();
        async move { admin_at(&cfg, &sock, &a.iter().map(String::as_str).collect::<Vec<_>>()).await }
    };
    run(vec!["config", "set", "audio.enabled=0", "kvm.rel_step=4"]).await.unwrap();
    assert_eq!(staged(&dir), [("audio.enabled".to_string(), Some("0".to_string())), ("kvm.rel_step".to_string(), Some("4".to_string()))]);
    run(vec!["config", "delete", "kvm.mouse_mode"]).await.unwrap();
    assert_eq!(staged(&dir).last().unwrap(), &("kvm.mouse_mode".to_string(), None));
    assert!(run(vec!["config", "delete", "no.such.key"]).await.unwrap_err().to_string().contains("unknown"));
    assert!(run(vec!["config", "set", "kvm.rel_step=999"]).await.is_err(), "checked when staged");
    assert!(run(vec!["config", "set", "kvm.rel_step"]).await.unwrap_err().to_string().contains("key=value"));
    assert_eq!(staged(&dir).len(), 3, "a refused change stages nothing");
    run(vec!["config", "changes"]).await.unwrap();
    run(vec!["config", "show"]).await.unwrap();
    run(vec!["config"]).await.unwrap();
    run(vec!["config", "show", "kvm.", "-v"]).await.unwrap();
    run(vec!["--json", "config", "show"]).await.unwrap();
    run(vec!["config", "revert", "kvm.rel_step"]).await.unwrap();
    assert_eq!(staged(&dir).len(), 2);
    {
        let db = file_db(&cfg);
        db.set_setting("kvm.mouse_mode", "relative").unwrap();
        db.flush().unwrap();
    }
    run(vec!["config", "commit"]).await.unwrap();
    {
        let db = file_db(&cfg);
        assert_eq!(db.setting("audio.enabled").unwrap().as_deref(), Some("0"));
        assert_eq!(db.setting("kvm.mouse_mode").unwrap(), None, "back to the default");
        assert_eq!(db.setting("kvm.rel_step").unwrap(), None, "reverted before the commit");
        assert_eq!(audited(&db, "settings.change").len(), 2);
    }
    assert!(!dir.join("config-staged.json").exists(), "a commit clears the staging");
    assert!(run(vec!["config", "commit"]).await.unwrap_err().to_string().contains("no staged changes"));
    run(vec!["config", "get", "audio.enabled"]).await.unwrap();
    run(vec!["config", "get", "kvm.rel_step"]).await.unwrap();
    assert!(run(vec!["config", "get", "no.such.key"]).await.unwrap_err().to_string().contains("unknown setting"));
    run(vec!["config", "export"]).await.unwrap();
    run(vec!["config", "export", "kvm.", "--all"]).await.unwrap();
    // Import: comments and blank lines skipped, every line checked.
    let f = dir.join("import.conf");
    std::fs::write(&f, "# from another box\n\nkvm.rel_step = 6\nsession.idle_minutes='45'\n").unwrap();
    run(vec!["config", "import", f.to_str().unwrap()]).await.unwrap();
    assert_eq!(staged(&dir).len(), 2);
    std::fs::write(&f, "kvm.rel_step=6\nkvm.rel_step=0\n").unwrap();
    let e = run(vec!["config", "import", f.to_str().unwrap()]).await.unwrap_err().to_string();
    assert!(e.starts_with("line 2:"), "{e}");
    run(vec!["config", "revert"]).await.unwrap();
    assert!(staged(&dir).is_empty());
    // --now: staged and committed in one go.
    run(vec!["config", "set", "--now", "kvm.rel_step=5"]).await.unwrap();
    assert_eq!(file_db(&cfg).setting("kvm.rel_step").unwrap().as_deref(), Some("5"));
    run(vec!["--json", "config", "set", "--now", "kvm.rel_step=7"]).await.unwrap();
    assert_eq!(file_db(&cfg).setting("kvm.rel_step").unwrap().as_deref(), Some("7"));
    assert!(staged(&dir).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// The terminal policy and updates are root's (D113, D89): anyone else is
/// told so before anything changes. (As root these would change the system,
/// so they only run as a normal user.)
#[tokio::test]
async fn terminal_policy_and_updates_need_root() {
    if crate::config::is_root() {
        return;
    }
    let (cfg, dir) = stopped("rootonly");
    let sock = dir.join("control.sock");
    admin_at(&cfg, &sock, &["terminal", "status"]).await.unwrap();
    admin_at(&cfg, &sock, &["--json", "terminal", "status"]).await.unwrap();
    for a in [&["terminal", "allow", "--user", "pi"][..], &["terminal", "deny"]] {
        assert!(admin_at(&cfg, &sock, a).await.unwrap_err().to_string().contains("root's decision"), "{a:?}");
    }
    for a in [&["update", "status"][..], &["update", "keys"], &["update", "rollback", "--yes"]] {
        assert!(admin_at(&cfg, &sock, a).await.unwrap_err().to_string().contains("run with sudo"), "{a:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// What `control::execute` refuses, with or without a server.
#[tokio::test]
async fn control_commands_refuse_bad_input() {
    let d = db::Db::open_in_memory().unwrap();
    let ex = |c: Ctl| control::execute(&d, None, c);
    let err = |r: anyhow::Result<Value>| r.unwrap_err().to_string();
    assert!(err(ex(Ctl::UserAdd { name: "a b".into(), role: "admin".into(), password: None }).await).contains("invalid username"));
    assert!(err(ex(Ctl::UserAdd { name: "ab".into(), role: "root".into(), password: None }).await).contains("admin or viewer"));
    assert!(!err(ex(Ctl::UserAdd { name: "ab".into(), role: "admin".into(), password: Some("short".into()) }).await).is_empty());
    ex(Ctl::UserAdd { name: "ab".into(), role: "admin".into(), password: None }).await.unwrap();
    assert!(!err(ex(Ctl::UserPasswd { name: "ab".into(), password: Some("ab".into()) }).await).is_empty(), "too weak");
    assert!(err(ex(Ctl::UserRole { name: "ab".into(), role: "owner".into() }).await).contains("admin or viewer"));
    assert!(err(ex(Ctl::UserEnable { name: "ab".into(), enabled: false }).await).contains("last admin"));
    assert!(err(ex(Ctl::KvmMacroSet { name: "x".into(), script: "Ctrl+Nope+Key".into() }).await).len() > 3);
    for c in [
        Ctl::Firewall { action: None, port: None, from: String::new(), note: String::new() },
        Ctl::Power { action: None },
        Ctl::KvmMedia { insert: None, eject: false, cdrom: false, read_only: true },
        Ctl::Kvm { test: false },
        Ctl::Tools { enable: None, once: false },
        Ctl::Pair { name: "ab".into() },
    ] {
        assert!(control::needs_server(&c));
        assert!(err(ex(c).await).contains("running server"));
    }
    assert!(err(ex(Ctl::ConfigCommit { changes: vec![] }).await).contains("no changes"));
    assert!(err(ex(Ctl::ConfigCommit { changes: vec![("no.such".into(), None)] }).await).contains("unknown setting"));
    // Recording a root action (updates) and turning the firewall on with
    // the server stopped are allowed.
    ex(Ctl::AuditNote { action: "update.apply".into(), target: "from 1 to 2".into(), result: "started".into() }).await.unwrap();
    assert_eq!(audited(&d, "update.apply"), ["from 1 to 2"]);
    ex(Ctl::ConfigCommit { changes: vec![(crate::firewall::KEY_ENABLED.into(), Some("1".into()))] }).await.unwrap();
    // D115: a shorter app sign-in limit shortens the sign-ins already issued.
    ex(Ctl::ConfigCommit { changes: vec![("session.app_token_days".into(), Some("7".into()))] }).await.unwrap();
    assert_eq!(audited(&d, "session.app_sign_ins_shortened").len(), 1);
    ex(Ctl::ConfigCommit { changes: vec![("session.app_token_days".into(), Some("30".into()))] }).await.unwrap();
    assert_eq!(audited(&d, "session.app_sign_ins_shortened").len(), 1, "a longer limit leaves them alone");
    let shown = ex(Ctl::ConfigShow).await.unwrap();
    assert!(shown.as_array().unwrap().iter().any(|e| e["internal"] == true), "internal keys are listed read-only");
    let list = ex(Ctl::SettingsList).await.unwrap();
    assert_eq!(list["session.app_token_days"], "30");
}

/// A fake root helper for the live commands: firewall, tools, power pins, media.
fn live_netd(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("firewall_status") => NetdResponse::ok(json!({ "active": true, "pending_secs": 0, "backend": "nft" })),
        Some("firewall_apply") => NetdResponse::ok(json!({ "pending_secs": 60 })),
        Some("tools_status") => NetdResponse::ok(json!({ "pm": "apt", "tools": {
            "fail2ban": { "supported": true, "installed": false },
            "needrestart": { "supported": true, "installed": true },
            "apt-listbugs": { "supported": false },
            "libpam-tmpdir": { "supported": true, "installed": false },
        }})),
        Some("gpio_read") => NetdResponse::ok(json!({ "active": true })),
        _ => NetdResponse::ok(json!({})),
    })
}

async fn send(sock: &std::path::Path, c: Ctl) -> anyhow::Result<Value> {
    Ok(control::send(&c, sock).await?.expect("the server answers"))
}

/// Server running: the CLI talks to it over the control socket (no file
/// access), and the commands that need the live server work, audited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_command_line_talks_to_the_running_server() {
    let _turn = super::POWER_BUTTON.lock().await;
    let n = live_netd("ctl-live");
    let (app, _rx, dir) = test_app_netd("ctl-live", &n);
    let sock = crate::testtmp::dir("ctl").join("c.sock");
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    {
        let (app, sock) = (app.clone(), sock.clone());
        tokio::spawn(async move { control::serve_at(app, &sock).await });
    }
    eventually("control socket", 5, || sock.exists()).await;
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777, 0o600, "only root and the server's account");
    let cfg = app.cfg.clone();
    let run = |a: Vec<String>| {
        let (cfg, sock) = (cfg.clone(), sock.clone());
        async move { admin_at(&cfg, &sock, &a.iter().map(String::as_str).collect::<Vec<_>>()).await }
    };
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    let st = send(&sock, Ctl::Status).await.unwrap();
    assert_eq!((st["server"].as_str(), st["name"].as_str()), (Some("running"), Some("test")));
    assert!(st["version"].is_string() && st["fingerprint"].is_string() && st["stream"].is_object(), "{st}");
    for a in [
        v(&["status"]),
        v(&["--json", "status"]),
        v(&["user", "list"]),
        v(&["user", "add", "op", "--password", "swordfish-blue-77"]),
        v(&["user", "passwd", "op", "--password", "swordfish-blue-88"]),
        v(&["user", "disable", "op"]),
        v(&["user", "enable", "op"]),
        v(&["user", "logout", "op"]),
        v(&["pair", "viewer"]),
        v(&["logs"]),
        v(&["flush"]),
        v(&["audit", "verify"]),
        v(&["config", "show", "kvm."]),
        v(&["settings", "set", "quality.auto", "0"]),
        v(&["config", "set", "--now", "session.idle_minutes=45"]),
    ] {
        run(a.clone()).await.unwrap_or_else(|e| panic!("{a:?}: {e:#}"));
    }
    assert!(app.db.user_by_name("op").unwrap().is_some(), "the running server's database, not a file");
    assert_eq!(app.db.setting("session.idle_minutes").unwrap().as_deref(), Some("45"));
    assert_eq!(audited(&app.db, "pairing.create"), ["viewer"]);
    let p = send(&sock, Ctl::Pair { name: "viewer".into() }).await.unwrap();
    assert_eq!(p["code"].as_str().unwrap().len(), 6);
    assert!(p["uri"].as_str().unwrap().contains(&format!("fp={}", app.tls_fingerprint)));
    let groups: Vec<String> = app.db.list_groups().unwrap().into_iter().map(|g| g.name).collect();
    run(v(&["user", "groups", "op", &groups[groups.len() - 1]])).await.unwrap();
    // G23: with the server running, the firewall is turned on only through
    // `admin firewall on`, which checks you can still connect.
    let e = run(v(&["config", "set", "--now", "firewall.enabled=1"])).await.unwrap_err().to_string();
    assert!(e.contains("admin firewall on"), "{e}");

    // Firewall (D84): applied, then confirmed (--yes), audited.
    run(v(&["firewall", "status"])).await.unwrap();
    run(v(&["firewall", "allow", "8080", "--note", "lab", "--yes"])).await.unwrap();
    assert_eq!(n.sent("firewall_apply").len(), 1);
    assert_eq!(n.sent("firewall_confirm").len(), 1, "--yes confirms at once");
    assert_eq!(crate::firewall::custom_rules(&app).len(), 1);
    run(v(&["--json", "firewall", "deny", "8080", "--yes"])).await.unwrap();
    assert!(crate::firewall::custom_rules(&app).is_empty());
    let e = run(v(&["firewall", "deny", "9999", "--yes"])).await.unwrap_err().to_string();
    assert!(e.contains("no rule of your own"), "{e}");
    run(v(&["firewall", "off", "--yes"])).await.unwrap();
    let e = send(&sock, Ctl::Firewall { action: Some("explode".into()), port: None, from: String::new(), note: String::new() }).await;
    assert!(e.unwrap_err().to_string().contains("unknown firewall action"));
    assert!(audited(&app.db, "firewall.change").len() >= 3);

    // Power (D75): nothing wired yet, then a button on a pin.
    run(v(&["power", "status"])).await.unwrap();
    assert!(run(v(&["power", "press"])).await.unwrap_err().to_string().contains("not wired"));
    app.db.set_setting("power.button_line", "17").unwrap();
    run(v(&["power", "press"])).await.unwrap();
    assert_eq!(n.sent("gpio_pulse").len(), 1);
    assert_eq!(audited(&app.db, "power.press").len(), 1);
    assert!(send(&sock, Ctl::Power { action: Some("explode".into()) }).await.unwrap_err().to_string().contains("unknown power action"));

    // Keyboard/mouse and virtual media (D72, D74).
    run(v(&["kvm", "status"])).await.unwrap();
    run(v(&["kvm", "test"])).await.unwrap();
    app.db.set_setting("kvm.adapter", "ch9329").unwrap();
    app.db.set_setting("kvm.serial_port", "/dev/ttyUSB-tapkvm-test").unwrap();
    let k = send(&sock, Ctl::Kvm { test: true }).await.unwrap();
    assert_eq!((k["adapter"].as_str(), k["serial_port"].as_str()), (Some("ch9329"), Some("/dev/ttyUSB-tapkvm-test")));
    app.db.delete_setting("kvm.adapter").unwrap();
    run(v(&["kvm", "media"])).await.unwrap();
    assert!(run(v(&["kvm", "media-insert", "rescue.iso"])).await.unwrap_err().to_string().contains("turned off"));
    app.db.set_setting("kvm.media", "1").unwrap();
    run(v(&["kvm", "media-insert", "rescue.iso"])).await.unwrap();
    let q = n.sent("media_set");
    assert_eq!((q[0]["image"].as_str(), q[0]["cdrom"].as_bool()), (Some("rescue.iso"), Some(true)));
    run(v(&["kvm", "media-eject"])).await.unwrap();
    assert_eq!(n.sent("media_set")[1]["image"], json!(null));
    assert_eq!((audited(&app.db, "kvm.media_insert").len(), audited(&app.db, "kvm.media_eject").len()), (1, 1));

    // Security tools (D119, D121): report, schedule the supported ones once.
    run(v(&["tools", "status"])).await.unwrap();
    let t = send(&sock, Ctl::Tools { enable: Some(vec![]), once: false }).await.unwrap();
    assert_eq!(t["enabled"], json!(["fail2ban", "needrestart", "libpam-tmpdir"]));
    assert_eq!(t["unsupported"], json!(["apt-listbugs"]));
    assert!(!t["kept"].as_array().unwrap().contains(&json!("sysctl_harden")), "only the installer, on a new device: {t}");
    // The job's own record (not a setting): its last run set back to 0.
    let last_run = "job.hardening.last";
    assert_eq!(app.db.setting(last_run).unwrap().as_deref(), Some("0"), "the daily job runs now");
    run(v(&["tools", "enable", "fail2ban", "--once"])).await.unwrap();
    let t = send(&sock, Ctl::Tools { enable: Some(vec!["fail2ban".into()]), once: true }).await.unwrap();
    assert!(t["skipped"].is_string(), "offered before: {t}");
    assert!(run(v(&["tools", "enable", "telnetd"])).await.unwrap_err().to_string().contains("unknown tool"));

    // A one-time sign-in link, in every build (D188): not for an account that only watches.
    let l = send(&sock, Ctl::LoginCode { name: "admin".into() }).await.unwrap();
    assert!(l["url"].as_str().unwrap().contains("/#login-code="), "{l}");
    assert!(app.db.audit_list(0, None, "").unwrap().iter().any(|a| a.action == "login_code.create" && a.target == "admin"));
    assert!(run(v(&["login-code", "viewer"])).await.unwrap_err().to_string().contains("cannot use the admin page"));
    // A device is revoked and its viewers dropped.
    let mut tv = Http::new(&app);
    assert_eq!(tv.login_device("viewer", VIEWER_PW.as_str(), "tv").await.status, StatusCode::OK);
    let id = app.db.list_devices().unwrap()[0].id;
    run(v(&["device", "revoke", &id.to_string()])).await.unwrap();
    assert!(app.db.device(id).unwrap().unwrap().revoked);
    run(v(&["user", "del", "op"])).await.unwrap();
    assert!(app.db.user_by_name("op").unwrap().is_none());

    // Anything that isn't a command is answered, not fatal.
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut s = tokio::net::UnixStream::connect(&sock).await.unwrap();
    s.write_all(b"{\"cmd\":\"rm_rf\"}\n").await.unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).await.unwrap();
    let r: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().starts_with("bad request"), "{r}");
    assert!(control::send(&Ctl::Status, &dir.join("nothing.sock")).await.unwrap().is_none(), "no server: None, not an error");
    let _ = std::fs::remove_dir_all(dir);
}

/// The one-time link must open on a box that does not use port 443.
#[tokio::test]
async fn the_sign_in_link_has_the_port_of_the_box() {
    let mut cfg = crate::config::Config::default();
    cfg.server.https_port = 8443;
    let (app, _rx) = crate::tests::test_app_with(cfg);
    let r = crate::control::execute(&app.db, Some(&app), Ctl::LoginCode { name: "admin".into() }).await.unwrap();
    assert!(r["url"].as_str().unwrap().contains(":8443/#login-code="), "{}", r["url"]);
}

/// `page-on` that did not reach the trail does not leave the page unlocked.
#[tokio::test]
async fn a_failed_page_on_keeps_the_lock() {
    let dir = crate::testtmp::dir("page-on-fails");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(crate::tunnel::LOCK);
    crate::tunnel::set_page_lock(&file, true).unwrap();
    let fails = async { Err::<(), _>(anyhow::anyhow!("no answer")) };
    assert!(crate::cli::with_page_lock(&file, true, fails).await.is_err());
    assert!(file.exists(), "locked as before");
    crate::cli::with_page_lock(&file, true, async { anyhow::Ok(()) }).await.unwrap();
    assert!(!file.exists());
    let fails = async { Err::<(), _>(anyhow::anyhow!("no answer")) };
    assert!(crate::cli::with_page_lock(&file, false, fails).await.is_err());
    assert!(file.exists(), "page-off locks also without the server");
}

/// The page closes, but the command does not say "locked" when the server cannot see the
/// lock: an administrator could then turn the page on again.
#[tokio::test]
async fn page_off_fails_when_the_server_does_not_see_the_lock() {
    let (app, _rx) = crate::tests::test_app();
    let file = crate::tunnel::lock_file(&app);
    let _ = std::fs::remove_file(&file);
    app.db.set_setting(crate::tunnel::KEY_ADMIN_PAGE, "1").unwrap();
    let e = crate::control::execute(&app.db, Some(&app), Ctl::Page { on: false }).await.unwrap_err().to_string();
    assert!(e.contains("does not see the lock"), "{e}");
    assert_eq!(app.db.setting(crate::tunnel::KEY_ADMIN_PAGE).unwrap().as_deref(), Some("0"), "closed in any case");
    let last = &app.db.audit_list(1, None, "admin_page.locked").unwrap()[0];
    assert_ne!(last.result, "ok");
    crate::tunnel::set_page_lock(&file, true).unwrap();
    crate::control::execute(&app.db, Some(&app), Ctl::Page { on: false }).await.unwrap();
    std::fs::remove_file(&file).unwrap();
}

/// After the installer's account is gone, `admin login-code` asks which account.
#[tokio::test]
async fn a_login_code_without_a_name_needs_an_account_that_can_use_the_page() {
    let (app, _rx) = test_app();
    let code = async |name: &str| control::execute(&app.db, Some(&app), Ctl::LoginCode { name: name.into() }).await;
    let first = app.db.create_user("k3x9ab", "h", "admin", "").unwrap();
    app.db.set_setting(crate::auth::INIT_USER_KEY, "k3x9ab").unwrap();
    assert_eq!(code("").await.unwrap()["username"], "k3x9ab");
    let ask = async |why: &str| {
        let e = code("").await.unwrap_err().to_string();
        assert!(e.contains("which account?"), "{why}: {e}");
    };
    app.db.set_disabled(first, true).unwrap();
    ask("disabled").await;
    app.db.set_disabled(first, false).unwrap();
    app.db.set_role(first, "viewer").unwrap();
    ask("only watches").await;
    app.db.delete_user(first).unwrap();
    ask("deleted").await;
    assert!(code("k3x9ab").await.unwrap_err().to_string().contains("no such user"), "a name that was given");
    assert_eq!(code("admin").await.unwrap()["username"], "admin");
}

/// SECURITY.md: the trail has the refused commands too. The server is stopped or runs.
#[tokio::test]
async fn a_refusal_for_the_last_user_manager_is_in_the_trail() {
    let commands: [(&'static [&'static str], &str); 4] = [
        (&["user", "del", "boss"], "user.delete"),
        (&["user", "role", "boss", "viewer"], "user.role"),
        (&["user", "groups", "boss", "Viewer"], "user.access"),
        (&["user", "disable", "boss"], "user.disable"),
    ];
    let (cfg, dir) = stopped("last-manager");
    let db = file_db(&cfg);
    db.create_user("boss", "h", "admin", "").unwrap();
    db.flush().unwrap();
    drop(db);
    for (cmd, action) in commands {
        let e = admin_at(&cfg, &dir.join("run/control.sock"), cmd).await.unwrap_err().to_string();
        assert!(e.contains("last admin"), "{e}");
        let last = file_db(&cfg).audit_list(1, None, "").unwrap().remove(0);
        assert_eq!((last.action.as_str(), last.result.as_str()), (action, "refused: last user manager"));
        assert!(last.actor.starts_with("cli(root") && last.target.starts_with("boss"), "{last:?}");
    }
    assert_eq!(file_db(&cfg).count_admins().unwrap(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
