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
use std::sync::Arc;
use std::time::Duration;

/// syslog facility `local0` (16).
const FACILITY: u8 = 16;
/// Keep datagrams below common MTU-safe limits.
const MAX_LEN: usize = 1400;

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
    let mut rx = app.events.subscribe();
    let host = crate::config::hostname();
    let mut sock: Option<(String, tokio::net::UdpSocket, std::net::SocketAddr)> = None;
    let mut last_resolve_fail: Option<std::time::Instant> = None;
    loop {
        let e = match rx.recv().await {
            Ok(e) => e,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let target = app.db.setting("syslog.target").ok().flatten().unwrap_or_default();
        if target.is_empty() {
            sock = None;
            continue;
        }
        let min = app.db.setting("syslog.min_level").ok().flatten().unwrap_or_else(|| "info".into());
        if level_rank(&e.level) < level_rank(&min) || e.source == "syslog" {
            continue;
        }
        if sock.as_ref().is_none_or(|(t, _, _)| *t != target) {
            if last_resolve_fail.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                continue;
            }
            let Ok(norm) = normalize_target(&target) else { continue };
            let addr = match tokio::net::lookup_host(&norm).await.ok().and_then(|mut a| a.next()) {
                Some(a) => a,
                None => {
                    last_resolve_fail = Some(std::time::Instant::now());
                    tracing::warn!(target: "syslog", "cannot resolve syslog target {norm}");
                    continue;
                }
            };
            let bind = if addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
            match tokio::net::UdpSocket::bind(bind).await {
                Ok(s) => sock = Some((target.clone(), s, addr)),
                Err(_) => continue,
            }
        }
        if let Some((_, s, addr)) = &sock {
            let _ = s.send_to(format(&e, &host).as_bytes(), addr).await;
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
}
