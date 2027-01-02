//! Root helper: cloudflared for remote access (D159).
//!
//! Turning remote access on writes, in this order: the service user
//! `tapkvm-tunnel`, cloudflared in `/usr/lib/tapkvm/cloudflared` if it is not
//! there, `/etc/tapkvm-tunnel/` (root:tapkvm-tunnel 0750) with the token (0640)
//! and resolv.conf (Cloudflare's public resolvers), and the unit
//! (`deploy/tapkvm-tunnel.service`, embedded here); then it starts the unit.
//! A token on the disk does not mean that remote access is on: 1.4.0 left it after a
//! reset and a purge. After a removal, the installer and the packages turn remote access
//! on again only when the setting is on (`tunnel_setup` in scripts/install/lib.sh asks
//! `tapkvm-server remote-access`).
//! Turning it off stops the unit and removes the token, resolv.conf and the unit
//! ([`remove`] does the same for a factory reset);
//! cloudflared itself stays for the next time, and is no longer updated.
//!
//! cloudflared comes from Cloudflare's GitHub releases, the file built for this
//! CPU ([`asset_for`]). A file is taken only when GitHub's
//! digest for it and the checksum in Cloudflare's release notes are the same and
//! the download matches them, from Cloudflare's own release URL, over HTTPS. The
//! new binary must print its version before it replaces the old one, and it
//! never replaces a newer one. The helper never runs cloudflared as root: it
//! reads the version as `tapkvm-tunnel` with no privileges ([`UNPRIVILEGED`],
//! 1.2.0 audit). When the
//! tunnel is running, it is restarted and must register a connection within a
//! minute, or the previous binary is put back. The daily job `tunnel_update`
//! calls [`update`] (cloudflared's own updater is off: `--no-autoupdate`).

use crate::netd_admin::Res;
use crate::netd_tools::host;
use serde_json::{Value, json};
use sha2::Digest;
use std::time::Duration;

pub const BIN: &str = "/usr/lib/tapkvm/cloudflared";
pub const PREV: &str = "/usr/lib/tapkvm/cloudflared.prev";
pub const DIR: &str = "/etc/tapkvm-tunnel";
pub const TOKEN: &str = "/etc/tapkvm-tunnel/token";
pub const RESOLV: &str = "/etc/tapkvm-tunnel/resolv.conf";
pub const UNIT_FILE: &str = "/etc/systemd/system/tapkvm-tunnel.service";
pub const UNIT: &str = "tapkvm-tunnel.service";
pub const USER: &str = "tapkvm-tunnel";
const UNIT_TEXT: &str = include_str!("../../../deploy/tapkvm-tunnel.service");
const RESOLV_TEXT: &str = include_str!("../../../deploy/tunnel-resolv.conf");
const LATEST: &str = "https://api.github.com/repos/cloudflare/cloudflared/releases/latest";
const DOWNLOADS: &str = "https://github.com/cloudflare/cloudflared/releases/download/";
/// cloudflared is about 40 MB.
const MAX_BYTES: u64 = 120_000_000;

#[cfg(not(test))]
const CONNECT_WAIT: Duration = Duration::from_secs(60);
#[cfg(test)]
const CONNECT_WAIT: Duration = Duration::from_millis(300);

pub use crate::netctl::Token;

/// The release file for a build target (`TAPKVM_BUILD_TARGET`); `None` where
/// Cloudflare builds none (RISC-V).
pub fn asset_for(target: &str) -> Option<&'static str> {
    let arch = target.split('-').next().unwrap_or("");
    match arch {
        "x86_64" => Some("cloudflared-linux-amd64"),
        "aarch64" => Some("cloudflared-linux-arm64"),
        "armv7" => Some("cloudflared-linux-armhf"),
        _ => None,
    }
}

/// A cloudflared release file to install.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The file `asset` of GitHub's answer for the latest release, checked: its URL is
/// Cloudflare's own release download, and GitHub's digest and the release notes'
/// checksum agree. The error says what did not.
pub fn pick(release: &Value, asset: &str) -> Result<Pick, String> {
    let tag = release["tag_name"].as_str().unwrap_or("");
    let version_ok = !tag.is_empty() && tag.len() <= 20 && tag.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if !version_ok {
        return Err(format!("the release is not a cloudflared version: {tag:?}"));
    }
    let a = release["assets"]
        .as_array()
        .and_then(|v| v.iter().find(|a| a["name"] == asset))
        .ok_or(format!("cloudflared {tag} has no {asset}"))?;
    let url = a["browser_download_url"].as_str().unwrap_or("");
    if url != format!("{DOWNLOADS}{tag}/{asset}") {
        return Err(format!("{asset} is not downloaded from Cloudflare's release: {url}"));
    }
    let digest = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or("");
    let notes = release["body"]
        .as_str()
        .unwrap_or("")
        .lines()
        .find_map(|l| l.trim().strip_prefix(&format!("{asset}:")))
        .map(str::trim)
        .unwrap_or("");
    if !is_sha256(digest) || !is_sha256(notes) {
        return Err(format!("cloudflared {tag}: no checksum for {asset} in GitHub's digest and the release notes"));
    }
    if !digest.eq_ignore_ascii_case(notes) {
        return Err(format!("cloudflared {tag}: GitHub's digest and the release notes differ for {asset}: not installed"));
    }
    Ok(Pick { version: tag.to_string(), url: url.to_string(), sha256: digest.to_ascii_lowercase() })
}

/// A token as Cloudflare's dashboard gives it: base64 of `{"a":…,"t":…,"s":…}`.
pub fn valid_token(t: &str) -> Result<(), String> {
    use base64::Engine;
    let bad = || "That is not a tunnel token: copy it from the tunnel's page in Cloudflare (the long text after --token).".to_string();
    if t.len() < 40 || t.len() > 4096 || !t.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=_-".contains(&b)) {
        return Err(bad());
    }
    let raw = [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ]
    .iter()
    .find_map(|e| e.decode(t).ok())
    .ok_or_else(bad)?;
    let v: Value = serde_json::from_slice(&raw).map_err(|_| bad())?;
    let ok = ["a", "t", "s"].iter().all(|k| v[k].as_str().is_some_and(|s| !s.is_empty()));
    if ok { Ok(()) } else { Err(bad()) }
}

/// "cloudflared version 2026.12.2 (built …)" -> "2026.12.2".
pub fn version_of(out: &str) -> Option<String> {
    let v = out.split_whitespace().skip_while(|w| *w != "version").nth(1)?;
    (!v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then(|| v.to_string())
}

/// What cloudflared logs when one of its connections to Cloudflare ends or cannot be made.
const LOST: [&str; 7] = [
    "Unregistered tunnel connection",
    "Connection terminated",
    "Lost connection with the edge",
    "Register tunnel error",
    "Retrying connection",
    "Serve tunnel error",
    "Unable to establish connection",
];

/// The connections that cloudflared keeps (`connIndex=`).
const CONNECTIONS: [&str; 4] = ["0", "1", "2", "3"];
/// What cloudflared logs at its start.
const STARTED: &str = "Starting tunnel";

/// Whether the log of one run of cloudflared shows a connection to Cloudflare's edge now.
/// The last event of each connection counts, and one connection is enough. The oldest
/// lines can be missing (the limit of lines, the journal drops them), and a good connection
/// logs nothing. Thus "lost" needs the start of the run in the log, or a loss as the last
/// event of all [`CONNECTIONS`]. `None`: the log does not tell it.
pub fn connected(log: &str) -> Option<bool> {
    let mut last = std::collections::BTreeMap::new();
    for l in log.lines() {
        let up = l.contains("Registered tunnel connection");
        if up || LOST.iter().any(|w| l.contains(w)) {
            let conn = l.split("connIndex=").nth(1).and_then(|c| c.split_whitespace().next()).unwrap_or("");
            last.insert(conn, up);
        }
    }
    if last.values().any(|up| *up) {
        return Some(true);
    }
    let complete = !last.is_empty() && log.contains(STARTED);
    (complete || CONNECTIONS.iter().all(|c| last.contains_key(c))).then_some(false)
}

/// The one route of TapKVM, and the answer for all other names.
const OWN_ROUTE: &str = "unix:/run/tapkvm-e2e/e2e.sock";
const NO_ROUTE: &str = "http_status:";

/// The routes that Cloudflare gave this run of cloudflared and that are not from TapKVM (D270).
/// cloudflared writes each new configuration to its log, and the last one counts. `None`: the log
/// has no configuration.
pub fn foreign_routes(log: &str) -> Option<Vec<String>> {
    let line = log.lines().rev().find(|l| l.contains("Updated to new configuration"))?;
    let all = line.split_once("config=\"").and_then(|(_, r)| r.rsplit_once('"')).map(|(c, _)| c);
    let Some(v) =
        all.and_then(|c| serde_json::from_str::<String>(&format!("\"{c}\"")).ok()).and_then(|c| serde_json::from_str::<Value>(&c).ok())
    else {
        return Some(vec!["a configuration that TapKVM cannot read".into()]);
    };
    // The text is from outside: no control characters, and not too long.
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).take(100).collect::<String>();
    let services = v["ingress"].as_array().into_iter().flatten().map(|r| r["service"].as_str().unwrap_or("a route without a service"));
    let mut out: Vec<String> = services.filter(|s| *s != OWN_ROUTE && !s.starts_with(NO_ROUTE)).map(clean).collect();
    if v["warp-routing"]["enabled"] == true {
        out.push("private network routing (WARP)".into());
    }
    out.dedup();
    out.truncate(10);
    Some(out)
}

/// Is version `a` newer than `b` (both as [`version_of`] gives them)? Each
/// part is compared as a number: 2026.12.10 is newer than 2026.12.2.
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// The `setpriv` options that drop root before a downloaded cloudflared starts
/// (1.2.0 audit): the tunnel's user and group, no other groups, no new
/// privileges, no capabilities. The helper never runs the program as root.
pub const UNPRIVILEGED: [&str; 7] = [
    "--reuid=tapkvm-tunnel",
    "--regid=tapkvm-tunnel",
    "--clear-groups",
    "--no-new-privs",
    "--inh-caps=-all",
    "--ambient-caps=-all",
    "--bounding-set=-all",
];

/// `cloudflared --version` of the program at `bin`, run as the tunnel's user
/// with no privileges.
async fn version_as_tunnel_user(bin: &str, secs: u64) -> Option<host::Out> {
    let mut args: Vec<&str> = UNPRIVILEGED.to_vec();
    args.extend(["--", bin, "--version"]);
    host::output("setpriv", &args, Some(secs)).await
}

async fn sh(prog: &str, args: &[&str], secs: u64) -> anyhow::Result<String> {
    host::run(prog, args, secs).await
}

/// The version of the installed program, kept until its file changes: `cloudflared
/// --version` takes about 10 s on a Pi Zero W, and the admin page asks on each visit.
async fn installed_version() -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    // The inode and the change time too: an install swaps the file by rename (a new
    // inode), and two files of one size can have the same coarse modification time.
    type Key = (u64, u64, i64, i64, Option<std::time::SystemTime>);
    // By path: tests run side by side, each with a program of its own.
    static KEPT: std::sync::Mutex<std::collections::BTreeMap<String, (Key, Option<String>)>> =
        std::sync::Mutex::new(std::collections::BTreeMap::new());
    let bin = host::path_str(BIN);
    let meta = std::fs::metadata(&bin).ok()?;
    let key = (meta.ino(), meta.len(), meta.ctime(), meta.ctime_nsec(), meta.modified().ok());
    if let Some((k, v)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).get(&bin)
        && *k == key
    {
        return v.clone();
    }
    let o = version_as_tunnel_user(&bin, 20).await?;
    let v = if o.ok { version_of(&o.stdout) } else { None };
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).insert(bin, (key, v.clone()));
    v
}

async fn active() -> bool {
    sh("systemctl", &["is-active", "--quiet", UNIT], 20).await.is_ok()
}

async fn curl(url: &str, out: &std::path::Path, max: u64, secs: u32) -> anyhow::Result<()> {
    let (o, max, secs) = (out.to_string_lossy().to_string(), max.to_string(), secs.to_string());
    let st = host::output(
        "curl",
        &[
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--tlsv1.2",
            "--max-time",
            &secs,
            "--max-filesize",
            &max,
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            concat!("tapkvm/", env!("CARGO_PKG_VERSION")),
            "-o",
            &o,
            url,
        ],
        None,
    )
    .await
    .ok_or_else(|| anyhow::anyhow!("curl is not installed"))?;
    anyhow::ensure!(st.ok, "download failed ({url})");
    Ok(())
}

/// The tunnel's log since `since` (a Unix time).
async fn log_since(since: u64) -> String {
    sh("journalctl", &["-u", UNIT, "--since", &format!("@{since}"), "-o", "cat", "--no-pager"], 20).await.unwrap_or_default()
}

/// How many log lines of the running cloudflared the status reads at most, the newest ones.
const RUN_LINES: usize = 4000;

/// The log of the running cloudflared since it started, not of an earlier run.
async fn run_log() -> Option<String> {
    let run = sh("systemctl", &["show", "-p", "InvocationID", "--value", UNIT], 20).await.ok()?;
    let run = run.trim();
    if run.len() != 32 || !run.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let (of_run, lines) = (format!("_SYSTEMD_INVOCATION_ID={run}"), RUN_LINES.to_string());
    sh("journalctl", &[&of_run, "-n", &lines, "-o", "cat", "--no-pager"], 20).await.ok()
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Restart the tunnel and wait for a connection to Cloudflare.
async fn restart_and_wait() -> bool {
    let since = unix_now();
    if sh("systemctl", &["restart", UNIT], 60).await.is_err() {
        return false;
    }
    let until = std::time::Instant::now() + CONNECT_WAIT;
    loop {
        if connected(&log_since(since).await) == Some(true) {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        tokio::time::sleep(CONNECT_WAIT / 30).await;
    }
}

/// One tunnel change at a time. The admin page's button pressed again while
/// cloudflared was downloading (1.0.18 on a Pi Zero W) started a second install
/// in the same work folder; each deleted it under the other and both failed with
/// "No such file or directory". A second request now waits for the first.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Install or update cloudflared from Cloudflare's latest release (the daily job,
/// and the first time remote access is turned on). `only_if_installed`: the job
/// does nothing on a box that never turned remote access on.
pub async fn update(only_if_installed: bool) -> Res {
    let _one = ONE_AT_A_TIME.lock().await;
    let _step = crate::progress::Scope::start("Checking cloudflared", Some(5));
    update_unlocked(only_if_installed).await
}

async fn update_unlocked(only_if_installed: bool) -> Res {
    let have = installed_version().await;
    if only_if_installed && (have.is_none() || !host::path(TOKEN).exists()) {
        return Ok(json!({ "message": "remote access is off: nothing to update" }));
    }
    let target = crate::update_github::this_target();
    let asset = asset_for(target).ok_or_else(|| anyhow::anyhow!("Cloudflare builds no cloudflared for this CPU ({target})"))?;
    let work = host::path("/usr/lib/tapkvm/.cloudflared-work");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let r = update_in(&work, asset, have).await;
    let _ = std::fs::remove_dir_all(&work);
    r
}

async fn update_in(work: &std::path::Path, asset: &str, have: Option<String>) -> Res {
    let meta = work.join("latest.json");
    crate::progress::set("Asking GitHub for the newest cloudflared", Some(10));
    curl(LATEST, &meta, 2_000_000, 30).await?;
    let release: Value = serde_json::from_slice(&std::fs::read(&meta)?).map_err(|_| anyhow::anyhow!("GitHub's answer was not JSON"))?;
    let p = pick(&release, asset).map_err(anyhow::Error::msg)?;
    if have.as_deref() == Some(p.version.as_str()) {
        return Ok(json!({ "message": format!("cloudflared {} is the newest release", p.version), "version": p.version }));
    }
    // Never back to an older program (1.2.0 audit).
    if let Some(h) = have.as_deref().filter(|h| newer(h, &p.version)) {
        return Ok(
            json!({ "message": format!("cloudflared {h} is newer than the release on GitHub ({}): not changed", p.version), "version": h }),
        );
    }
    let new = work.join("cloudflared");
    crate::progress::set(format!("Downloading cloudflared {}", p.version), Some(25));
    curl(&p.url, &new, MAX_BYTES, 900).await?;
    crate::progress::set(format!("Checking cloudflared {}", p.version), Some(60));
    let got = hex(&sha2::Sha256::digest(std::fs::read(&new)?));
    anyhow::ensure!(got == p.sha256, "the cloudflared {} download does not match its checksum: not installed", p.version);
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    let out = version_as_tunnel_user(&new.to_string_lossy(), 30).await;
    let runs = out.as_ref().is_some_and(|o| o.ok && version_of(&o.stdout).as_deref() == Some(p.version.as_str()));
    anyhow::ensure!(runs, "the new cloudflared {} does not run on this device: not installed", p.version);
    crate::progress::set(format!("Installing cloudflared {}", p.version), Some(70));
    let (bin, prev) = (host::path(BIN), host::path(PREV));
    std::fs::create_dir_all(bin.parent().unwrap_or(std::path::Path::new("/")))?;
    if bin.exists() {
        std::fs::rename(&bin, &prev)?;
    }
    // Same filesystem as `bin` (work is beside it): the swap is a rename.
    std::fs::rename(&new, &bin)?;
    let was = have.clone().unwrap_or_else(|| "none".into());
    if active().await && !restart_and_wait().await {
        if prev.exists() {
            std::fs::rename(&prev, &bin)?;
            let _ = restart_and_wait().await;
        }
        anyhow::bail!("cloudflared {} did not connect to Cloudflare within a minute: {was} is back", p.version);
    }
    Ok(json!({ "message": format!("cloudflared {} installed (was {was})", p.version), "version": p.version, "updated": true }))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

async fn ensure_user() -> anyhow::Result<()> {
    if sh("getent", &["passwd", USER], 20).await.is_ok() {
        return Ok(());
    }
    let nologin = ["/usr/sbin/nologin", "/sbin/nologin"].into_iter().find(|p| host::path(p).exists()).unwrap_or("/bin/false");
    sh("useradd", &["--system", "--no-create-home", "--home-dir", "/nonexistent", "--shell", nologin, "--user-group", USER], 60)
        .await
        .map(drop)
}

/// Write `text` to `path` (root:tapkvm-tunnel, `mode`), replacing it in one step.
async fn write_for_tunnel(path: &str, text: &str, mode: u32) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let p = host::path(path);
    let tmp = p.with_extension("new");
    std::fs::write(&tmp, text)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
    sh("chown", &[&format!("root:{USER}"), &tmp.to_string_lossy()], 20).await?;
    std::fs::rename(&tmp, &p)?;
    Ok(())
}

/// Turn remote access on with `token`.
pub async fn on(token: &Token) -> Res {
    valid_token(&token.0).map_err(anyhow::Error::msg)?;
    let _one = ONE_AT_A_TIME.lock().await;
    let _step = crate::progress::Scope::start("Preparing remote access", Some(5));
    let target = crate::update_github::this_target();
    anyhow::ensure!(
        asset_for(target).is_some(),
        "remote access needs cloudflared, which Cloudflare does not build for this CPU ({target})"
    );
    ensure_user().await?;
    // Before the token: a download that fails leaves no token on the disk.
    let installed = if installed_version().await.is_none() { Some(update_unlocked(false).await?) } else { None };
    let dir = host::path(DIR);
    std::fs::create_dir_all(&dir)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o750))?;
    }
    sh("chown", &[&format!("root:{USER}"), &dir.to_string_lossy()], 20).await?;
    write_for_tunnel(TOKEN, &format!("{}\n", token.0.trim()), 0o640).await?;
    write_for_tunnel(RESOLV, RESOLV_TEXT, 0o644).await?;
    let unit = host::path(UNIT_FILE);
    std::fs::create_dir_all(unit.parent().unwrap_or(std::path::Path::new("/")))?;
    std::fs::write(&unit, UNIT_TEXT)?;
    crate::progress::set("Starting the tunnel", Some(85));
    sh("systemctl", &["daemon-reload"], 60).await?;
    sh("systemctl", &["enable", UNIT], 60).await?;
    crate::progress::set("Waiting for the tunnel to connect to Cloudflare", Some(90));
    let since = unix_now();
    let up = restart_and_wait().await;
    if !up && log_since(since).await.contains(NO_BLOCK) {
        stop_and_delete().await?;
        anyhow::bail!(NO_BLOCK);
    }
    Ok(json!({
        "connected": up,
        "version": installed_version().await,
        "installed": installed.and_then(|v| v["message"].as_str().map(str::to_string)),
        "message": if up { "the tunnel is connected to Cloudflare" } else { "the tunnel did not connect within a minute: see its status" },
    }))
}

/// Turn remote access off: the unit stops and is removed with the token.
pub async fn off() -> Res {
    let _one = ONE_AT_A_TIME.lock().await;
    stop_and_delete().await?;
    Ok(json!({ "message": "remote access is off and the token is deleted" }))
}

/// Factory reset: the tunnel of the last owner goes with the data. `None` when this device
/// has no tunnel, else a line for the person who does the reset. An error when cloudflared
/// still runs or the token stays.
pub async fn remove() -> anyhow::Result<Option<&'static str>> {
    // A test without a machine of its own never touches the tunnel of the computer it runs on.
    if cfg!(test) && host::fake_path("/").is_none() {
        return Ok(None);
    }
    if !host::path(UNIT_FILE).exists() && !host::path(DIR).exists() {
        return Ok(None);
    }
    let _one = ONE_AT_A_TIME.lock().await;
    stop_and_delete().await?;
    Ok(Some("remote access is off and the tunnel's token is deleted. Delete the tunnel in Cloudflare too if you no longer need it"))
}

/// Longer than systemd waits before it kills a service that does not stop (90 s).
const STOP_WAIT: u64 = 100;

/// Stop cloudflared, then disable the unit and delete it with the token's folder. While
/// cloudflared runs, nothing is deleted (D175) and the unit stays enabled: the tunnel then
/// starts again with the server. The exit codes say nothing: `stop` and `disable` also fail
/// when there is no unit.
async fn stop_and_delete() -> anyhow::Result<()> {
    let _ = sh("systemctl", &["stop", UNIT], STOP_WAIT).await;
    let state = sh("systemctl", &["show", "-p", "ActiveState", "--value", UNIT], 20).await.unwrap_or_default();
    anyhow::ensure!(matches!(state.trim(), "inactive" | "failed"), "cloudflared did not stop: remote access is still on");
    let _ = sh("systemctl", &["disable", UNIT], 60).await;
    let gone = |r: std::io::Result<()>, what: &str| match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(anyhow::anyhow!("cloudflared stopped, but {what} could not be deleted: {e}"))
        }
        _ => Ok(()),
    };
    gone(std::fs::remove_dir_all(host::path(DIR)), "the token")?;
    gone(std::fs::remove_file(host::path(UNIT_FILE)), "its unit")?;
    let _ = sh("systemctl", &["daemon-reload"], 60).await;
    Ok(())
}

/// What the tunnel says when the kernel does not block addresses.
pub const NO_BLOCK: &str = "This kernel cannot block network addresses for one service (cgroup BPF). \
    Without the block, the tunnel could reach the devices on your network. Thus remote access does not start. \
    Use a system image with a newer kernel";

/// `tapkvm-server tunnel-guard`: runs in the sandbox of the tunnel before cloudflared (D270).
/// The block is for all addresses but Cloudflare's. Thus one packet to this device itself shows it.
pub fn guard() -> Result<(), &'static str> {
    use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};
    // Port 9 throws each packet away.
    let v4 = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| s.send_to(b"x", (Ipv4Addr::LOCALHOST, 9)));
    let v6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).and_then(|s| s.send_to(b"x", (Ipv6Addr::LOCALHOST, 9)));
    if blocked(v4.map(drop), v6.map(drop)) { Ok(()) } else { Err(NO_BLOCK) }
}

/// IPv4 is on each device, so its packet must be refused. A device can be without IPv6.
fn blocked(v4: std::io::Result<()>, v6: std::io::Result<()>) -> bool {
    v4.is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) && v6.is_err()
}

/// Reads the installed version once, so the first status does not wait for it.
pub async fn warm() {
    let _ = installed_version().await;
}

/// What the admin page shows: running, connected (`null`: the log does not tell it), the
/// version, the last log lines.
pub async fn status() -> Res {
    let log = sh("journalctl", &["-u", UNIT, "-n", "40", "-o", "cat", "--no-pager"], 20).await.unwrap_or_default();
    let tail: Vec<&str> = log.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
    let running = active().await;
    let run = if running { run_log().await } else { None };
    Ok(json!({
        "available": asset_for(crate::update_github::this_target()).is_some(),
        "configured": host::path(TOKEN).exists(),
        "running": running,
        "connected": if running { run.as_deref().and_then(connected) } else { Some(false) },
        "foreign_routes": run.as_deref().and_then(foreign_routes),
        "version": installed_version().await,
        "log": tail,
    }))
}

#[cfg(test)]
#[path = "tests/netd_tunnel.rs"]
mod tests;
