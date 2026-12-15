//! The `tapkvm-client` command line against a stand-in box: adding and
//! trusting servers, the saved list, recording, update checks, GStreamer
//! playback and the errors a person sees. Each test has its own settings
//! file (`TAPKVM_CLIENT_CONFIG`), never the user's.

#[path = "../src/tests/fake_server.rs"]
mod fake_server;
#[path = "../../tapkvm-server/tests/common/program.rs"]
mod program;

use fake_server::{self as fake, Cert, Reply, Req, Server};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use tapkvm_proto::{Control, MediaKind, flags};

struct Cli {
    dir: PathBuf,
}

impl Cli {
    fn new(name: &str) -> Self {
        Cli { dir: fake::tmp(&format!("cli-{name}")) }
    }
    fn config(&self) -> PathBuf {
        self.dir.join("client.toml")
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(program::program("tapkvm-client", env!("CARGO_BIN_EXE_tapkvm-client")));
        c.args(args)
            .env("TAPKVM_CLIENT_CONFIG", self.config())
            .env("TAPKVM_UPDATE_FROM_GITHUB", "0") // tests never reach GitHub
            .env("HOME", &self.dir)
            .env_remove("TAPKVM_PASSWORD")
            .env_remove("RUST_LOG")
            .stdin(Stdio::null());
        c
    }
    fn run(&self, args: &[&str]) -> Out {
        Out(self.cmd(args).output().unwrap())
    }
    /// With `input` on standard input (not a terminal).
    fn run_with(&self, args: &[&str], input: &str) -> Out {
        let mut c = self.cmd(args);
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        Out(child.wait_with_output().unwrap())
    }
    fn saved(&self) -> String {
        std::fs::read_to_string(self.config()).unwrap_or_default()
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Out(Output);

impl Out {
    fn ok(&self) -> bool {
        self.0.status.success()
    }
    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.0.stdout).to_string()
    }
    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.0.stderr).to_string()
    }
    #[track_caller]
    fn success(&self) -> &Self {
        assert!(self.ok(), "failed:\nstdout: {}\nstderr: {}", self.stdout(), self.stderr());
        self
    }
    #[track_caller]
    fn failure(&self, says: &str) {
        assert!(!self.ok(), "should have failed:\n{}", self.stdout());
        assert!(self.stderr().contains(says), "{says:?} missing:\n{}", self.stderr());
    }
}

fn login_ok(user: &str) -> Reply {
    Reply::json(200, serde_json::json!({"token": "dev-token", "user": user, "role": "operator", "device_id": 3, "expires": 0}))
}

/// The box's sign-in and info answers; `stream` for `/api/stream`.
fn handle(r: &Req, stream: fn(&mut fake::Ws)) -> Reply {
    let b = r.json();
    match r.path.split('?').next().unwrap_or("") {
        "/api/info" => Reply::json(200, serde_json::json!({"name": "Rack DVR", "version": "1.0.14"})),
        "/api/login" if b["password"] != "pw" => Reply::json(401, serde_json::json!({"error": "wrong password"})),
        "/api/login" if b["totp"].is_null() && b["username"] == "tfa" => {
            Reply::json(401, serde_json::json!({"error": "code needed", "code": "totp_required"}))
        }
        "/api/login" if b["username"] == "tfa" && b["totp"] != "123456" => Reply::json(401, serde_json::json!({"error": "wrong code"})),
        "/api/login" => login_ok(b["username"].as_str().unwrap_or("")),
        "/api/pair" if b["code"] == "654321" => login_ok("paired"),
        "/api/pair" => Reply::json(400, serde_json::json!({"error": "bad code"})),
        "/api/client/update" if r.header("authorization") == Some("Bearer dev-token") => {
            Reply::json(200, serde_json::json!({"available": false}))
        }
        "/api/stream" => Reply::ws(stream),
        _ => Reply::json(404, serde_json::json!({"error": "not here"})),
    }
}

fn idle(ws: &mut fake::Ws) {
    fake::greet(ws, "1.0.14");
    fake::until_closed(ws);
}

fn a_box() -> Server {
    Server::start(|r| handle(r, idle))
}

#[test]
fn help_and_version() {
    let c = Cli::new("help");
    let out = c.run(&["--help"]);
    out.success();
    let gui_only = if cfg!(feature = "gui") { &["kiosk"][..] } else { &[] };
    for cmd in ["add", "trust", "servers", "forget", "discover", "play", "record", "update"].iter().chain(gui_only) {
        assert!(out.stdout().contains(cmd), "{cmd} missing:\n{}", out.stdout());
    }
    let v = c.run(&["--version"]);
    assert!(v.success().stdout().contains(env!("CARGO_PKG_VERSION")));
    c.run(&["no-such-command"]).failure("unrecognized subcommand");
}

#[test]
fn add_list_and_forget_a_server() {
    let s = a_box();
    let c = Cli::new("add");
    assert_eq!(c.run(&["servers"]).success().stdout().trim(), "no servers saved");
    let out = c.run(&["add", &s.addr, "--trust", "--user", "alice", "--password", "pw", "--device-name", "desk"]);
    assert!(out.success().stderr().contains("signed in to \"Rack DVR\" as alice"), "{}", out.stderr());
    let saved = c.saved();
    assert!(saved.contains("dev-token") && saved.contains(&s.fingerprint) && saved.contains("desk"), "{saved}");
    let list = c.run(&["servers"]);
    let line = list.success().stdout();
    assert!(line.contains("Rack DVR") && line.contains(&s.addr) && line.contains("alice") && line.contains("(default)"), "{line}");
    let fp = &s.fingerprint[..2].to_uppercase();
    assert!(line.contains(fp.as_str()), "the start of the fingerprint: {line}");
    // A wrong password is the box's answer.
    c.run(&["add", &s.addr, "--trust", "--user", "alice", "--password", "no"]).failure("wrong password");
    assert!(c.run(&["forget", "Rack DVR"]).success().stdout().contains("forgot Rack DVR"));
    c.run(&["forget", "Rack DVR"]).failure("no saved server 'Rack DVR'");
    assert!(c.run(&["servers"]).stdout().contains("no servers saved"));
}

#[test]
fn the_certificate_must_be_accepted_or_named() {
    let s = a_box();
    let c = Cli::new("fp");
    // Nobody to ask: refused, and told how to do it.
    c.run(&["add", &s.addr, "--user", "alice", "--password", "pw"]).failure("no terminal to ask");
    c.run(&["add", &s.addr, "--fingerprint", &"ab".repeat(32), "--user", "alice", "--password", "pw"]).failure("certificate mismatch");
    // The right fingerprint, as the dashboard shows it (with colons), and a pairing code.
    let pretty: Vec<String> = s.fingerprint.as_bytes().chunks(2).map(|p| String::from_utf8_lossy(p).to_uppercase()).collect();
    c.run(&["add", &s.addr, "--fingerprint", &pretty.join(":"), "--pair", "654321"]).success();
    assert!(c.saved().contains("paired"));
    c.run(&["add", &s.addr, "--trust", "--pair", "000000"]).failure("bad code");
}

#[test]
fn the_password_and_code_can_be_typed_or_come_from_the_environment() {
    let s = a_box();
    let c = Cli::new("prompt");
    let out = c.run_with(&["add", &s.addr, "--trust"], "tfa\npw\n123456\n");
    assert!(out.success().stderr().contains("Username: ") && out.stderr().contains("Authenticator code: "), "{}", out.stderr());
    assert!(c.saved().contains("username = \"tfa\""), "{}", c.saved());
    c.run_with(&["add", &s.addr, "--trust", "--user", "tfa", "--password", "pw"], "000000\n").failure("wrong code");
    let out = c.cmd(&["add", &s.addr, "--trust", "--user", "bob"]).env("TAPKVM_PASSWORD", "pw").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_changed_certificate_is_reviewed_with_trust() {
    let s = a_box();
    let c = Cli::new("trust");
    c.run(&["add", &s.addr, "--trust", "--user", "alice", "--password", "pw"]).success();
    assert!(c.run(&["trust"]).success().stdout().contains("certificate unchanged"));
    // As if the box had been reinstalled: the saved pin no longer matches.
    let old = "ab".repeat(32);
    std::fs::write(c.config(), c.saved().replace(&s.fingerprint, &old)).unwrap();
    c.run(&["trust", "Rack DVR"]).failure("no terminal to ask");
    c.run(&["trust", "--fingerprint", &"cd".repeat(32)]).failure("certificate mismatch");
    assert!(c.saved().contains(&old), "nothing changed");
    let out = c.run(&["trust", "--yes"]);
    assert!(out.success().stderr().contains("is now trusted for Rack DVR"), "{}", out.stderr());
    assert!(c.saved().contains(&s.fingerprint));
    c.run(&["trust", "elsewhere"]).failure("no saved server 'elsewhere'");
}

fn media(ws: &mut fake::Ws) {
    fake::greet(ws, "1.0.14");
    fake::frame(ws, MediaKind::Video, flags::KEYFRAME, 1, 0, b"AAAA");
    fake::frame(ws, MediaKind::Audio, 0, 1, 0, &[0xfc, 1]);
    fake::until_closed(ws);
}

fn added(name: &str, s: &Server) -> Cli {
    let c = Cli::new(name);
    c.run(&["add", &s.addr, "--trust", "--user", "alice", "--password", "pw"]).success();
    // The plain-link offer is not needed here.
    std::fs::write(c.config(), c.saved() + "\n[servers.profile]\nallow_unencrypted_video = false\n").unwrap();
    c
}

#[test]
fn record_writes_files_and_a_summary() {
    let s = Server::start(|r| handle(r, media));
    let c = added("record", &s);
    let v = c.dir.join("out.h264");
    let out = c.run(&["record", "--duration", "1", "--summary-json", "--quiet", "--video", v.to_str().unwrap()]);
    let sum: serde_json::Value = serde_json::from_str(&out.success().stdout()).unwrap();
    assert_eq!((sum["connected"].as_bool(), sum["video_frames"].as_u64(), sum["audio_packets"].as_u64()), (Some(true), Some(1), Some(1)));
    assert_eq!(std::fs::read(&v).unwrap(), b"AAAA");
    let out = c.run(&["record", "Rack DVR", "--duration", "1"]);
    assert!(out.success().stderr().contains("1 video frames (1 keyframes"), "{}", out.stderr());
    // The box refuses: the reason, and a failed exit.
    let refuse = Server::start(|r| {
        handle(r, |ws| {
            fake::send(ws, &Control::Hello { protocol: 1, server_name: "box".into(), server_version: "1".into() });
            fake::recv(ws);
            fake::send(ws, &Control::AuthError { reason: "device revoked".into() });
            fake::until_closed(ws);
        })
    });
    let c = added("record-refused", &refuse);
    c.run(&["record", "--duration", "5"]).failure("sign-in rejected: device revoked");
}

#[test]
fn update_check_and_server_choice() {
    let s = a_box();
    let c = added("update", &s);
    let out = c.run(&["update", "--check"]);
    assert!(out.success().stdout().contains("is up to date"), "{}", out.stdout());
    c.run(&["update", "nowhere"]).failure("no saved server 'nowhere'");
    let empty = Cli::new("update-empty");
    empty.run(&["update"]).failure("no servers saved");
    empty.run(&["record"]).failure("no servers saved");
    empty.run(&["play", "--backend", "gst"]).failure("no servers saved");
}

/// A stand-in `gst-launch-1.0` that takes `bytes` of video, then reports its
/// window closed (D133); sound is swallowed.
#[cfg(unix)]
fn fake_gst(dir: &Path, bytes: usize) -> String {
    use std::os::unix::fs::PermissionsExt;
    let d = dir.display();
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *oggdemux*) cat > /dev/null ;;\n  *) head -c {bytes} > {d}/video; echo 'Output window was closed' >&2 ;;\nesac\n"
    );
    let p = dir.join("gst-launch");
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

#[cfg(unix)]
#[test]
fn play_through_gstreamer_until_the_window_is_closed() {
    let s = Server::start(|r| handle(r, media));
    let c = added("play", &s);
    let gst = fake_gst(&c.dir, 4);
    let out = c.run(&["play", "--backend", "gst", "--gst-launch", &gst, "--video-sink", "fakesink"]);
    assert!(out.success().stderr().contains("the player window was closed: quitting"), "{}", out.stderr());
    assert_eq!(std::fs::read(c.dir.join("video")).unwrap(), b"AAAA");
    c.run(&["play", "--backend", "vlc"]).failure("unknown backend 'vlc'");
    // A changed certificate is asked about; with nobody to ask, refused.
    std::fs::write(c.config(), c.saved().replace(&s.fingerprint, &"ab".repeat(32))).unwrap();
    c.run(&["play", "--backend", "gst", "--gst-launch", &gst]).failure("no terminal to ask");
}

#[test]
fn several_servers_need_a_name() {
    let a = a_box();
    let b = Server::start_with(Cert::new(), |r| handle(r, idle));
    let c = Cli::new("several");
    c.run(&["add", &a.addr, "--trust", "--user", "alice", "--password", "pw"]).success();
    c.run(&["add", &b.addr, "--trust", "--user", "alice", "--password", "pw"]).success();
    // Both are called "Rack DVR" by their boxes: the second is told apart by its address.
    let list = c.run(&["servers"]).success().stdout();
    assert_eq!(list.lines().count(), 2, "{list}");
    assert!(list.contains(&format!("Rack DVR ({})", b.addr)), "{list}");
    std::fs::write(c.config(), c.saved().replace("default = ", "# default = ")).unwrap();
    c.run(&["update"]).failure("several servers saved");
}

#[test]
fn discover_and_kiosk_arguments() {
    let c = Cli::new("discover");
    // Whatever is on this network: it finishes and says what it found.
    let out = c.run(&["discover", "--seconds", "1"]);
    assert!(out.ok(), "{}", out.stderr());
    if cfg!(feature = "gui") {
        c.run(&["kiosk", "install"]).failure("enable, disable, status or run");
        c.run(&["kiosk", "enable", "a;b"]).failure("not a server name");
    }
}

#[test]
fn a_damaged_settings_file_is_named_not_overwritten() {
    let c = Cli::new("damaged");
    std::fs::write(c.config(), "servers = [ not toml").unwrap();
    c.run(&["servers"]).failure(&c.config().display().to_string());
    assert_eq!(c.saved(), "servers = [ not toml", "left as it was");
    // A folder where the file should be: the error says where.
    std::fs::remove_file(c.config()).unwrap();
    std::fs::create_dir(c.config()).unwrap();
    c.run(&["servers"]).failure(&c.config().display().to_string());
}
