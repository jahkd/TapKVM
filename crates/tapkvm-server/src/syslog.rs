//! Optional remote syslog forwarding (G18): every operational log event
//! (including audit lines and netd events) is sent as an RFC 5424 message over
//! UDP to `syslog.target` (`host:port`, default port 514). This gives long log
//! retention on another machine without any SD-card writes on the Pi.
//!
//! UDP is fire-and-forget by design: forwarding can never slow or block the
//! server, and messages are lost while the network is down (the local RAM log
//! still has them).

use crate::app::App;
use crate::events::Event;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// syslog facility `local0` (16).
const FACILITY: u8 = 16;
/// Keep datagrams below common MTU-safe limits.
const MAX_LEN: usize = 1400;
/// The log server can get another address: look its name up again this often.
const LOOK_UP_EVERY: Duration = Duration::from_secs(300);
/// The pause after a lookup that failed.
const RETRY: Duration = Duration::from_secs(60);
const LOOK_UP_LIMIT: Duration = Duration::from_secs(10);

fn severity(level: &str) -> u8 {
    match level {
        "error" => 3,
        "warn" => 4,
        "info" => 6,
        _ => 7,
    }
}

fn level_rank(l: &str) -> u8 {
    match l {
        "error" => 3,
        "warn" => 2,
        "info" => 1,
        _ => 0,
    }
}

/// One RFC 5424 message: `<PRI>1 TIMESTAMP HOST APP PROCID MSGID - MSG`.
pub fn format(e: &Event, host: &str) -> String {
    let pri = FACILITY * 8 + severity(&e.level);
    let clean = |s: &str, max: usize| -> String {
        let v: String = s.chars().filter(|c| c.is_ascii_graphic()).take(max).collect();
        if v.is_empty() { "-".into() } else { v }
    };
    let msg: String = e.message.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut out = format!(
        "<{pri}>1 {} {} tapkvm-server {} {} - {}",
        crate::events::fmt_ts(e.ts),
        clean(host, 255),
        std::process::id(),
        clean(&e.source, 32),
        msg
    );
    if out.len() > MAX_LEN {
        let mut cut = MAX_LEN;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    out
}

/// `host:port`, `host` (port 514) or `[v6]:port`. Returns the string to resolve.
pub fn normalize_target(t: &str) -> Result<String, String> {
    let t = t.trim();
    if t.is_empty() {
        return Ok(String::new());
    }
    if t.chars().any(|c| c.is_control() || c == ' ' || c == '/') {
        return Err("syslog target: use host or host:port".into());
    }
    let bad = || "syslog target: use host or host:port (port 1–65535)".to_string();
    if t.starts_with('[') {
        let port = crate::lists::host_port(t).map_err(|_| bad())?;
        return Ok(if port.is_some() { t.into() } else { format!("{t}:514") });
    }
    match t.matches(':').count() {
        0 | 1 => {
            let port = crate::lists::host_port(t).map_err(|_| bad())?;
            Ok(if port.is_some() { t.into() } else { format!("{t}:514") })
        }
        _ if t.parse::<std::net::Ipv6Addr>().is_ok() => Ok(format!("[{t}]:514")), // bare IPv6
        _ => Err(bad()),
    }
}

/// Background task: forward events at or above `syslog.min_level` (default `info`).
pub async fn run(app: Arc<App>) {
    run_with(app, LOOK_UP_EVERY, RETRY, |t| async move { tokio::net::lookup_host(&t).await.ok().and_then(|mut a| a.next()) }).await
}

/// Where the messages go now.
struct Out {
    /// The setting that this is for.
    target: String,
    sock: tokio::net::UdpSocket,
    addr: SocketAddr,
}

impl Out {
    async fn new(target: &str, addr: SocketAddr) -> Option<Self> {
        let bind = if addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
        Some(Self { target: target.into(), sock: tokio::net::UdpSocket::bind(bind).await.ok()?, addr })
    }

    async fn send(&self, msg: &str) -> bool {
        self.sock.send_to(msg.as_bytes(), self.addr).await.is_ok()
    }
}

/// The name is looked up again after `every`, when the box has another address (D192),
/// and after a send error. A lookup that fails keeps the last address of this target;
/// the next one waits for `retry`.
async fn run_with<F, R>(app: Arc<App>, every: Duration, retry: Duration, look_up: F)
where
    F: Fn(String) -> R,
    R: Future<Output = Option<SocketAddr>>,
{
    let mut rx = app.events.subscribe();
    let mut moved = app.addresses.moved.subscribe();
    let mut out: Option<Out> = None;
    // The last lookup: for which target, when, and if it gave an address.
    let mut last: Option<(String, Instant, bool)> = None;
    loop {
        let e = match rx.recv().await {
            Ok(e) => e,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let target = app.db.setting("syslog.target").ok().flatten().unwrap_or_default();
        if target.is_empty() {
            (out, last) = (None, None);
            continue;
        }
        let min = app.db.setting("syslog.min_level").ok().flatten().unwrap_or_else(|| "info".into());
        if level_rank(&e.level) < level_rank(&min) || e.source == "syslog" {
            continue;
        }
        let Ok(norm) = normalize_target(&target) else { continue };
        if out.as_ref().is_some_and(|o| o.target != target) {
            out = None;
        }
        let msg = format(&e, &crate::config::hostname());
        // Two rounds at most: the second one after a send error.
        let mut failed = false;
        loop {
            let due = moved.has_changed().unwrap_or(false)
                || last.as_ref().is_none_or(|(t, at, found)| *t != target || at.elapsed() >= if *found && !failed { every } else { retry });
            if due {
                moved.mark_unchanged();
                let addr = tokio::time::timeout(LOOK_UP_LIMIT, look_up(norm.clone())).await.ok().flatten();
                last = Some((target.clone(), Instant::now(), addr.is_some()));
                match addr {
                    Some(a) => out = Out::new(&target, a).await.or(out),
                    None => tracing::warn!(target: "syslog", "cannot resolve syslog target {norm}"),
                }
            } else if failed {
                break;
            }
            let Some(o) = &out else { break };
            if o.send(&msg).await || failed {
                break;
            }
            failed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(level: &str, msg: &str) -> Event {
        Event { ts: 1_780_000_000_123, level: level.into(), source: "input".into(), message: msg.into() }
    }

    #[test]
    fn rfc5424_format() {
        let s = format(&ev("error", "HDMI lost\nsecond line"), "tapkvm pi");
        assert!(s.starts_with("<131>1 2026-"), "{s}"); // local0.err = 16*8+3
        assert!(s.contains(" tapkvmpi tapkvm-server "), "spaces removed from host: {s}");
        assert!(s.ends_with(" input - HDMI lost second line"), "{s}");
        assert!(format(&ev("info", "x"), "h").starts_with("<134>1 "));
        let long = format(&ev("warn", &"é".repeat(2000)), "h");
        assert!(long.len() <= MAX_LEN);
    }

    #[test]
    fn targets() {
        assert_eq!(normalize_target("logs.lan").unwrap(), "logs.lan:514");
        assert_eq!(normalize_target("10.0.0.5:5514").unwrap(), "10.0.0.5:5514");
        assert_eq!(normalize_target("fd00::5").unwrap(), "[fd00::5]:514");
        assert_eq!(normalize_target("[fd00::5]:6514").unwrap(), "[fd00::5]:6514");
        assert_eq!(normalize_target("").unwrap(), "");
        assert!(normalize_target("host:notaport").is_err());
        assert!(normalize_target("udp://x").is_err());
        // Item 13: a host and a real port.
        for bad in ["logs.lan:0", ":514", "[]:514", "[]", "[fd00::5]:0", "[fd00::5]:x"] {
            assert!(normalize_target(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn forwards_events_over_udp() {
        let (app, _rx) = crate::tests::test_app();
        let rx_sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = rx_sock.local_addr().unwrap().port();
        app.db.set_setting("syslog.target", &format!("127.0.0.1:{port}")).unwrap();
        app.db.set_setting("syslog.min_level", "warn").unwrap();
        tokio::spawn(run(app.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        app.events.push(ev("info", "not forwarded"));
        app.events.push(ev("warn", "forwarded warning"));
        let mut buf = [0u8; 2048];
        let n = tokio::time::timeout(Duration::from_secs(3), rx_sock.recv(&mut buf)).await.expect("datagram").unwrap();
        let s = String::from_utf8_lossy(&buf[..n]);
        assert!(s.starts_with("<132>1 ") && s.ends_with("forwarded warning"), "{s}");
    }

    /// A name server for the tests: its answer can change, and it counts the questions.
    #[derive(Clone, Default)]
    struct Names(Arc<std::sync::Mutex<(Option<SocketAddr>, u32)>>);
    impl Names {
        fn set(&self, a: Option<SocketAddr>) {
            self.0.lock().unwrap().0 = a;
        }
        fn asked(&self) -> u32 {
            self.0.lock().unwrap().1
        }
        fn start(&self, app: &Arc<App>, every: Duration, retry: Duration) {
            let n = self.clone();
            app.db.set_setting("syslog.target", "logs.lan").unwrap();
            tokio::spawn(run_with(app.clone(), every, retry, move |_| {
                let mut s = n.0.lock().unwrap();
                s.1 += 1;
                std::future::ready(s.0)
            }));
        }
    }

    async fn log_server() -> (tokio::net::UdpSocket, SocketAddr) {
        let s = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let a = s.local_addr().unwrap();
        (s, a)
    }

    async fn gets(s: &tokio::net::UdpSocket, what: &str) -> bool {
        let mut buf = [0u8; 2048];
        match tokio::time::timeout(Duration::from_millis(1500), s.recv(&mut buf)).await {
            Ok(n) => String::from_utf8_lossy(&buf[..n.unwrap()]).ends_with(what),
            Err(_) => false,
        }
    }

    const LONG: Duration = Duration::from_secs(3600);
    const NONE: Duration = Duration::ZERO;

    /// D192: the log server got another address. After the interval the name is looked
    /// up again; while the lookup fails, the last address stays in use.
    #[tokio::test]
    async fn the_name_is_looked_up_again_and_a_failure_keeps_the_address() {
        let (app, _rx) = crate::tests::test_app();
        let ((old, a), (new, b)) = (log_server().await, log_server().await);
        let names = Names::default();
        names.set(Some(a));
        names.start(&app, NONE, NONE);
        tokio::time::sleep(Duration::from_millis(50)).await;
        app.events.push(ev("info", "one"));
        assert!(gets(&old, "one").await);
        names.set(None);
        app.events.push(ev("info", "two"));
        assert!(gets(&old, "two").await, "a failed lookup keeps the old address");
        names.set(Some(b));
        app.events.push(ev("info", "three"));
        assert!(gets(&new, "three").await, "the new address is used");
    }

    #[tokio::test]
    async fn an_address_change_of_the_box_looks_the_name_up_at_once() {
        let (app, _rx) = crate::tests::test_app();
        let ((old, a), (new, b)) = (log_server().await, log_server().await);
        let names = Names::default();
        names.set(Some(a));
        names.start(&app, LONG, LONG);
        tokio::time::sleep(Duration::from_millis(50)).await;
        for m in ["one", "two"] {
            app.events.push(ev("info", m));
            assert!(gets(&old, m).await);
        }
        assert_eq!(names.asked(), 1, "not for each message");
        names.set(Some(b));
        app.addresses.moved.send_modify(|n| *n += 1);
        app.events.push(ev("info", "three"));
        assert!(gets(&new, "three").await);
        assert_eq!(names.asked(), 2);
    }

    /// Sending fails (no datagram can go to port 0): look up again and send the same event.
    #[tokio::test]
    async fn a_send_error_looks_the_name_up_again() {
        let (app, _rx) = crate::tests::test_app();
        let (good, a) = log_server().await;
        let names = Names::default();
        names.set(Some("127.0.0.1:0".parse().unwrap()));
        names.start(&app, LONG, Duration::from_millis(200));
        tokio::time::sleep(Duration::from_millis(50)).await;
        app.events.push(ev("info", "one"));
        app.events.push(ev("info", "two"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(names.asked(), 1, "not for each failure");
        names.set(Some(a));
        tokio::time::sleep(Duration::from_millis(250)).await;
        app.events.push(ev("info", "three"));
        assert!(gets(&good, "three").await, "the event that failed is sent to the new address");
    }
}
