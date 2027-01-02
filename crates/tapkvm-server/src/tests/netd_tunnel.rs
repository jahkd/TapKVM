//! cloudflared in the root helper (D159), against a scripted machine: GitHub's
//! answers, the downloads, systemctl and the tunnel's log are the script's.

use super::*;
use crate::netd_tools::host::script::{Script, get, machine, put};
use std::sync::Arc;

const ASSET: &str = "cloudflared-linux-amd64";

fn sha(b: &[u8]) -> String {
    hex(&sha2::Sha256::digest(b))
}

/// GitHub's answer for a release whose `ASSET` is `bin`; `notes` overrides the release notes' checksum.
fn release(version: &str, bin: &[u8], notes: Option<&str>) -> Value {
    let s = sha(bin);
    json!({
        "tag_name": version,
        "body": format!("SHA256 Checksums:\n```\ncloudflared-linux-arm64: {}\n{ASSET}: {}\n```\n", "ab".repeat(32), notes.unwrap_or(&s)),
        "assets": [
            { "name": "cloudflared-linux-arm64", "browser_download_url": format!("{DOWNLOADS}{version}/cloudflared-linux-arm64"), "digest": format!("sha256:{}", "ab".repeat(32)) },
            { "name": ASSET, "browser_download_url": format!("{DOWNLOADS}{version}/{ASSET}"), "digest": format!("sha256:{s}") },
        ]
    })
}

/// A "binary" whose --version the script answers from its contents.
fn bin(version: &str) -> Vec<u8> {
    format!("cloudflared version {version} (built 2026-12-17)").into_bytes()
}

#[test]
fn every_cpu_gets_its_own_build() {
    assert_eq!(asset_for("x86_64-unknown-linux-musl"), Some("cloudflared-linux-amd64"));
    assert_eq!(asset_for("aarch64-unknown-linux-musl"), Some("cloudflared-linux-arm64"));
    assert_eq!(asset_for("armv7-unknown-linux-musleabihf"), Some("cloudflared-linux-armhf"));
    assert_eq!(asset_for("riscv64gc-unknown-linux-musl"), None);
}

/// Taken only from Cloudflare's release URL, with GitHub's digest and the notes' checksum the same.
#[test]
fn a_release_file_is_taken_only_when_its_checksums_agree() {
    let b = bin("2026.12.2");
    let p = pick(&release("2026.12.2", &b, None), ASSET).unwrap();
    assert_eq!((p.version.as_str(), p.sha256.clone()), ("2026.12.2", sha(&b)));
    assert_eq!(p.url, format!("{DOWNLOADS}2026.12.2/{ASSET}"));
    let other = "cd".repeat(32);
    assert!(pick(&release("2026.12.2", &b, Some(&other)), ASSET).unwrap_err().contains("differ"));
    assert!(pick(&release("2026.12.2", &b, Some("")), ASSET).unwrap_err().contains("no checksum"));
    let mut r = release("2026.12.2", &b, None);
    r["assets"][1]["browser_download_url"] = json!("https://evil.example/cloudflared");
    assert!(pick(&r, ASSET).unwrap_err().contains("not downloaded from Cloudflare"));
    let mut r = release("2026.12.2", &b, None);
    r["assets"][1]["digest"] = json!(null);
    assert!(pick(&r, ASSET).unwrap_err().contains("no checksum"));
    for tag in ["", "v2026.12.2", "2026.12.2; rm -rf /", "../x"] {
        let mut r = release("2026.12.2", &b, None);
        r["tag_name"] = json!(tag);
        assert!(pick(&r, ASSET).unwrap_err().contains("not a cloudflared version"), "{tag:?}");
    }
    assert!(pick(&release("2026.12.2", &b, None), "cloudflared-linux-arm").unwrap_err().contains("has no"));
}

#[test]
fn tokens_are_checked_and_never_printed() {
    use base64::Engine;
    let t = base64::engine::general_purpose::STANDARD
        .encode(r#"{"a":"0123456789abcdef","t":"5c1a2b3c-0000-4000-8000-1234567890ab","s":"c2VjcmV0c2VjcmV0c2VjcmV0"}"#);
    assert_eq!(valid_token(&t), Ok(()));
    assert_eq!(valid_token(t.trim_end_matches('=')), Ok(()));
    let missing =
        base64::engine::general_purpose::STANDARD.encode(r#"{"a":"0123456789abcdef","t":"5c1a2b3c-0000-4000-8000-1234567890ab"}"#);
    for bad in ["", "short", &missing, &format!("{t} --url http://192.168.1.1"), &"A".repeat(5000), "cloudflared service install eyJhIjoi"]
    {
        assert!(valid_token(bad).is_err(), "{bad:.40}");
    }
    assert_eq!(format!("{:?}", Token(t.clone())), "[hidden]");
    assert!(!format!("{:?}", crate::netctl::NetdRequest::Tunnel { action: "on".into(), token: Some(Token(t.clone())) }).contains(&t));
}

#[test]
fn versions_and_connections_are_read_from_cloudflared() {
    assert_eq!(version_of("cloudflared version 2026.12.2 (built 2026-12-17-17:19 UTC)").as_deref(), Some("2026.12.2"));
    assert_eq!(version_of("something else"), None);
    assert_eq!(version_of("cloudflared version $(reboot)"), None);
    assert_eq!(connected("INF Starting tunnel\nINF Registered tunnel connection connIndex=0 location=fra08 protocol=quic\n"), Some(true));
    assert_eq!(connected("ERR Provided Tunnel token is not valid.\n"), None);
    let retry = "INF Retrying connection in up to 2s connIndex=0 event=0 ip=198.41.192.7\n";
    assert_eq!(connected(&format!("{START}{retry}")), Some(false));
    assert_eq!(connected(retry), None, "the start of this log is gone: the other connections can be good");
}

/// Answers `<root>/…/cloudflared --version` from the file's contents (a missing
/// file fails, as a missing program would); everything else goes to the script.
/// The program must be started through `setpriv` as the tunnel's user with no
/// privileges (1.2.0 audit): a start as root fails and is counted.
struct Machine {
    root: std::path::PathBuf,
    script: Arc<Script>,
    /// How often the program was started for its version (slow on a Pi Zero W: about 10 s).
    versions: Arc<std::sync::atomic::AtomicUsize>,
}

/// How often cloudflared was started as root (must stay 0).
static AS_ROOT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl crate::netd::nm::CommandRunner for Machine {
    fn run<'a>(&'a self, prog: &'a str, args: &'a [&'a str], t: u64) -> futures_util::future::BoxFuture<'a, anyhow::Result<String>> {
        let root = self.root.to_string_lossy().into_owned();
        if prog.starts_with(&root) && args == ["--version"] {
            AS_ROOT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Box::pin(async move { Err(anyhow::anyhow!("cloudflared started as root")) });
        }
        if prog == "setpriv"
            && let Some(i) = args.iter().position(|a| *a == "--")
            && args[..i] == UNPRIVILEGED
            && args.len() == i + 3
            && args[i + 1].starts_with(&root)
            && args[i + 2] == "--version"
        {
            self.versions.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let r = std::fs::read_to_string(args[i + 1]).map_err(|e| anyhow::anyhow!("{}: {e}", args[i + 1]));
            return Box::pin(async move { r });
        }
        self.script.run(prog, args, t)
    }
}

/// 1.2.0 audit: the helper never starts a downloaded cloudflared as root, not
/// even to read its version: it runs as `tapkvm-tunnel` with no privileges.
#[tokio::test]
async fn cloudflared_never_runs_as_root() {
    let (old, new) = (bin("2026.11.1"), bin("2026.12.2"));
    let (f, _s, root) = machine_for("tunnel-unprivileged", release("2026.12.2", &new, None), new.clone(), true, true);
    put(&root, BIN, &String::from_utf8(old).unwrap());
    put(&root, TOKEN, "t");
    let before = AS_ROOT.load(std::sync::atomic::Ordering::SeqCst);
    let r = crate::netd_tools::host::with(f.clone(), update(true)).await.unwrap();
    assert_eq!(r["message"], "cloudflared 2026.12.2 installed (was 2026.11.1)");
    let s = crate::netd_tools::host::with(f, status()).await.unwrap();
    assert_eq!(s["version"], "2026.12.2");
    assert_eq!(AS_ROOT.load(std::sync::atomic::Ordering::SeqCst), before, "started as root");
    for want in ["--reuid=tapkvm-tunnel", "--regid=tapkvm-tunnel", "--clear-groups", "--no-new-privs", "--bounding-set=-all"] {
        assert!(UNPRIVILEGED.contains(&want), "{want}");
    }
}

/// 1.2.0 audit: an older release (GitHub's answer can be wrong or replayed)
/// never replaces a newer cloudflared.
#[tokio::test]
async fn an_older_cloudflared_is_never_installed() {
    let (cur, old) = (bin("2026.12.10"), bin("2026.12.2"));
    let (f, s, root) = machine_for("tunnel-older", release("2026.12.2", &old, None), old.clone(), true, true);
    put(&root, BIN, &String::from_utf8(cur.clone()).unwrap());
    put(&root, TOKEN, "t");
    let r = crate::netd_tools::host::with(f, update(true)).await.unwrap();
    assert!(r["message"].as_str().unwrap().contains("is newer than"), "{r}");
    assert_eq!(installed(&root).as_bytes(), cur.as_slice());
    assert_eq!(s.calls().iter().filter(|c| c.starts_with("curl")).count(), 1, "only GitHub's answer");
    assert!(newer("2026.12.10", "2026.12.2") && newer("2027.1.0", "2026.12.10") && !newer("2026.12.2", "2026.12.2"));
    assert!(!newer("2026.9.0", "2026.12.2"));
}

/// systemd's name for the run of the unit that the scripted machine has.
const RUN: &str = "0123456789abcdef0123456789abcdef\n";

/// A machine where GitHub serves `release` and the download is `served`; the tunnel
/// is running when `running`, and its log shows a connection when `connects`.
fn machine_for(
    name: &str,
    release: Value,
    served: Vec<u8>,
    running: bool,
    connects: bool,
) -> (crate::netd_tools::host::Fake, Arc<Script>, std::path::PathBuf) {
    let rel = release.to_string();
    let s = Script::new()
        .on_fn("curl", move |a| {
            let out = a.iter().position(|x| *x == "-o").map(|i| a[i + 1]).unwrap();
            let url = *a.last().unwrap();
            let body: Vec<u8> = if url == LATEST { rel.clone().into_bytes() } else { served.clone() };
            std::fs::write(out, body).map(|_| String::new()).map_err(|e| e.to_string())
        })
        .on("systemctl is-active", if running { Ok("") } else { Err("inactive") })
        .on("journalctl", if connects { Ok("INF Registered tunnel connection connIndex=0\n") } else { Ok("ERR failed to dial\n") })
        .on("getent passwd", Err("no such user"))
        .on("useradd", Ok(""))
        .on("chown", Ok(""))
        .on("systemctl show -p InvocationID", Ok(RUN))
        .on("systemctl show -p ActiveState", Ok("inactive\n"))
        .on("systemctl", Ok(""));
    let (mut f, s, root) = machine(name, s);
    f.runner = Arc::new(Machine { root: root.clone(), script: s.clone(), versions: Arc::default() });
    (f, s, root)
}

/// The status of the admin page asks for the version each time it shows. cloudflared
/// takes about 10 s to answer on a Pi Zero W, so the helper keeps the answer until the
/// program file changes (an install or an update).
#[tokio::test]
async fn the_status_reads_the_version_once_per_program() {
    let cur = bin("2026.12.2");
    let (mut f, _s, root) = machine_for("tunnel-status-version", release("2026.12.2", &cur, None), cur.clone(), true, true);
    let versions: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
    let script = machine_for("tunnel-status-version-2", release("2026.12.2", &cur, None), cur.clone(), true, true).1;
    f.runner = Arc::new(Machine { root: root.clone(), script, versions: versions.clone() });
    put(&root, BIN, &String::from_utf8(cur).unwrap());
    let read = || versions.load(std::sync::atomic::Ordering::SeqCst);
    let a = crate::netd_tools::host::with(f.clone(), status()).await.unwrap();
    let b = crate::netd_tools::host::with(f.clone(), status()).await.unwrap();
    assert_eq!((a["version"].as_str(), b["version"].as_str()), (Some("2026.12.2"), Some("2026.12.2")));
    assert_eq!(read(), 1, "the second status uses the kept version");
    assert_eq!(b["connected"], true);
    // An update replaces the program: its version is read again.
    put(&root, BIN, &String::from_utf8(bin("2026.12.10")).unwrap());
    let c = crate::netd_tools::host::with(f, status()).await.unwrap();
    assert_eq!(c["version"].as_str(), Some("2026.12.10"));
    assert_eq!(read(), 2);
}

fn installed(root: &std::path::Path) -> String {
    get(root, BIN)
}

/// First time: the newest release for this CPU is downloaded, checked and installed.
#[tokio::test]
async fn cloudflared_is_installed_from_the_latest_release() {
    let new = bin("2026.12.2");
    let (f, s, root) = machine_for("tunnel-install", release("2026.12.2", &new, None), new.clone(), false, true);
    let r = crate::netd_tools::host::with(f, update(false)).await.unwrap();
    assert_eq!(r["message"], "cloudflared 2026.12.2 installed (was none)");
    assert_eq!(installed(&root).as_bytes(), new.as_slice());
    assert!(s.ran("curl -fsSL --proto =https --proto-redir =https --tlsv1.2"));
    assert!(!s.ran("systemctl restart"), "nothing to restart: the tunnel is off");
}

/// Up to date: nothing downloaded but GitHub's answer.
#[tokio::test]
async fn an_up_to_date_cloudflared_is_left_alone() {
    let cur = bin("2026.12.2");
    let (f, s, root) = machine_for("tunnel-current", release("2026.12.2", &cur, None), cur.clone(), true, true);
    put(&root, BIN, &String::from_utf8(cur).unwrap());
    put(&root, TOKEN, "t");
    let r = crate::netd_tools::host::with(f, update(true)).await.unwrap();
    assert!(r["message"].as_str().unwrap().contains("is the newest release"), "{r}");
    assert_eq!(s.calls().iter().filter(|c| c.starts_with("curl")).count(), 1);
}

/// The daily job does nothing where remote access was never turned on.
#[tokio::test]
async fn the_job_skips_a_box_without_remote_access() {
    let new = bin("2026.12.2");
    let (f, s, _root) = machine_for("tunnel-off", release("2026.12.2", &new, None), new, false, true);
    let r = crate::netd_tools::host::with(f, update(true)).await.unwrap();
    assert!(r["message"].as_str().unwrap().contains("remote access is off"));
    assert!(!s.ran("curl"));
}

/// A download that does not match its checksum is not installed; the old binary stays.
#[tokio::test]
async fn a_download_with_another_checksum_is_refused() {
    let (old, new) = (bin("2026.11.1"), bin("2026.12.2"));
    let (f, _s, root) = machine_for("tunnel-badsum", release("2026.12.2", &new, None), b"tampered".to_vec(), true, true);
    put(&root, BIN, &String::from_utf8(old.clone()).unwrap());
    put(&root, TOKEN, "t");
    let e = crate::netd_tools::host::with(f, update(true)).await.unwrap_err().to_string();
    assert!(e.contains("does not match its checksum"), "{e}");
    assert_eq!(installed(&root).as_bytes(), old.as_slice());
}

/// The running tunnel gets the new binary; when it does not connect within the
/// wait, the previous binary is put back and the error says so.
#[tokio::test]
async fn an_update_that_does_not_connect_is_rolled_back() {
    let (old, new) = (bin("2026.11.1"), bin("2026.12.2"));
    let (f, s, root) = machine_for("tunnel-rollback", release("2026.12.2", &new, None), new.clone(), true, false);
    put(&root, BIN, &String::from_utf8(old.clone()).unwrap());
    put(&root, TOKEN, "t");
    let e = crate::netd_tools::host::with(f, update(true)).await.unwrap_err().to_string();
    assert!(e.contains("did not connect") && e.contains("2026.11.1 is back"), "{e}");
    assert_eq!(installed(&root).as_bytes(), old.as_slice());
    assert_eq!(s.calls().iter().filter(|c| c.starts_with("systemctl restart tapkvm-tunnel")).count(), 2);
    // And one that connects stays.
    let (f, _s, root) = machine_for("tunnel-update-ok", release("2026.12.2", &new, None), new.clone(), true, true);
    put(&root, BIN, &String::from_utf8(old).unwrap());
    put(&root, TOKEN, "t");
    let r = crate::netd_tools::host::with(f, update(true)).await.unwrap();
    assert_eq!(r["message"], "cloudflared 2026.12.2 installed (was 2026.11.1)");
    assert_eq!(installed(&root).as_bytes(), new.as_slice());
}

/// On: the user, the token (0640), resolv.conf, cloudflared, the unit, started; the
/// token appears in no command line. Off: the unit, token and resolv.conf are gone.
#[tokio::test]
async fn on_and_off() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    let t = base64::engine::general_purpose::STANDARD
        .encode(r#"{"a":"0123456789abcdef","t":"5c1a2b3c-0000-4000-8000-1234567890ab","s":"c2VjcmV0c2VjcmV0c2VjcmV0"}"#);
    let new = bin("2026.12.2");
    let (f, s, root) = machine_for("tunnel-on", release("2026.12.2", &new, None), new.clone(), true, true);
    let r = crate::netd_tools::host::with(f.clone(), on(&Token(t.clone()))).await.unwrap();
    assert_eq!(r["connected"], true, "{r}");
    assert_eq!(get(&root, TOKEN), format!("{t}\n"));
    let mode = |p: &str| std::fs::metadata(root.join(p.trim_start_matches('/'))).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(DIR), mode(TOKEN), mode(RESOLV)), (0o750, 0o640, 0o644));
    assert!(get(&root, RESOLV).contains("nameserver 1.1.1.1"));
    assert_eq!(get(&root, UNIT_FILE), UNIT_TEXT);
    assert_eq!(installed(&root).as_bytes(), new.as_slice());
    for want in [
        "useradd --system",
        "chown root:tapkvm-tunnel",
        "systemctl daemon-reload",
        "systemctl enable tapkvm-tunnel.service",
        "systemctl restart tapkvm-tunnel.service",
    ] {
        assert!(s.ran(want), "{want}: {:?}", s.calls());
    }
    assert!(!s.calls().iter().any(|c| c.contains(&t)), "the token is never on a command line");
    assert!(
        crate::netd_tools::host::with(f.clone(), on(&Token("not a token".into())))
            .await
            .unwrap_err()
            .to_string()
            .contains("not a tunnel token")
    );
    crate::netd_tools::host::with(f, off()).await.unwrap();
    for gone in [UNIT_FILE, TOKEN, RESOLV] {
        assert!(!root.join(gone.trim_start_matches('/')).exists(), "{gone}");
    }
    assert!(s.ran("systemctl stop tapkvm-tunnel.service") && s.ran("systemctl disable tapkvm-tunnel.service"));
    assert_eq!(installed(&root).as_bytes(), new.as_slice(), "cloudflared stays for next time");
}

/// The status while the tunnel runs and its log since the start is `run`.
async fn status_of(name: &str, run: String) -> Value {
    let tail: Vec<String> = run.lines().map(String::from).collect();
    let tail = tail[tail.len().saturating_sub(40)..].join("\n");
    let s = Script::new()
        .on("systemctl show -p InvocationID", Ok(RUN))
        .on("systemctl", Ok(""))
        .on("journalctl _SYSTEMD_INVOCATION_ID=0123456789abcdef0123456789abcdef ", Ok(&run))
        .on("journalctl -u", Ok(&tail));
    let (f, _s, _root) = machine(name, s);
    crate::netd_tools::host::with(f, status()).await.unwrap()
}

/// The line that cloudflared logs at its start.
const START: &str = "INF Starting tunnel tunnelID=5c1a2b3c-0000-4000-8000-1234567890ab\n";
const UP: &str = "INF Registered tunnel connection connIndex=0 connection=1 event=0 ip=198.41.192.7 location=fra08 protocol=quic\n";

/// The last event of each connection counts, not one old line: a tunnel that lost its
/// connections is not connected.
#[tokio::test]
async fn a_lost_connection_is_not_connected() {
    let lost = "ERR Serve tunnel error error=\"timeout: no recent network activity\" connIndex=0 event=0 ip=198.41.192.7\nINF Retrying connection in up to 1s connIndex=0 event=0 ip=198.41.192.7\n";
    let r = status_of("tunnel-lost", format!("{START}{UP}{lost}")).await;
    assert_eq!((r["running"].clone(), r["connected"].clone()), (json!(true), json!(false)), "{r}");
    let r = status_of("tunnel-back", format!("{UP}{lost}{UP}")).await;
    assert_eq!(r["connected"], true, "registered again: {r}");
    // One of the connections is enough.
    let second = UP.replace("connIndex=0", "connIndex=1");
    let r = status_of("tunnel-one-of-two", format!("{UP}{second}{lost}")).await;
    assert_eq!(r["connected"], true, "{r}");
    let r = status_of("tunnel-unregistered", format!("{START}{UP}INF Unregistered tunnel connection connIndex=0 event=0\n")).await;
    assert_eq!(r["connected"], false, "{r}");
}

/// Other log lines after the registration do not make the tunnel look disconnected.
/// When the log has no such event any more, the status makes no claim.
#[tokio::test]
async fn a_long_log_does_not_hide_the_connection() {
    let other = "ERR Request failed error=\"stream canceled by remote\" connIndex=0 event=1 type=http\n".repeat(50);
    let r = status_of("tunnel-long-log", format!("{UP}{other}")).await;
    assert_eq!(r["connected"], true, "{r}");
    let r = status_of("tunnel-no-event", other).await;
    assert_eq!((r["running"].clone(), r["connected"].clone()), (json!(true), Value::Null), "{r}");
}

/// A machine where cloudflared is in the state `state` after systemd was asked to stop it.
fn machine_stopping(name: &str, state: &str) -> (crate::netd_tools::host::Fake, Arc<Script>, std::path::PathBuf) {
    let s = Script::new()
        .on("systemctl stop", if state == "inactive" { Ok("") } else { Err("timed out") })
        .on("systemctl show -p ActiveState", Ok(state))
        .on("systemctl is-active", if state == "active" { Ok("") } else { Err(state) })
        .on("systemctl", Ok(""));
    let (f, s, root) = machine(name, s);
    put(&root, TOKEN, "t");
    put(&root, UNIT_FILE, UNIT_TEXT);
    (f, s, root)
}

/// Off only when cloudflared stopped (D175): a stop that failed or that is not complete is
/// an error, and the token and the enabled unit stay.
#[tokio::test]
async fn off_is_an_error_while_cloudflared_still_runs() {
    for state in ["active", "deactivating", "activating"] {
        let (f, s, root) = machine_stopping(&format!("tunnel-still-{state}"), state);
        let e = crate::netd_tools::host::with(f, off()).await.expect_err(state).to_string();
        assert!(e.contains("cloudflared did not stop"), "{e}");
        assert_eq!(get(&root, TOKEN), "t", "{state}");
        assert_eq!(get(&root, UNIT_FILE), UNIT_TEXT, "{state}");
        // Still enabled: the tunnel starts again with the server, as the answer says.
        assert!(!s.ran("systemctl disable"), "{state}: {:?}", s.calls());
    }
}

/// The answer says that the token is deleted only when it is. No tunnel at all is not an error.
#[tokio::test]
async fn off_is_an_error_when_the_token_stays() {
    let (f, _s, root) = machine_stopping("tunnel-token-stays", "inactive");
    // A file in place of the folder: its removal as a folder fails, also for root.
    std::fs::remove_dir_all(root.join(DIR.trim_start_matches('/'))).unwrap();
    put(&root, DIR, "x");
    let e = crate::netd_tools::host::with(f, off()).await.unwrap_err().to_string();
    assert!(e.contains("could not be deleted"), "{e}");
    let (f, _s, root) = machine_stopping("tunnel-off-twice", "inactive");
    put(&root, &format!("{DIR}/token.new"), "t");
    crate::netd_tools::host::with(f.clone(), off()).await.unwrap();
    assert!(!root.join(DIR.trim_start_matches('/')).exists(), "a token that was half written goes too");
    crate::netd_tools::host::with(f, off()).await.unwrap();
}

/// The factory reset: the tunnel stops, and its unit and token go. A device without a tunnel
/// is left alone, and a tunnel that does not stop is an error.
#[tokio::test]
async fn a_factory_reset_removes_the_tunnel() {
    let (f, s, root) = machine_stopping("tunnel-remove", "inactive");
    let said = crate::netd_tools::host::with(f.clone(), remove()).await.unwrap().expect("a line");
    assert!(said.contains("token is deleted") && said.contains("in Cloudflare too"), "{said}");
    assert!(s.ran("systemctl stop tapkvm-tunnel.service") && s.ran("systemctl disable tapkvm-tunnel.service"));
    for gone in [DIR, UNIT_FILE] {
        assert!(!root.join(gone.trim_start_matches('/')).exists(), "{gone}");
    }
    let before = s.calls().len();
    assert_eq!(crate::netd_tools::host::with(f, remove()).await.unwrap(), None);
    assert_eq!(s.calls().len(), before, "nothing to stop");
    let (f, _s, root) = machine_stopping("tunnel-remove-runs", "active");
    assert!(crate::netd_tools::host::with(f, remove()).await.is_err());
    assert_eq!(get(&root, TOKEN), "t");
    assert_eq!(remove().await.unwrap(), None, "outside a test machine nothing happens");
}

/// In a cut log, one connection that fails for days does not say that the others are lost.
/// The log is cut by the limit of lines, or by the journal, which drops its oldest lines.
#[tokio::test]
async fn a_cut_log_makes_no_claim_that_the_tunnel_is_lost() {
    let retry = |conn: u8| format!("INF Retrying connection in up to 1m4s connIndex={conn}\n");
    let r = status_of("tunnel-rotated-log", retry(3).repeat(5)).await;
    assert_eq!((r["running"].clone(), r["connected"].clone()), (json!(true), Value::Null), "{r}");
    let r = status_of("tunnel-rotated-log-3", [retry(1), retry(2), retry(3)].concat()).await;
    assert_eq!(r["connected"], Value::Null, "connection 0 can be good: {r}");
    let r = status_of("tunnel-cut-log", "INF Retrying connection in up to 1m4s connIndex=3\n".repeat(RUN_LINES)).await;
    assert_eq!(r["connected"], Value::Null, "{r}");
}

/// A full loss shows also in a cut log: the last event of all four connections is a loss.
#[tokio::test]
async fn a_cut_log_still_shows_that_every_connection_is_lost() {
    let noise = "ERR Request failed error=\"stream canceled by remote\" connIndex=0 event=1 type=http\n".repeat(RUN_LINES - 4);
    let lost: String = (0..4).map(|c| format!("INF Retrying connection in up to 1m4s connIndex={c}\n")).collect();
    let r = status_of("tunnel-cut-lost", format!("{noise}{lost}")).await;
    assert_eq!((r["running"].clone(), r["connected"].clone()), (json!(true), json!(false)), "{r}");
    // One of the four is back.
    let r = status_of("tunnel-cut-back", format!("{noise}{lost}{UP}")).await;
    assert_eq!(r["connected"], true, "{r}");
}

/// A first "on" that cannot install cloudflared leaves no token on the disk.
#[tokio::test]
async fn an_on_that_fails_leaves_no_token() {
    use base64::Engine;
    let t = base64::engine::general_purpose::STANDARD
        .encode(r#"{"a":"0123456789abcdef","t":"5c1a2b3c-0000-4000-8000-1234567890ab","s":"c2VjcmV0c2VjcmV0c2VjcmV0"}"#);
    let new = bin("2026.12.2");
    let (f, _s, root) = machine_for("tunnel-on-fails", release("2026.12.2", &new, None), b"tampered".to_vec(), false, true);
    let e = crate::netd_tools::host::with(f, on(&Token(t))).await.unwrap_err().to_string();
    assert!(e.contains("does not match its checksum"), "{e}");
    assert!(!root.join(TOKEN.trim_start_matches('/')).exists());
}

/// Two requests at once (the admin page's button clicked again while the first
/// download ran, 1.0.18 on the Pi Zero W): both used one work folder, each
/// deleted it under the other, and both failed with "No such file or directory
/// (os error 2)". They now run one after the other: the first installs, the
/// second finds it current.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_installs_at_once_do_not_break_each_other() {
    let new = bin("2026.12.2");
    let rel = release("2026.12.2", &new, None).to_string();
    let served = new.clone();
    let s = Script::new()
        .on_fn("curl", move |a| {
            let out = a.iter().position(|x| *x == "-o").map(|i| a[i + 1]).unwrap();
            let url = *a.last().unwrap();
            let body: Vec<u8> = if url == LATEST {
                rel.clone().into_bytes()
            } else {
                // A download that takes a while, as on the Pi's Wi-Fi.
                std::thread::sleep(std::time::Duration::from_millis(400));
                served.clone()
            };
            std::fs::write(out, body).map(|_| String::new()).map_err(|e| e.to_string())
        })
        .on("systemctl is-active", Err("inactive"))
        .on("journalctl", Ok(""))
        .on("systemctl", Ok(""));
    let (mut f, s, root) = machine("tunnel-twice", s);
    f.runner = Arc::new(Machine { root: root.clone(), script: s.clone(), versions: Arc::default() });
    let a = tokio::spawn(crate::netd_tools::host::with(f.clone(), update(false)));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let b = tokio::spawn(crate::netd_tools::host::with(f, update(false)));
    let (a, b) = (a.await.unwrap(), b.await.unwrap());
    assert!(a.is_ok(), "first: {a:?}");
    assert!(b.is_ok(), "second: {b:?}");
    assert_eq!(installed(&root).as_bytes(), new.as_slice());
    let msgs = [a.unwrap()["message"].as_str().unwrap().to_string(), b.unwrap()["message"].as_str().unwrap().to_string()];
    assert!(msgs.iter().any(|m| m.contains("installed (was none)")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("is the newest release")), "the second waits and finds it current: {msgs:?}");
}

/// `PartOf=tapkvm-server` stops the tunnel with the server, but a server that is
/// stopped and then started (an update or a reinstall does that) does not start it
/// again: the unit must also be wanted by the server, or remote access stays off
/// after every update until the next boot.
#[test]
fn the_tunnel_starts_again_with_the_server() {
    let install = UNIT_TEXT.split("[Install]").nth(1).expect("an [Install] section");
    let wanted: Vec<&str> = install.lines().filter_map(|l| l.trim().strip_prefix("WantedBy=")).flat_map(|v| v.split_whitespace()).collect();
    assert!(UNIT_TEXT.contains("PartOf=tapkvm-server.service"));
    assert!(wanted.contains(&"tapkvm-server.service"), "wanted by: {wanted:?}");
    assert!(wanted.contains(&"multi-user.target"), "still started at boot: {wanted:?}");
}

/// Without internet, cloudflared ends after some seconds and writes about 70 log lines.
/// A fixed wait of 10 s filled the log of a box that was offline for one hour with 12 000 lines.
/// The wait must grow, but remote access must also come back soon after the network.
#[test]
fn without_internet_the_tunnel_tries_less_often() {
    let secs = |key: &str| -> u64 {
        let v = UNIT_TEXT.lines().find_map(|l| l.strip_prefix(key)).unwrap_or_else(|| panic!("no {key}"));
        v.parse().unwrap_or_else(|_| panic!("{key}{v}: seconds without a unit"))
    };
    assert!(UNIT_TEXT.contains("\nRestart=on-failure\n"));
    assert!(secs("RestartSec=") <= 10, "a short fault: soon again");
    assert!((60..=180).contains(&secs("RestartMaxDelaySec=")), "the longest wait");
    assert!((2..=8).contains(&secs("RestartSteps=")), "steps up to the longest wait");
}

fn unit_nets(key: &str) -> Vec<(std::net::IpAddr, u32)> {
    let vals = UNIT_TEXT.lines().filter_map(|l| l.strip_prefix(key)).flat_map(|v| v.split_whitespace());
    vals.map(|v| {
        let (a, n) = v.split_once('/').unwrap_or((v, ""));
        let a: std::net::IpAddr = a.parse().unwrap_or_else(|_| panic!("{key}{v}"));
        (a, n.parse().unwrap_or(if a.is_ipv4() { 32 } else { 128 }))
    })
    .collect()
}

fn in_net(ip: std::net::IpAddr, (net, len): (std::net::IpAddr, u32)) -> bool {
    use std::net::IpAddr::{V4, V6};
    match (ip, net) {
        (V4(a), V4(b)) => (u32::from(a) ^ u32::from(b)).checked_shr(32 - len).unwrap_or(0) == 0,
        (V6(a), V6(b)) => (u128::from(a) ^ u128::from(b)).checked_shr(128 - len).unwrap_or(0) == 0,
        _ => false,
    }
}

/// D196: cloudflared reaches Cloudflare's tunnel servers and resolvers, and no other address.
/// A public address of the box (each box with IPv6 has one) is refused as SSH on it would
/// answer. `scripts/test-tunnel-unit.sh` checks that the kernel does what this says.
#[test]
fn the_tunnel_reaches_cloudflare_and_nothing_else() {
    let deny: Vec<&str> = UNIT_TEXT.lines().filter(|l| l.starts_with("IPAddressDeny=")).collect();
    assert_eq!(deny, ["IPAddressDeny=any"]);
    let allow = unit_nets("IPAddressAllow=");
    let open = |ip: &str| allow.iter().any(|n| in_net(ip.parse().unwrap(), *n));
    // Cloudflare's list for firewalls: region1 and region2, then the US and FedRAMP regions.
    for ip in [
        "198.41.192.7",
        "198.41.192.227",
        "198.41.200.13",
        "198.41.200.233",
        "2606:4700:a0::1",
        "2606:4700:a0::10",
        "2606:4700:a8::1",
        "2606:4700:a8::10",
        "198.41.218.1",
        "198.41.219.10",
        "2606:4700:a1::1",
        "2606:4700:a9::10",
        "162.159.234.1",
        "172.64.234.10",
        "2606:4700:f6::1",
        "2a06:98c1:4d::10",
    ] {
        assert!(open(ip), "Cloudflare's {ip} is blocked: the tunnel cannot connect");
    }
    let resolvers: Vec<&str> = RESOLV_TEXT.lines().filter_map(|l| l.strip_prefix("nameserver ")).collect();
    assert!(resolvers.len() >= 3 && resolvers.iter().all(|r| open(r)), "{resolvers:?}");
    for ip in [
        "127.0.0.1",
        "127.0.0.53",
        "::1",
        "10.0.0.1",
        "172.17.0.1",
        "192.168.1.20",
        "100.64.0.1",
        "169.254.1.1",
        "fe80::1",
        "fd00::1",
        "::ffff:127.0.0.1",
        "93.184.215.14",
        "2a01:4f8::22",
        "9.9.9.9",
        "104.16.0.1",
        "2606:4700::1",
    ] {
        assert!(!open(ip), "{ip} is open to the tunnel");
    }
    // Whole networks only as wide as Cloudflare's own.
    assert!(allow.iter().all(|(a, n)| *n >= if a.is_ipv4() { 24 } else { 48 }), "{allow:?}");
    assert!(UNIT_TEXT.contains("TemporaryFileSystem=/run:ro\n"), "no socket of another service");
    assert!(UNIT_TEXT.contains(" --management-diagnostics=false run "), "no diagnosis of the box from the dashboard");
}

/// D270: without the block of the kernel, cloudflared could reach the devices on the network, also
/// for somebody who took over Cloudflare. The unit checks it before each start, in its own sandbox.
#[test]
fn the_tunnel_does_not_start_without_the_block() {
    use std::io::{Error, ErrorKind};
    let no = || Err(Error::from(ErrorKind::PermissionDenied));
    let none = || Err(Error::from(ErrorKind::AddrNotAvailable));
    assert!(blocked(no(), no()) && blocked(no(), none()), "a device can be without IPv6");
    assert!(!blocked(Ok(()), no()) && !blocked(no(), Ok(())) && !blocked(Ok(()), Ok(())));
    assert!(!blocked(none(), none()), "no answer is no proof");
    // This test runs in no sandbox.
    assert_eq!(guard(), Err(NO_BLOCK));
    let service = UNIT_TEXT.split("[Service]").nth(1).unwrap();
    let pre: Vec<&str> = service.lines().filter(|l| l.starts_with("ExecStartPre=")).collect();
    assert!(pre.len() == 1 && pre[0].starts_with("ExecStartPre=/bin/sh -c '/usr/local/bin/tapkvm-server tunnel-guard;"), "{pre:?}");
}

/// Then remote access stays off, and no token stays on the disk.
#[tokio::test]
async fn without_the_block_remote_access_is_not_turned_on() {
    use base64::Engine;
    let t = base64::engine::general_purpose::STANDARD
        .encode(r#"{"a":"0123456789abcdef","t":"5c1a2b3c-0000-4000-8000-1234567890ab","s":"c2VjcmV0c2VjcmV0c2VjcmV0"}"#);
    let log = format!("Error: {NO_BLOCK}\n");
    let s = Script::new()
        .on("systemctl restart", Err("Job for tapkvm-tunnel.service failed"))
        .on("systemctl show -p ActiveState", Ok("failed\n"))
        .on("systemctl", Ok(""))
        .on("setpriv", Ok("cloudflared version 2026.12.2 (built x)"))
        .on("journalctl", Ok(&log))
        .on("getent", Ok(""))
        .on("chown", Ok(""));
    let (f, _s, root) = machine("tunnel-no-block", s);
    put(&root, BIN, "cloudflared");
    let e = crate::netd_tools::host::with(f, on(&Token(t))).await.unwrap_err().to_string();
    assert_eq!(e, NO_BLOCK);
    for gone in [UNIT_FILE, TOKEN] {
        assert!(!root.join(gone.trim_start_matches('/')).exists(), "{gone}");
    }
}

/// The line as cloudflared 2026.12 writes it, with these routes.
fn config_line(ingress: &str, warp: bool) -> String {
    let c = format!(r#"{{"ingress":[{ingress}], "warp-routing":{{"enabled":{warp}}}}}"#).replace('"', "\\\"");
    format!("2027-01-01T22:03:18Z INF Updated to new configuration config=\"{c}\" version=1\n")
}

/// D270: what Cloudflare tells the tunnel to do. Only the socket of TapKVM is right.
#[test]
fn a_route_to_another_place_is_found() {
    let own = r#"{"hostname":"kvm.example.com", "originRequest":{"noTLSVerify":true}, "service":"unix:/run/tapkvm-e2e/e2e.sock"}, {"service":"http_status:404"}"#;
    assert_eq!(foreign_routes("INF Starting tunnel\n"), None, "no configuration yet");
    assert_eq!(foreign_routes(&config_line(own, false)), Some(vec![]));
    for bad in
        ["http://192.0.2.1:80", "ssh://localhost:22", "tcp://[::1]:5900", "unix:/run/dbus/system_bus_socket", "hello_world", "bastion"]
    {
        let line = config_line(&format!(r#"{{"hostname":"x.example.com", "service":"{bad}"}}, {own}"#), false);
        assert_eq!(foreign_routes(&line), Some(vec![bad.to_string()]));
        // The last one counts: the route is gone again.
        assert_eq!(foreign_routes(&format!("{line}{}", config_line(own, false))), Some(vec![]));
    }
    assert_eq!(foreign_routes(&config_line(own, true)).unwrap(), ["private network routing (WARP)"]);
    assert!(foreign_routes("INF Updated to new configuration config={broken").unwrap()[0].contains("cannot read"), "not silent");
    let long = config_line(&format!(r#"{{"service":"http://{}"}}"#, "a".repeat(5000)), false);
    assert_eq!(foreign_routes(&long).unwrap()[0].len(), 100);
}

#[tokio::test]
async fn the_status_has_the_foreign_routes() {
    let line = config_line(r#"{"service":"http://192.0.2.1"}"#, false);
    let r = status_of("tunnel-foreign", format!("{START}{UP}{line}")).await;
    assert_eq!((r["connected"].clone(), r["foreign_routes"].clone()), (json!(true), json!(["http://192.0.2.1"])), "{r}");
    let r = status_of("tunnel-no-config", format!("{START}{UP}")).await;
    assert_eq!(r["foreign_routes"], Value::Null, "{r}");
}
