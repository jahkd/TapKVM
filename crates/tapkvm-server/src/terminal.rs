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
use futures_util::StreamExt;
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

/// Is a terminal open now?
pub fn in_use() -> bool {
    OPEN.load(std::sync::atomic::Ordering::SeqCst) > 0
}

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

/// Tests that open terminals run one at a time (the cap is for the whole process).
#[cfg(test)]
pub(crate) static SLOT_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

/// Did a person type these bytes? The terminal in the browser also answers
/// questions of programs by itself (its type, the cursor position, a colour) and
/// reports when its window gets or loses focus.
pub(crate) fn typed(b: &[u8]) -> bool {
    match b {
        [0x1b, b'[', .., end] => !matches!(end, b'c' | b'n' | b'R' | b'I' | b'O' | b'y'),
        [0x1b, b']' | b'P', _, ..] => false,
        _ => true,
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
    if !app.login_ip.allowed(&crate::auth::limit_key(&ip)) {
        crate::ws_send::close(&mut tx, closed("too many attempts. Try again later")).await;
        return;
    }
    let Some(s) = app.sessions.lookup(&token).filter(|s| s.kind == "term") else {
        app.login_ip.fail(&crate::auth::limit_key(&ip));
        crate::api::audit(&app, "-", &ip, "terminal.open", "", "failed: invalid, expired or already used token");
        crate::ws_send::close(&mut tx, closed("invalid or expired token")).await;
        return;
    };
    app.sessions.delete(&token); // single use
    let parent = s.parent.clone().unwrap_or_default();
    if !s.perms.contains(&Perm::TerminalUse) || !enabled(&app) {
        crate::ws_send::close(&mut tx, closed("not allowed")).await;
        return;
    }
    let linux = match pick(&users(&app), v["user"].as_str()) {
        Ok(u) => u,
        Err(e) => {
            crate::api::audit(&app, &s.username, &ip, "terminal.open", v["user"].as_str().unwrap_or(""), &format!("failed: {e}"));
            crate::ws_send::close(&mut tx, closed(&e)).await;
            return;
        }
    };
    let Some(_slot) = Slot::take() else {
        crate::api::audit(&app, &s.username, &ip, "terminal.open", &linux, &format!("failed: {MAX_OPEN} terminals already open"));
        crate::ws_send::close(&mut tx, closed(&format!("{MAX_OPEN} terminals are already open. Close one first"))).await;
        return;
    };
    let pty = match app.netd.terminal(&linux, cols, rows).await {
        Ok(p) => p,
        Err(e) => {
            crate::api::audit(&app, &s.username, &ip, "terminal.open", &linux, &format!("failed: {e}"));
            crate::ws_send::close(&mut tx, closed(&format!("{e}"))).await;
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
    let mut activity = crate::stream::Activity::default();
    let (mut bytes_in, mut bytes_out) = (0u64, 0u64);
    let mut check = tokio::time::interval(Duration::from_secs(5));
    let why: String = loop {
        tokio::select! {
            n = pr.read(&mut buf) => match n {
                Ok(0) | Err(_) => break "shell exited".into(),
                Ok(n) => {
                    bytes_out += n as u64;
                    if !crate::ws_send::send(&mut tx, Message::Binary(buf[..n].to_vec().into())).await { break "browser closed".into(); }
                }
            },
            m = rx.next() => match m {
                Some(Ok(Message::Binary(b))) => {
                    last_input = Instant::now();
                    if typed(&b) {
                        activity.input(&app, &parent);
                    }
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
                    crate::ws_send::close(&mut tx, closed(&w)).await;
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
    fn answers_of_the_terminal_are_not_typing() {
        for b in ["l", "\r", "\x1b", "\x1b[", "\x1b[A", "\x1bOP", "\x1b[3~", "\x1b[<35;4;5M", "\x1b[200~ls\x1b[201~", "\x1b]"] {
            assert!(typed(b.as_bytes()), "{b:?}");
        }
        for b in
            ["\x1b[?1;2c", "\x1b[0n", "\x1b[12;40R", "\x1b[?2026;2$y", "\x1b[I", "\x1b[O", "\x1b]11;rgb:0/0/0\x1b\\", "\x1bP1$r0m\x1b\\"]
        {
            assert!(!typed(b.as_bytes()), "{b:?}");
        }
    }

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
        let _one = SLOT_TESTS.blocking_lock();
        let held: Vec<Slot> = (0..MAX_OPEN).filter_map(|_| Slot::take()).collect();
        assert_eq!(held.len(), MAX_OPEN);
        assert!(Slot::take().is_none(), "one more than the cap is refused");
        drop(held);
        assert!(Slot::take().is_some(), "closing frees a place");
    }

    /// Every reason a terminal ends on its own.
    #[test]
    fn terminals_end_by_the_rules() {
        let (app, _rx) = crate::tests::test_app();
        app.db.set_setting("terminal.enabled", "1").unwrap();
        let id = app.db.user_by_name("admin").unwrap().unwrap().id;
        let (web, _, _) = app.sessions.issue(id, None, "web", 3600).unwrap();
        app.sessions.elevate(&web).unwrap();
        let s = app.sessions.lookup(&app.sessions.issue_terminal(id, &web).unwrap()).unwrap();
        let parent = s.parent.clone().unwrap();
        let (now, hour) = (Instant::now(), Duration::from_secs(3600));
        assert_eq!(still_allowed(&app, &s, &parent, now, hour, now), None);
        assert_eq!(still_allowed(&app, &s, &parent, now, hour, now - IDLE).as_deref(), Some("15 minutes without input"));
        assert_eq!(still_allowed(&app, &s, &parent, now, Duration::ZERO, now).as_deref(), Some("session time limit reached"));
        app.db.set_role(id, "viewer").unwrap();
        assert_eq!(still_allowed(&app, &s, &parent, now, hour, now).as_deref(), Some("terminal permission removed"));
        app.sessions.drop_elevation(&web);
        assert_eq!(still_allowed(&app, &s, &parent, now, hour, now).as_deref(), Some("you locked elevated mode"));
        app.sessions.delete(&web);
        assert_eq!(still_allowed(&app, &s, &parent, now, hour, now).as_deref(), Some("your admin page session ended"));
        app.db.set_setting("terminal.enabled", "0").unwrap();
        assert_eq!(still_allowed(&app, &s, &parent, now, hour, now).as_deref(), Some("the terminal was turned off"));
    }

    #[test]
    fn accounts_and_picks() {
        let (app, _rx) = crate::tests::test_app();
        assert_eq!((users(&app), user(&app)), (vec![], String::new()));
        app.db.set_setting("terminal.user", "pi  root pi").unwrap();
        assert_eq!(users(&app), ["pi", "root"], "each once, in order");
        assert_eq!(user(&app), "pi");
        let on = users(&app);
        assert_eq!(pick(&on, None).unwrap(), "pi");
        assert_eq!(pick(&on, Some("")).unwrap(), "pi");
        assert_eq!(pick(&on, Some("root")).unwrap(), "root");
        assert_eq!(pick(&on, Some("bob")).unwrap_err(), "the web terminal is not turned on for bob");
        assert!(pick(&[], None).is_err());
    }
}
