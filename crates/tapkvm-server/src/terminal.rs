//! Web terminal, server side (DECISIONS.md D66): a shell on the device in the
//! admin page, like Proxmox's node shell.
//!
//! * Off by default (`terminal.enabled`, root-only on the CLI, elevation on
//!   the admin page). Runs as the Linux account in `terminal.user`, started by
//!   the root helper (`netd_term.rs`); the server itself never gains root.
//! * Needs `terminal.use` **and an elevated session** to open (single-use
//!   60 s token from `POST /api/terminal/token`, CSRF-protected like every
//!   POST). The WebSocket then authenticates with that token as its first
//!   message.
//! * Ends when the admin page session ends (sign-out, idle, revoked), the
//!   permission is removed, the terminal is turned off, after 15 minutes
//!   without input, or at `session.max_hours`.
//! * Audited: `terminal.open` and `terminal.close` (duration, bytes). What is
//!   typed is **not** recorded (it would capture passwords); the shell's own
//!   history and `sudo`'s log apply as usual.
//!
//! WebSocket messages: browser → server binary = keystrokes, text
//! `{"resize":[cols,rows]}`; server → browser binary = terminal output, text
//! `{"closed":"reason"}` at the end.

use crate::app::App;
use crate::perm::Perm;
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::info;

pub const IDLE: Duration = Duration::from_secs(15 * 60);
/// Open terminals at once, for the whole device. Each one is a root-started
/// shell; two is enough for one admin with two windows.
pub const MAX_OPEN: usize = 2;
static OPEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counts one open terminal until dropped.
struct Slot;
impl Slot {
    fn take() -> Option<Slot> {
        use std::sync::atomic::Ordering::SeqCst;
        OPEN.try_update(SeqCst, SeqCst, |n| (n < MAX_OPEN).then_some(n + 1)).ok().map(|_| Slot)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

pub fn enabled(app: &App) -> bool {
    app.setting_bool("terminal.enabled", false)
}

/// Most accounts a terminal can be turned on for (D120).
pub const MAX_ACCOUNTS: usize = 8;

/// The Linux accounts a terminal may be opened as (D120): the setting
/// `terminal.user` holds one name or several separated by spaces.
pub fn users(app: &App) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for n in app.db.setting("terminal.user").ok().flatten().unwrap_or_default().split_whitespace() {
        if !v.iter().any(|x| x == n) {
            v.push(n.to_string());
        }
    }
    v
}

/// The account used when none is chosen: the first one.
pub fn user(app: &App) -> String {
    users(app).into_iter().next().unwrap_or_default()
}

/// Which account a terminal opens as: the one asked for, if it is turned on;
/// the first one when none is named.
pub fn pick(enabled: &[String], want: Option<&str>) -> Result<String, String> {
    match want.filter(|w| !w.is_empty()) {
        None => enabled.first().cloned().ok_or_else(|| "no Linux account is set for the web terminal".to_string()),
        Some(w) if enabled.iter().any(|u| u == w) => Ok(w.to_string()),
        Some(w) => Err(format!("the web terminal is not turned on for {w}")),
    }
}

fn frame(kind: u8, p: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(p.len() + 3);
    v.push(kind);
    v.extend_from_slice(&(p.len() as u16).to_be_bytes());
    v.extend_from_slice(p);
    v
}

/// Parse `{"resize":[cols,rows]}`.
pub fn parse_resize(t: &str) -> Option<(u16, u16)> {
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    let a = v.get("resize")?.as_array()?;
    Some((a.first()?.as_u64()?.min(1000) as u16, a.get(1)?.as_u64()?.min(500) as u16))
}

pub async fn handle(sock: WebSocket, app: Arc<App>, addr: SocketAddr) {
    let ip = addr.ip().to_string();
    let (mut tx, mut rx) = sock.split();
    let closed = |why: &str| Message::Text(serde_json::json!({ "closed": why }).to_string().into());
    // First message: the single-use token and the window size.
    let first = tokio::time::timeout(Duration::from_secs(10), rx.next()).await;
    let Ok(Some(Ok(Message::Text(t)))) = first else { return };
    let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
    let token = v["token"].as_str().unwrap_or("").to_string();
    let (cols, rows) = parse_resize(&t).unwrap_or((80, 24));
    // A wrong or reused token is a sign-in failure: counted by the same
    // per-address limiter as the admin page, and recorded.
    if !app.login_ip.allowed(&ip) {
        let _ = tx.send(closed("too many attempts; try again later")).await;
        return;
    }
    let Some(s) = app.sessions.lookup(&token).filter(|s| s.kind == "term") else {
        app.login_ip.fail(&ip);
        crate::api::audit(&app, "-", &ip, "terminal.open", "", "failed: invalid, expired or already used token");
        let _ = tx.send(closed("invalid or expired token")).await;
        return;
    };
    app.sessions.delete(&token); // single use
    let parent = s.parent.clone().unwrap_or_default();
    if !s.perms.contains(&Perm::TerminalUse) || !enabled(&app) {
        let _ = tx.send(closed("not allowed")).await;
        return;
    }
    let linux = match pick(&users(&app), v["user"].as_str()) {
        Ok(u) => u,
        Err(e) => {
            crate::api::audit(&app, &s.username, &ip, "terminal.open", v["user"].as_str().unwrap_or(""), &format!("failed: {e}"));
            let _ = tx.send(closed(&e)).await;
            return;
        }
    };
    let Some(_slot) = Slot::take() else {
        crate::api::audit(&app, &s.username, &ip, "terminal.open", &linux, &format!("failed: {MAX_OPEN} terminals already open"));
        let _ = tx.send(closed(&format!("{MAX_OPEN} terminals are already open; close one first"))).await;
        return;
    };
    let pty = match app.netd.terminal(&linux, cols, rows).await {
        Ok(p) => p,
        Err(e) => {
            crate::api::audit(&app, &s.username, &ip, "terminal.open", &linux, &format!("failed: {e}"));
            let _ = tx.send(closed(&format!("{e}"))).await;
            return;
        }
    };
    crate::api::audit(&app, &s.username, &ip, "terminal.open", &format!("as {linux}"), "ok");
    info!("web terminal: {} opened a shell as {linux}", s.username);
    let started = Instant::now();
    let max = Duration::from_secs(crate::sessions_cfg::SessionTimes::load(&app).max_hours as u64 * 3600);
    let (mut pr, mut pw) = pty.into_split();
    let mut buf = vec![0u8; 16 * 1024];
    let mut last_input = Instant::now();
    let (mut bytes_in, mut bytes_out) = (0u64, 0u64);
    let mut check = tokio::time::interval(Duration::from_secs(5));
    let why: String = loop {
        tokio::select! {
            n = pr.read(&mut buf) => match n {
                Ok(0) | Err(_) => break "shell exited".into(),
                Ok(n) => {
                    bytes_out += n as u64;
                    if tx.send(Message::Binary(buf[..n].to_vec().into())).await.is_err() { break "browser closed".into(); }
                }
            },
            m = rx.next() => match m {
                Some(Ok(Message::Binary(b))) => {
                    last_input = Instant::now();
                    bytes_in += b.len() as u64;
                    let mut ok = true;
                    for c in b.chunks(8192) {
                        if pw.write_all(&frame(0, c)).await.is_err() { ok = false; break; }
                    }
                    if !ok { break "shell exited".into(); }
                }
                Some(Ok(Message::Text(t))) => {
                    if let Some((c, r)) = parse_resize(&t) {
                        let mut p = c.to_be_bytes().to_vec();
                        p.extend_from_slice(&r.to_be_bytes());
                        if pw.write_all(&frame(1, &p)).await.is_err() { break "shell exited".into(); }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break "browser closed".into(),
                Some(Ok(_)) => {}
            },
            _ = check.tick() => {
                if let Some(w) = still_allowed(&app, &s, &parent, started, max, last_input) {
                    let _ = tx.send(closed(&w)).await;
                    break w;
                }
            }
        }
    };
    drop(pw); // closes the socket: the helper hangs up the shell
    crate::api::audit(
        &app,
        &s.username,
        &ip,
        "terminal.close",
        &format!("as {linux}, after {}s, {bytes_in} bytes typed, {bytes_out} bytes shown: {why}", started.elapsed().as_secs()),
        "ok",
    );
    info!("web terminal: {} closed ({why})", s.username);
}

fn still_allowed(app: &App, s: &crate::db::Session, parent: &str, started: Instant, max: Duration, last_input: Instant) -> Option<String> {
    if !enabled(app) {
        return Some("the terminal was turned off".into());
    }
    if !app.sessions.web_alive(parent) {
        return Some("your admin page session ended".into());
    }
    if app.sessions.web_locked(parent) {
        return Some("you locked elevated mode".into());
    }
    match app.db.user_perms(s.user_id) {
        Ok(p) if p.contains(&Perm::TerminalUse) => {}
        _ => return Some("terminal permission removed".into()),
    }
    if last_input.elapsed() >= IDLE {
        return Some("15 minutes without input".into());
    }
    if started.elapsed() >= max {
        return Some("session time limit reached".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_resize() {
        assert_eq!(frame(0, b"ls\r"), vec![0, 0, 3, b'l', b's', b'\r']);
        assert_eq!(parse_resize(r#"{"resize":[120,40]}"#), Some((120, 40)));
        assert_eq!(parse_resize(r#"{"resize":[99999,99999]}"#), Some((1000, 500)));
        assert_eq!(parse_resize(r#"{"token":"x"}"#), None);
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;

    /// At most `MAX_OPEN` terminals; a closed one frees its place.
    #[test]
    fn open_terminals_are_capped() {
        let held: Vec<Slot> = (0..MAX_OPEN).filter_map(|_| Slot::take()).collect();
        assert_eq!(held.len(), MAX_OPEN);
        assert!(Slot::take().is_none(), "one more than the cap is refused");
        drop(held);
        assert!(Slot::take().is_some(), "closing frees a place");
    }
}
