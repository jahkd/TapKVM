//! Which way an app reaches a box (D159): the private network first; the tunnel
//! when the private network does not answer within [`PROBE_TIMEOUT`]; and back to
//! the private network as soon as it answers again ([`wait_for_private`], on the
//! [`Schedule`]).
//!
//! "Answers" means the box's pinned certificate completed a TLS handshake, not
//! just an open port: another network can use the same private address (a hotel's
//! 192.168.1.10), and that must lead to the tunnel, never to a certificate warning.
//! The tunnel is checked the same way before it is used: one that does not answer
//! within [`TUNNEL_PROBE_TIMEOUT`], or leads to another certificate, is not taken.
//!
//! The apps register each box once ([`register`]) and ask [`address`] before
//! every connection; everything else (HTTPS, the stream, the pin) stays as it is.

use crate::forward::{Forwarder, tunnel_url};
use crate::schedule::Schedule;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the private network may take to answer before the tunnel is used.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the tunnel may take to complete the pinned handshake before it is
/// not used (the internet and Cloudflare's edge are slower than a LAN).
pub const TUNNEL_PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a private-network answer is trusted before asking again.
pub const PRIVATE_FRESH: Duration = Duration::from_secs(15);

/// The way to a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// The box's own address (LAN, Wi-Fi, VPN).
    Private,
    /// Cloudflare's tunnel, end to end encrypted.
    Tunnel,
}

impl Way {
    /// For the status line.
    pub fn label(self) -> &'static str {
        match self {
            Way::Private => "private network",
            Way::Tunnel => "internet (encrypted end to end)",
        }
    }
}

struct Box_ {
    tunnel: Option<String>,
    pinned: Arc<rustls::ClientConfig>,
    // The way chosen, when, and the tunnel's forwarder while it is used.
    way: Option<(Way, Instant)>,
    fwd: Option<Arc<Forwarder>>,
}

static BOXES: Mutex<Option<HashMap<String, Box_>>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut HashMap<String, Box_>) -> T) -> T {
    f(BOXES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// Tell the router about a box: its private address, its tunnel's hostname (if
/// the box has one) and the TLS settings pinned to its certificate. Again with
/// new values replaces them (the tunnel's forwarder is restarted when it changed).
pub fn register(private: &str, tunnel: Option<&str>, pinned: Arc<rustls::ClientConfig>) {
    #[cfg(feature = "test-support")]
    if LOCAL.lock().unwrap_or_else(|e| e.into_inner()).contains(private) {
        return; // a test's stand-in tunnel stays
    }
    let tunnel = tunnel.and_then(tunnel_url);
    with(|m| match m.get_mut(private) {
        Some(b) if b.tunnel == tunnel => b.pinned = pinned,
        _ => {
            m.insert(private.to_string(), Box_ { tunnel, pinned, way: None, fwd: None });
        }
    });
}

#[cfg(feature = "test-support")]
static LOCAL: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());

/// For other crates' tests (feature `test-support`): a `ws://` tunnel on this
/// computer in place of `wss://<host>/e2e`. Anything else is refused.
#[cfg(feature = "test-support")]
pub fn register_local_tunnel(private: &str, ws_url: &str, pinned: Arc<rustls::ClientConfig>) {
    assert!(ws_url.starts_with("ws://127.0.0.1:"), "only a tunnel on this computer: {ws_url}");
    LOCAL.lock().unwrap_or_else(|e| e.into_inner()).insert(private.to_string());
    with(|m| {
        m.insert(private.to_string(), Box_ { tunnel: Some(ws_url.to_string()), pinned, way: None, fwd: None });
    });
}

/// Whether the box has a tunnel registered.
pub fn has_tunnel(private: &str) -> bool {
    with(|m| m.get(private).is_some_and(|b| b.tunnel.is_some()))
}

/// The way last chosen for a box, if any.
pub fn current(private: &str) -> Option<Way> {
    with(|m| m.get(private).and_then(|b| b.way.map(|w| w.0)))
}

/// A connection failed: the next [`address`] looks again.
pub fn forget(private: &str) {
    with(|m| {
        if let Some(b) = m.get_mut(private) {
            b.way = None;
        }
    });
}

/// Did the box answer on its private address, with its pinned certificate, within PROBE_TIMEOUT?
pub async fn probe(private: &str, pinned: Arc<rustls::ClientConfig>) -> bool {
    handshake(private, pinned, PROBE_TIMEOUT).await
}

/// A TLS handshake with the pinned certificate at `host_port` within `limit`.
async fn handshake(host_port: &str, pinned: Arc<rustls::ClientConfig>, limit: Duration) -> bool {
    let host = host_of(host_port).trim_start_matches('[').trim_end_matches(']').to_string();
    let Ok(name) = rustls::pki_types::ServerName::try_from(host) else { return false };
    let attempt = async {
        let tcp = tokio::net::TcpStream::connect(host_port).await.ok()?;
        tokio_rustls::TlsConnector::from(pinned).connect(name, tcp).await.ok()
    };
    matches!(tokio::time::timeout(limit, attempt).await, Ok(Some(_)))
}

/// The address to connect to now (`host:port`) and which way it is. A box with no
/// tunnel is always reached on its private address, as before.
pub async fn address(private: &str) -> (String, Way) {
    let (tunnel, pinned, fresh) = match with(|m| {
        m.get(private).map(|b| {
            let fresh = match b.way {
                Some((Way::Private, t)) if t.elapsed() < PRIVATE_FRESH => Some(Way::Private),
                Some((Way::Tunnel, _)) => b.fwd.as_ref().map(|_| Way::Tunnel),
                _ => None,
            };
            (b.tunnel.clone(), b.pinned.clone(), fresh)
        })
    }) {
        Some((Some(t), p, f)) => (t, p, f),
        _ => return (private.to_string(), Way::Private),
    };
    match fresh {
        Some(Way::Private) => return (private.to_string(), Way::Private),
        Some(Way::Tunnel) => {
            if let Some(a) = with(|m| m.get(private).and_then(|b| b.fwd.as_ref().map(|f| f.addr()))) {
                return (a.to_string(), Way::Tunnel);
            }
        }
        None => {}
    }
    if probe(private, pinned.clone()).await {
        set(private, Way::Private, None);
        return (private.to_string(), Way::Private);
    }
    let existing = with(|m| m.get(private).and_then(|b| b.fwd.clone()).filter(|f| f.url() == tunnel));
    let fwd = match existing {
        Some(f) => f,
        None => match Forwarder::start(&tunnel).await {
            Ok(f) => Arc::new(f),
            Err(e) => {
                log::warn!("tapkvm-reach: no tunnel forwarder: {e}");
                return (private.to_string(), Way::Private);
            }
        },
    };
    let a = fwd.addr();
    // The box behind the tunnel, with its own certificate, or the tunnel is not used.
    if !handshake(&a.to_string(), pinned, TUNNEL_PROBE_TIMEOUT).await {
        log::warn!("tapkvm-reach: {private} answers neither on the private network nor through its tunnel");
        return (private.to_string(), Way::Private);
    }
    set(private, Way::Tunnel, Some(fwd));
    log::info!("tapkvm-reach: {private} does not answer on the private network: using its tunnel");
    (a.to_string(), Way::Tunnel)
}

fn set(private: &str, way: Way, fwd: Option<Arc<Forwarder>>) {
    with(|m| {
        if let Some(b) = m.get_mut(private) {
            b.way = Some((way, Instant::now()));
            if way == Way::Tunnel {
                b.fwd = fwd;
            }
        }
    });
}

/// While on the tunnel: returns when the box answers on its private network again
/// (twice in a row, on the [`Schedule`]), with the way set back to private. The
/// caller then reconnects (the stream picks the private network). Never returns
/// for a box without a tunnel.
pub async fn wait_for_private(private: &str) {
    let Some(pinned) = with(|m| m.get(private).filter(|b| b.tunnel.is_some()).map(|b| b.pinned.clone())) else {
        return std::future::pending().await;
    };
    let mut s = Schedule::new(Instant::now());
    loop {
        tokio::time::sleep_until(s.next().into()).await;
        let ok = probe(private, pinned.clone()).await;
        if s.result(ok, Instant::now()) {
            log::info!("tapkvm-reach: {private} answers on the private network again: moving back");
            set(private, Way::Private, None);
            return;
        }
    }
}

/// The host part of `host:port` (brackets kept for IPv6).
fn host_of(host_port: &str) -> &str {
    match host_port.rfind(':') {
        Some(i) if !host_port[i..].contains(']') => &host_port[..i],
        _ => host_port,
    }
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;
