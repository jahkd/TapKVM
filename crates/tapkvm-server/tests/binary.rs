//! The real binary in a private folder: `init`, the small commands, `admin`
//! against the database file, `factory-reset`, and `serve` started on free
//! ports with the test-pattern backend, used over its control socket and
//! stopped with SIGTERM (it saves its database on the way out). No root,
//! no network, no root helper.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

#[path = "common/program.rs"]
mod program;

/// A private folder with a config file pointing everything into it.
struct Sandbox {
    dir: PathBuf,
    cfg: PathBuf,
    https: u16,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        Self::with(name, |_| {})
    }

    /// `edit` can change the config text before it is written.
    fn with(name: &str, edit: impl FnOnce(&mut String)) -> Self {
        let dir = std::env::temp_dir().join(format!("tkbin-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let https = free_port();
        let mut text = format!(
            "[server]\ndata_dir = \"{d}/data\"\nbind = \"127.0.0.1\"\nhttps_port = {https}\nhttp_port = 0\n\n\
             [network]\nnetd_socket = \"\"\nmanage_wifi = false\nhotspot_password_file = \"{d}/hotspot.psk\"\n\n\
             [video]\nbackend = \"test\"\n\n[audio]\nenabled = false\n",
            d = dir.display()
        );
        edit(&mut text);
        let cfg = dir.join("config.toml");
        std::fs::write(&cfg, text).unwrap();
        Self { dir, cfg, https }
    }

    fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(program::program("tapkvm-server", env!("CARGO_BIN_EXE_tapkvm-server")));
        for v in [
            "TAPKVM_CONFIG",
            "TAPKVM_DATA_DIR",
            "TAPKVM_CONTROL_SOCKET",
            "TAPKVM_BACKEND",
            "TAPKVM_HTTPS_PORT",
            "TAPKVM_HTTP_PORT",
            "TAPKVM_HOTSPOT_PASSWORD",
            "RUST_LOG",
            "NOTIFY_SOCKET",
            "WATCHDOG_USEC",
        ] {
            c.env_remove(v);
        }
        c.env("TAPKVM_RUNTIME_DIR", self.dir.join("run")).env("TAPKVM_NETD_SOCKET", "");
        c.arg("--config").arg(&self.cfg).args(args).stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    /// Run, expect success, return standard output.
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?} failed: {}\n{}", String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout));
        String::from_utf8(o.stdout).unwrap()
    }

    /// Run, expect failure, return standard error.
    fn fails(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(!o.status.success(), "{args:?} should fail: {}", String::from_utf8_lossy(&o.stdout));
        String::from_utf8(o.stderr).unwrap()
    }

    fn sock(&self) -> PathBuf {
        self.dir.join("run").join("control.sock")
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::park_timeout(Duration::from_millis(50));
    }
    panic!("timed out after {secs}s waiting for {what}");
}

fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

fn field<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines().find_map(|l| l.strip_prefix(&format!("{key}="))).unwrap_or_else(|| panic!("no {key} in {text}"))
}

#[test]
fn version_and_help() {
    let b = Sandbox::new("help");
    assert_eq!(b.ok(&["--version"]).trim(), format!("tapkvm-server {}", env!("CARGO_PKG_VERSION")));
    let help = b.ok(&["--help"]);
    for c in ["serve", "init", "admin", "edid", "pipeline", "fingerprint", "factory-reset", "board"] {
        assert!(help.contains(c), "{c} missing from --help:\n{help}");
    }
    assert!(b.ok(&["admin", "--help"]).contains("config"));
    assert_eq!(b.run(&["no-such-command"]).status.code(), Some(2));
    let e = b.fails(&["admin", "user", "add", "x", "--role", "root"]);
    assert!(e.contains("invalid value"), "{e}");
}

/// `init` (D83, D141): the admin account and its credentials file (0600),
/// the TLS certificate and a random hotspot password, once; again only with
/// --reset-admin; the hotspot password is checked. A generated hotspot
/// password is never printed (code scanning alert 77): the output says where
/// it is kept, and the installer shows it from that root-only file.
#[test]
fn init_creates_the_admin_and_the_hotspot_password_once() {
    let b = Sandbox::new("init");
    let creds = b.dir.join("creds.txt");
    let c = creds.to_str().unwrap();
    let out = b.ok(&["init", "--admin-user", "boss", "--credentials-file", c]);
    assert!(out.contains(&format!("admin credentials written to {c}")), "{out}");
    assert!(out.contains("setup hotspot password: generated for this device, stored in "), "{out}");
    assert!(out.contains(&format!(":{}", b.https)) && out.contains("TLS fingerprint: "), "{out}");
    assert_eq!(mode(&creds), 0o600);
    let text = std::fs::read_to_string(&creds).unwrap();
    assert_eq!(field(&text, "username"), "boss");
    let pw1 = field(&text, "password").to_string();
    assert_eq!(pw1.len(), 16);
    assert!(field(&text, "url").starts_with("https://") && field(&text, "tls_fingerprint").contains(':'));
    let psk = std::fs::read_to_string(b.dir.join("hotspot.psk")).unwrap();
    assert!((8..=63).contains(&psk.trim().len()) && mode(&b.dir.join("hotspot.psk")) == 0o600);
    assert!(!out.contains(psk.trim()), "init printed the generated hotspot password:\n{out}");
    assert!(b.data().join("tapkvm.db").exists());

    // Again: the account is kept, and so is a usable hotspot password.
    let out = b.ok(&["init", "--credentials-file", c]);
    assert!(out.contains("admin 'boss' already exists"), "{out}");
    assert!(!out.contains("hotspot password"), "{out}");
    assert_eq!(std::fs::read_to_string(b.dir.join("hotspot.psk")).unwrap(), psk);
    // --reset-admin: a new password, written again.
    b.ok(&["init", "--reset-admin", "--credentials-file", c]);
    let pw2 = field(&std::fs::read_to_string(&creds).unwrap(), "password").to_string();
    assert_ne!(pw1, pw2);
    // The hotspot password: 8 to 63 characters; the environment variable works.
    assert!(b.fails(&["init", "--hotspot-password", "short", "--credentials-file", c]).contains("8–63"));
    let o = b.cmd(&["init", "--credentials-file", c]).env("TAPKVM_HOTSPOT_PASSWORD", "a-good-hotspot-pw").output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("hotspot password written to"));
    assert_eq!(std::fs::read_to_string(b.dir.join("hotspot.psk")).unwrap(), "a-good-hotspot-pw\n");
    assert!(b.fails(&["init", "--admin-user", "not ok!", "--credentials-file", c]).contains("invalid admin username"));
    // An existing viewer named as the admin becomes one.
    b.ok(&["admin", "--offline", "user", "add", "tv"]);
    assert!(b.ok(&["init", "--admin-user", "tv", "--credentials-file", c]).contains("admin 'tv' already exists"));
    let users: serde_json::Value = serde_json::from_str(&b.ok(&["admin", "--offline", "--json", "user", "list"])).unwrap();
    let tv = users.as_array().unwrap().iter().find(|u| u["username"] == "tv").unwrap();
    assert_eq!(tv["role"], "admin");
    let audit = b.ok(&["admin", "--offline", "audit", "list"]);
    assert!(audit.contains("init.create_admin") && audit.contains("init.reset_admin"), "{audit}");
    assert!(b.ok(&["admin", "--offline", "audit", "verify"]).contains("VERIFIED"));
}

/// D141: with nowhere to keep the hotspot password, init still succeeds.
#[test]
fn init_without_a_place_for_the_hotspot_password() {
    let b = Sandbox::with("init-nopsk", |t| *t = t.replace("/hotspot.psk", "/missing/dir/hotspot.psk"));
    let creds = b.dir.join("creds.txt");
    let out = b.ok(&["init", "--credentials-file", creds.to_str().unwrap()]);
    assert!(out.contains("setup hotspot password not stored"), "{out}");
    let name = field(&std::fs::read_to_string(&creds).unwrap(), "username").to_string();
    assert_eq!(name.len(), 6, "a random six-character name (D83): {name}");
}

/// The installer and the packages ask the program whether remote access is on. It reads the
/// database file and changes nothing: no file is made, moved or written.
#[test]
fn the_installer_can_ask_if_remote_access_is_on() {
    let b = Sandbox::new("remote-access");
    assert_eq!(b.ok(&["remote-access"]).trim(), "off", "no database");
    assert!(!b.data().exists(), "the question made the data folder");
    b.ok(&["init", "--admin-user", "boss", "--credentials-file", b.dir.join("c.txt").to_str().unwrap()]);
    assert_eq!(b.ok(&["remote-access"]).trim(), "off", "the default");
    let db = b.data().join("tapkvm.db");
    let side = b.data().join("tapkvm.db.sha256");
    let set = |v: &str| {
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute("INSERT OR REPLACE INTO settings(key, value) VALUES ('tunnel.enabled', ?1)", [v]).unwrap();
        let _ = std::fs::remove_file(&side);
    };
    let files = || {
        let mut v: Vec<_> = std::fs::read_dir(b.data()).unwrap().flatten().map(|e| (e.file_name(), std::fs::read(e.path()).ok())).collect();
        v.sort();
        v
    };
    set("1");
    let before = files();
    assert_eq!(b.ok(&["remote-access"]).trim(), "on");
    assert!(before == files(), "the question changed the data folder");
    // A damaged database: the generation before it counts, as at a start of the server.
    std::fs::copy(&db, b.data().join("tapkvm.db.prev")).unwrap();
    let _ = std::fs::remove_file(b.data().join("tapkvm.db.prev.sha256"));
    std::fs::write(&db, "damaged").unwrap();
    assert_eq!(b.ok(&["remote-access"]).trim(), "on");
    std::fs::remove_file(b.data().join("tapkvm.db.prev")).unwrap();
    assert!(b.fails(&["remote-access"]).contains("cannot read"), "no answer is not an answer");
    std::fs::remove_file(&db).unwrap();
    b.ok(&["init", "--admin-user", "boss", "--credentials-file", b.dir.join("c2.txt").to_str().unwrap()]);
    set("0");
    assert_eq!(b.ok(&["remote-access"]).trim(), "off");
}

#[test]
fn the_small_commands() {
    let b = Sandbox::new("small");
    let hex = b.ok(&["edid"]);
    assert!(hex.trim().len() >= 256 && hex.trim().chars().all(|c| c.is_ascii_hexdigit() || c.is_whitespace()), "{hex}");
    assert_ne!(b.ok(&["edid", "--profile", "720p60"]), hex);
    assert!(b.fails(&["edid", "--profile", "4k"]).contains("profile must be"));
    let fp = b.ok(&["fingerprint"]);
    assert_eq!(fp.trim().split(':').count(), 32, "{fp}");
    assert_eq!(b.ok(&["fingerprint"]), fp, "the certificate is kept");
    assert!(!b.ok(&["name"]).trim().is_empty());
    assert!(b.ok(&["writable-paths"]).contains(&b.data().display().to_string()));
    if !is_root() {
        assert!(b.fails(&["writable-paths", "--install"]).contains("needs root"));
    }
    assert!(b.ok(&["pipeline", "--backend", "test"]).starts_with("# backend test"));
    for w in ["list", "env", "runtime"] {
        assert!(!b.ok(&["os", w]).is_empty(), "os {w}");
    }
    let show = b.run(&["os"]);
    assert!(show.status.success() || String::from_utf8_lossy(&show.stderr).contains("has no profile"));
    assert!(b.fails(&["os", "bogus"]).contains("use show, list, env or runtime"));
    assert!(b.ok(&["board", "list"]).lines().count() > 3);
    assert!(!b.ok(&["board"]).is_empty());
    assert!(!b.ok(&["board", "env"]).is_empty());
    assert!(b.fails(&["board", "bogus"]).contains("use show, list, env, set or boot-config"));
    // Audit C1: where the choice came from, for the installer and for people.
    assert!(b.ok(&["board", "env"]).contains("TAPKVM_BOARD_CHOSEN='"));
    assert!(b.ok(&["board"]).starts_with("# chosen by: "));
    assert!(b.fails(&["board", "set"]).contains("name a profile"));
    assert!(b.fails(&["board", "--id", "no/such"]).contains("no board profile"));
    let hw = b.ok(&["hardware"]);
    assert!(hw.contains("TPM: ") && hw.contains("crypto instructions") && hw.contains("recommended storage settings"), "{hw}");
    assert!(b.ok(&["hardware", "forget", "rtc"]).contains("no hardware clock was bound"));
    assert!(b.fails(&["hardware", "forget", "tpm"]).contains("cannot be forgotten alone"));
    assert!(b.fails(&["hardware", "forget"]).contains("forget what"));
}

/// D135, D140: the reset needs --yes, records itself in an exported audit
/// trail, then removes the database.
#[test]
fn factory_reset_needs_yes_and_keeps_the_audit_trail() {
    let b = Sandbox::new("reset");
    b.ok(&["init", "--credentials-file", b.dir.join("c.txt").to_str().unwrap()]);
    assert!(b.fails(&["factory-reset"]).contains("Add --yes"));
    assert!(b.data().join("tapkvm.db").exists());
    // D135: the key of the box goes too, also the copy that waits behind an own certificate.
    let fingerprint = b.ok(&["fingerprint"]);
    let tls = ["cert.pem", "key.pem", "cert.self.pem", "key.self.pem"].map(|f| b.data().join(f));
    std::fs::copy(&tls[0], &tls[2]).unwrap();
    std::fs::copy(&tls[1], &tls[3]).unwrap();
    let out = b.ok(&["factory-reset", "--yes"]);
    for f in &tls {
        assert!(!f.exists(), "{} stays", f.display());
    }
    assert!(out.contains("The certificate is new"), "{out}");
    assert_ne!(b.ok(&["fingerprint"]), fingerprint, "a reset box is another box for the apps");
    assert!(out.contains("audit trail (") && out.contains("removed from") && out.contains("tapkvm.db"), "{out}");
    assert!(!b.data().join("tapkvm.db").exists());
    let kept: Vec<String> = std::fs::read_dir(b.data())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("factory-reset-"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let trail = std::fs::read_to_string(b.data().join(&kept[0])).unwrap();
    assert!(trail.contains("system.factory_reset") && trail.contains("init.create_admin"));
    // Nothing left to reset.
    assert!(b.ok(&["factory-reset", "--yes"]).contains("removed from"));
}

/// A started server; killed (not stopped) if a test fails before stopping it.
struct Server(Option<Child>);

impl Server {
    fn start(b: &Sandbox, http: u16, log: &str) -> Self {
        let c = b.cmd(&["serve", "--no-netd", "--backend", "test", "--https-port", &b.https.to_string(), "--http-port", &http.to_string()]);
        Self::spawn(b, c, log)
    }

    fn spawn(b: &Sandbox, mut c: Command, log: &str) -> Self {
        let out = std::fs::File::create(b.dir.join(log)).unwrap();
        let err = out.try_clone().unwrap();
        let child = c.stdout(out).stderr(err).spawn().unwrap();
        let s = Self(Some(child));
        let port = b.https;
        wait_for("the HTTPS port", 60, || std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
        wait_for("the control socket", 10, || b.sock().exists());
        s
    }

    /// SIGTERM, then wait for a clean exit.
    fn stop(mut self) {
        let mut c = self.0.take().unwrap();
        assert_eq!(unsafe { libc::kill(c.id() as i32, libc::SIGTERM) }, 0);
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(st) = c.try_wait().unwrap() {
                assert!(st.success(), "exit status {st}");
                return;
            }
            assert!(Instant::now() < end, "the server did not stop after SIGTERM");
            std::thread::park_timeout(Duration::from_millis(50));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// `serve` on free ports: answers HTTPS and the setup portal, takes `admin`
/// commands over its control socket, refuses a second server and offline
/// edits of its data, and saves the database when stopped with SIGTERM.
#[test]
fn serve_starts_answers_and_saves_on_sigterm() {
    let b = Sandbox::new("serve");
    b.ok(&["init", "--admin-user", "boss", "--credentials-file", b.dir.join("c.txt").to_str().unwrap()]);
    let http = free_port();
    let srv = Server::start(&b, http, "serve.log");
    // The plain-HTTP listener: redirect to HTTPS (or the setup portal).
    let mut t = std::net::TcpStream::connect(("127.0.0.1", http)).unwrap();
    t.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    t.write_all(b"GET / HTTP/1.1\r\nHost: tapkvm.test\r\nConnection: close\r\n\r\n").unwrap();
    let mut resp = String::new();
    let _ = t.read_to_string(&mut resp);
    assert!(resp.starts_with("HTTP/1.1 "), "{resp}");
    // The command line goes to the running server.
    let st = b.ok(&["admin", "status"]);
    assert!(st.contains("server      running") && st.contains("audit chain VERIFIED"), "{st}");
    assert!(b.ok(&["admin", "pair", "boss"]).contains("pairing code for boss"));
    // Without GStreamer the server has a command too, and no picture. No calculation: it has one level.
    let ours =
        |t: &str| t.contains("\n# the server runs this now\n") || t.contains("\n# there is no picture now. This was the last command\n");
    wait_for("the video command", 60, || ours(&b.ok(&["pipeline"])));
    let t = b.ok(&["pipeline"]);
    assert!(t.starts_with("# backend test, encoder ") && t.matches("# level ").count() == 1, "{t}");
    assert!(!ours(&b.ok(&["pipeline", "--backend", "test"])), "with a backend it is a calculation");
    assert!(b.ok(&["admin", "user", "list"]).contains("boss"));
    let fw: serde_json::Value = serde_json::from_str(&b.ok(&["admin", "--json", "firewall", "status"])).unwrap();
    assert_eq!(fw["available"], false, "no root helper: {fw}");
    // Its data is not edited underneath it, and only one server runs on it.
    assert!(b.fails(&["admin", "--offline", "user", "list"]).contains("does not edit the database"));
    assert!(b.fails(&["init", "--credentials-file", b.dir.join("c2.txt").to_str().unwrap()]).contains("is running"));
    assert!(b.fails(&["factory-reset", "--yes"]).contains("Stop it first"));
    let second = b.run(&["serve", "--https-port", &free_port().to_string(), "--http-port", "0"]);
    assert!(!second.status.success());
    let e = String::from_utf8_lossy(&second.stderr);
    assert!(e.contains("another tapkvm-server is already using"), "{e}");
    srv.stop();
    let log = std::fs::read_to_string(b.dir.join("serve.log")).unwrap();
    assert!(log.contains("shutting down"), "{log}");
    assert!(!log.contains("panicked"), "{log}");
    // What happened while it ran (RAM database) was saved on the way out.
    let audit = b.ok(&["admin", "--offline", "audit", "list"]);
    assert!(audit.contains("pairing.create"), "{audit}");
    // D142: why it stopped is saved too (a reboot over SSH is this SIGTERM), and the log says the save happened.
    assert!(audit.contains("server.stop"), "{audit}");
    assert!(log.contains("saved to the system disk before stopping"), "{log}");
    assert!(b.ok(&["admin", "--offline", "audit", "verify"]).contains("VERIFIED"));
}

/// A second server with its own data folder, but the runtime folder and the root helper of the
/// first: it stops before it takes the sockets or sends its own settings to the helper.
#[test]
fn a_second_server_leaves_the_sockets_and_the_helper_alone() {
    let b = Sandbox::new("two");
    b.ok(&["init", "--admin-user", "boss", "--credentials-file", b.dir.join("c.txt").to_str().unwrap()]);
    let srv = Server::start(&b, 0, "first.log");
    let tunnel = b.dir.join("run/e2e/e2e.sock");
    wait_for("the tunnel socket", 10, || tunnel.exists());
    let netd = b.dir.join("netd2.sock");
    let seen = fake_netd(&netd);
    let other = b.dir.join("other");
    let port = free_port().to_string();
    let args = ["--data-dir", other.to_str().unwrap(), "serve", "--backend", "test", "--https-port", &port, "--http-port", "0"];
    let log = std::fs::File::create(b.dir.join("second.log")).unwrap();
    let mut second = b.cmd(&args).env("TAPKVM_NETD_SOCKET", &netd).stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(15);
    let ended = loop {
        match second.try_wait().unwrap() {
            Some(st) => break Some(st),
            None if Instant::now() > end => break None,
            None => std::thread::park_timeout(Duration::from_millis(50)),
        }
    };
    let _ = second.kill();
    let _ = second.wait();
    let text = std::fs::read_to_string(b.dir.join("second.log")).unwrap();
    assert!(ended.is_some_and(|st| !st.success()), "the second server runs:\n{text}");
    for word in ["already runs on this computer", "TAPKVM_RUNTIME_DIR", "--no-netd"] {
        assert!(text.contains(word), "{word}:\n{text}");
    }
    assert!(seen.lock().unwrap().is_empty(), "it asked the root helper: {:?}", seen.lock().unwrap());
    // The first one still answers on both sockets.
    assert!(b.ok(&["admin", "status"]).contains("server      running"));
    std::os::unix::net::UnixStream::connect(&tunnel).expect("the tunnel socket still has its listener");
    srv.stop();
    // A restart at once finds the folder free.
    Server::start(&b, 0, "again.log").stop();
}

/// Item 13: integration settings saved through the running server are there
/// after a restart, recipients once and the password still hidden.
#[test]
fn integration_settings_survive_a_restart() {
    let b = Sandbox::new("integrations");
    b.ok(&["init", "--admin-user", "boss", "--credentials-file", b.dir.join("c.txt").to_str().unwrap()]);
    let srv = Server::start(&b, free_port(), "serve.log");
    b.ok(&[
        "admin",
        "config",
        "set",
        "alerts.email_to=a@x.org, A@x.org, b@x.org",
        "ha.mqtt_host=ha.lan",
        "ha.mqtt_password=mqtt-pw-marker",
        "audit.forward.target=tls://logs.example:6514",
        "--now",
    ]);
    srv.stop();
    let srv = Server::start(&b, free_port(), "serve2.log");
    let show: serde_json::Value = serde_json::from_str(&b.ok(&["admin", "--json", "config", "show"])).unwrap();
    let mine: Vec<&serde_json::Value> = show
        .as_array()
        .unwrap()
        .iter()
        .filter(|k| {
            ["alerts.email_to", "ha.mqtt_host", "ha.mqtt_password", "audit.forward.target"].contains(&k["key"].as_str().unwrap_or(""))
        })
        .collect();
    let text = serde_json::to_string(&mine).unwrap();
    assert!(text.contains("a@x.org, b@x.org") && !text.contains("A@x.org"), "{text}");
    assert!(text.contains("ha.lan") && text.contains("tls://logs.example:6514"), "{text}");
    assert!(!text.contains("mqtt-pw-marker"), "the password is never shown: {text}");
    srv.stop();
}

/// D108: after a restore the server puts this device's accounts back when
/// asked, carries newer audit entries over, signs everyone out and says so
/// in the audit trail; a restore that was rolled back is recorded too.
#[test]
fn serve_finishes_a_restore_at_start() {
    let b = Sandbox::new("restore");
    b.ok(&["init", "--admin-user", "boss", "--credentials-file", b.dir.join("c.txt").to_str().unwrap()]);
    // A rolled-back restore: reported once.
    std::fs::write(b.data().join("restore-result.json"), r#"{"state":"rolled_back","identity":"","error":"disk full"}"#).unwrap();
    Server::start(&b, 0, "a.log").stop();
    assert!(b.data().join("restore-result.json.read").exists() && !b.data().join("restore-result.json").exists());
    let audit = b.ok(&["admin", "--offline", "audit", "list"]);
    assert!(audit.contains("backup.restore_failed") && audit.contains("disk full"), "{audit}");
    // An applied restore, keeping this device's accounts.
    std::fs::copy(b.data().join("tapkvm.db"), b.data().join("tapkvm.db.before-restore")).unwrap();
    b.ok(&["admin", "--offline", "user", "add", "later"]);
    std::fs::write(b.data().join("restore-result.json"), r#"{"state":"applied","identity":"keep"}"#).unwrap();
    Server::start(&b, 0, "b.log").stop();
    assert!(!b.data().join("tapkvm.db.before-restore").exists(), "done once");
    let audit = b.ok(&["admin", "--offline", "audit", "list", "--limit", "200"]);
    assert!(audit.contains("backup.restore_applied") && audit.contains("identity: keep"), "{audit}");
    assert!(b.ok(&["admin", "--offline", "user", "list"]).lines().all(|l| !l.contains("later")), "the accounts of this device");
    let log = std::fs::read_to_string(b.dir.join("b.log")).unwrap();
    assert!(log.contains("restore: ") && log.contains("audit entries carried over"), "{log}");
    // An old copy that can't be read: set aside once (LOG-1), not retried at every start.
    std::fs::write(b.data().join("tapkvm.db.before-restore"), "not a database").unwrap();
    Server::start(&b, 0, "c.log").stop();
    assert!(!b.data().join("tapkvm.db.before-restore").exists());
    let aside = std::fs::read_dir(b.data()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("before-restore.failed-"));
    assert!(aside, "the unreadable copy is kept aside");
    let log = std::fs::read_to_string(b.dir.join("c.log")).unwrap();
    assert!(log.contains("could not carry audit entries over"), "{log}");
}

/// A fake root helper on a Unix socket: answers every request, remembers
/// the commands, and reports one event the server must log and audit.
fn fake_netd(path: &Path) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    use std::io::BufRead;
    let l = std::os::unix::net::UnixListener::bind(path).unwrap();
    let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let s2 = seen.clone();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { break };
            let mut line = String::new();
            if std::io::BufReader::new(&c).read_line(&mut line).is_err() {
                continue;
            }
            let req: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
            let cmd = req["cmd"].as_str().unwrap_or("").to_string();
            let data = match cmd.as_str() {
                "status" => serde_json::json!({ "mode": "client", "events": [
                    { "seq": 1, "ts": 1_700_000_000_000i64, "level": "warn", "message": "wifi lost, repaired", "audit": "wifi.repair" },
                ]}),
                _ => serde_json::json!({}),
            };
            s2.lock().unwrap().push(cmd);
            let _ = c.write_all(format!("{}\n", serde_json::json!({ "ok": true, "data": data })).as_bytes());
        }
    });
    seen
}

/// Under systemd (G1): READY=1 once listening, then WATCHDOG=1 while the
/// health probe passes. With the root helper: its events are logged and its
/// automatic actions audited (D61), and the journal setting is pushed (G5).
#[test]
fn serve_under_systemd_with_a_root_helper() {
    let b = Sandbox::new("systemd");
    b.ok(&["init", "--credentials-file", b.dir.join("c.txt").to_str().unwrap()]);
    let netd = b.dir.join("netd.sock");
    let seen = fake_netd(&netd);
    // Read all the time, like systemd: a reader that stops lets the queue fill.
    let notify = std::os::unix::net::UnixDatagram::bind(b.dir.join("notify.sock")).unwrap();
    let (msg_tx, msgs) = std::sync::mpsc::channel::<String>();
    {
        let n = notify.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            while let Ok(len) = n.recv(&mut buf) {
                if msg_tx.send(String::from_utf8_lossy(&buf[..len]).into_owned()).is_err() {
                    break;
                }
            }
        });
    }
    let mut c = b.cmd(&["serve", "--backend", "test", "--https-port", &b.https.to_string(), "--http-port", "0"]);
    c.env("TAPKVM_NETD_SOCKET", &netd).env("NOTIFY_SOCKET", b.dir.join("notify.sock")).env("WATCHDOG_USEC", "400000");
    let srv = Server::spawn(&b, c, "systemd.log");
    let mut got = vec![];
    while !(got.iter().any(|m| m == "READY=1") && got.iter().any(|m| m == "WATCHDOG=1")) {
        got.push(msgs.recv_timeout(Duration::from_secs(20)).expect("a notification within 20 s"));
    }
    assert_eq!(got[0], "READY=1", "{got:?}");
    wait_for("the journal setting", 20, || seen.lock().unwrap().iter().any(|c| c == "set_journal"));
    assert!(seen.lock().unwrap().iter().any(|c| c == "status"));
    srv.stop();
    let mut stopping = false;
    while let Ok(m) = msgs.recv_timeout(Duration::from_millis(500)) {
        stopping |= m == "STOPPING=1";
    }
    assert!(stopping, "systemd is told the server is stopping");
    let audit = b.ok(&["admin", "--offline", "audit", "list"]);
    assert!(audit.contains("wifi.repair") && audit.contains("wifi lost, repaired"), "{audit}");
    assert!(b.ok(&["admin", "--offline", "logs", "--grep", "wifi lost"]).contains("netd"));
}
