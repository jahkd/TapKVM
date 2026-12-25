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
//! A tunnel that leads to another certificate is kept apart from one that does
//! not answer ([`tunnel_mismatch`]): the tunnel's host name is the box's own, so
//! the app warns about a changed certificate (D41) instead of trying for ever.
//!
//! The apps register each box once ([`register`]) and ask [`address`] before
//! every connection; everything else (HTTPS, the stream, the pin) stays as it is.

use crate::forward::{Forwarder, tunnel_url};
use crate::schedule::Schedule;
use std::collections::HashMap;
use std::net::SocketAddr;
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
    // The tunnel's forwarder when its last check found another certificate.
    mismatch: Option<Arc<Forwarder>>,
    // How to know the box again at another address (D192): its certificate's SHA-256,
    // the addresses it was at or says it has, and where it was found.
    fp: String,
    also: Vec<String>,
    moved: Option<String>,
    // The box is saved by a name that leads nowhere now (D193).
    name_gone: bool,
    // The last search without a result, and how many there were one after the other.
    missed: Option<(Instant, u32)>,
    // One check at a time: the others wait for its result, also when it is "nowhere".
    asking: Arc<tokio::sync::Mutex<()>>,
    nowhere: Option<Instant>,
}

impl Box_ {
    fn new(tunnel: Option<String>, pinned: Arc<rustls::ClientConfig>) -> Self {
        Box_ {
            tunnel,
            pinned,
            way: None,
            fwd: None,
            mismatch: None,
            fp: String::new(),
            also: vec![],
            moved: None,
            name_gone: false,
            missed: None,
            asking: Default::default(),
            nowhere: None,
        }
    }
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
        // What is known about where the box is does not depend on its tunnel.
        old => {
            let mut new = Box_::new(tunnel, pinned);
            if let Some(o) = old {
                (new.fp, new.also, new.moved) = (std::mem::take(&mut o.fp), std::mem::take(&mut o.also), o.moved.take());
                (new.name_gone, new.missed, new.asking) = (o.name_gone, o.missed, o.asking.clone());
            }
            m.insert(private.to_string(), new);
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
        m.insert(private.to_string(), Box_::new(Some(ws_url.to_string()), pinned));
    });
}

/// Looks on this network for the box with this certificate (SHA-256, lowercase hex) and
/// returns the addresses (`ip:port`) that claim it. It can block for some seconds. What it
/// returns is only a claim: the pinned handshake decides. `true`: listen for the full time,
/// also after a first claim (that one was false).
pub type Finder = Arc<dyn Fn(&str, bool) -> Vec<String> + Send + Sync>;

static FINDER: Mutex<Option<Finder>> = Mutex::new(None);

/// The app's search of the network (mDNS). Without one, only known addresses are tried.
pub fn set_finder(f: Finder) {
    *FINDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
}

/// After [`register`]: the box's certificate and its other addresses, to find it again
/// when the router gave it another address (D192).
pub fn identify(private: &str, fp: &str, also: &[String]) {
    with(|m| {
        if let Some(b) = m.get_mut(private) {
            let fp = hex(fp);
            if b.fp != fp {
                // Another box is saved at this address now.
                (b.moved, b.way, b.missed) = (None, None, None);
            }
            (b.fp, b.also) = (fp, also.to_vec());
        }
    });
}

fn hex(fp: &str) -> String {
    fp.replace(':', "").to_ascii_lowercase()
}

/// The new address of a box that is no longer at its saved private address, for the app to
/// save. `None` when the saved one can still be right somewhere: a public address, or a name
/// that leads to an address.
pub fn moved(private: &str, fp: &str) -> Option<String> {
    let ip = private.parse::<SocketAddr>().ok();
    with(|m| {
        let b = m.get(private).filter(|b| !b.fp.is_empty() && b.fp == hex(fp))?;
        let replace = ip.map_or(b.name_gone, |a| crate::first_contact::is_private(a.ip()));
        b.moved.clone().filter(|_| replace)
    })
}

/// How many claimed addresses are tried at one time, and in one search.
const MAX_CLAIMS: usize = 8;
const MAX_TRIED: usize = 64;

/// Of these addresses, the ones an app may try and keep: `ip:port` on a private network, each
/// one once, a few at most.
pub fn private_addresses(claims: &[String]) -> Vec<String> {
    let mut v = private_only(claims);
    v.truncate(MAX_CLAIMS);
    v
}

fn private_only(claims: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in claims.iter().filter_map(|a| a.parse::<SocketAddr>().ok()) {
        let text = a.to_string();
        if crate::first_contact::is_private(a.ip()) && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// The claims to try for the box saved at `private`. An address of this computer counts only
/// for a box on this computer: a claim must not lead the app to other programs here.
fn claims_for(private: &str, claims: &[String]) -> Vec<String> {
    let here = |a: &str| a.parse::<SocketAddr>().is_ok_and(|a| a.ip().is_loopback());
    // Tests have their stand-in boxes on this computer, also the ones saved by a name.
    let local = here(private) || host_of(private) == "localhost" || (cfg!(test) && private.parse::<SocketAddr>().is_err());
    let mut v = private_only(claims);
    v.retain(|a| local || !here(a));
    v.truncate(MAX_TRIED);
    v
}

/// The first of `claims` where the pinned certificate answers. Only IP addresses of private
/// networks are tried, so that a claim never leads the app to the internet. A few at a time:
/// one device with many false claims does not keep the box out.
async fn first_pinned(private: &str, claims: &[String], not: &[&str], pinned: &Arc<rustls::ClientConfig>) -> Option<String> {
    use futures_util::StreamExt;
    let mut claims = claims_for(private, claims);
    claims.retain(|a| !not.contains(&a.as_str()));
    let tries = claims.into_iter().map(|a| async move { probe(&a, pinned.clone()).await.then_some(a) });
    let mut tries = std::pin::pin!(futures_util::stream::iter(tries).buffer_unordered(MAX_CLAIMS).filter_map(std::future::ready));
    tries.next().await
}

/// Search this network for the certificate `fp`.
async fn search_network(private: &str, fp: &str, not: &[&str], pinned: &Arc<rustls::ClientConfig>, find: Finder) -> Option<String> {
    for full in [false, true] {
        let (f, key) = (find.clone(), fp.to_string());
        let claims = tokio::task::spawn_blocking(move || f(&key, full)).await.unwrap_or_default();
        if claims.is_empty() {
            return None;
        }
        if let Some(at) = first_pinned(private, &claims, not, pinned).await {
            return Some(at);
        }
    }
    None
}

/// Look for a box that does not answer at its address: at its other known addresses, then
/// on this network by its certificate (`search`). The address is kept as its new one.
async fn locate(private: &str, search: bool) -> Option<String> {
    let (fp, also, here, pinned) = with(|m| m.get(private).map(|b| (b.fp.clone(), b.also.clone(), b.moved.clone(), b.pinned.clone())))?;
    if fp.is_empty() {
        return None;
    }
    let tried = [private, here.as_deref().unwrap_or(private)];
    let mut at = first_pinned(private, &also, &tried, &pinned).await;
    let finder = FINDER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if at.is_none()
        && search
        && let Some(f) = finder
    {
        at = search_network(private, &fp, &tried, &pinned, f).await;
        if at.is_none() {
            with(|m| {
                if let Some(b) = m.get_mut(private) {
                    b.missed = Some((Instant::now(), b.missed.map_or(1, |x| x.1 + 1)));
                }
            });
        }
    }
    let at = at?;
    let name_gone = private.parse::<SocketAddr>().is_err() && tokio::net::lookup_host(private).await.is_err();
    log::info!("tapkvm-reach: a box has a new address on the private network");
    log::debug!("tapkvm-reach: {private} is now at {at}");
    set_moved(private, &fp, Some(at.clone()), name_gone).then_some(at)
}

/// How long after a search without a result the next one can start: 5 s, then twice as long
/// each time, 40 s at most. The known addresses are tried each time.
fn search_due(private: &str) -> bool {
    with(|m| m.get(private).and_then(|b| b.missed)).is_none_or(|(at, n)| at.elapsed() >= Duration::from_secs(5 << (n - 1).min(3)))
}

/// Keep where the box with the certificate `fp` is; `false` when another one is saved now.
fn set_moved(private: &str, fp: &str, at: Option<String>, name_gone: bool) -> bool {
    with(|m| {
        let Some(b) = m.get_mut(private).filter(|b| b.fp == hex(fp)) else { return false };
        (b.moved, b.name_gone, b.missed) = (at.clone(), name_gone, None);
        // The box is there now, so an earlier result that led away from there is old.
        if let Some(there) = at.filter(|a| a != private).and_then(|a| m.get_mut(&a)).filter(|b| b.fp == hex(fp)) {
            there.moved = None;
        }
        true
    })
}

/// Where the box answers on the private network, of the addresses in use: its saved one, or
/// the one where it was found before. The saved one is preferred, but not waited for.
async fn answers(private: &str, pinned: &Arc<rustls::ClientConfig>) -> Option<String> {
    let (fp, moved) = with(|m| m.get(private).map(|b| (b.fp.clone(), b.moved.clone())))?;
    let Some(new) = moved else {
        return probe(private, pinned.clone()).await.then(|| private.to_string());
    };
    let at = new.clone();
    let mut saved = std::pin::pin!(probe(private, pinned.clone()));
    let mut found = std::pin::pin!(probe(&at, pinned.clone()));
    let (back, there) = tokio::select! {
        s = &mut saved => (s, !s && found.await),
        f = &mut found => {
            let grace = if f { Duration::from_millis(200) } else { PROBE_TIMEOUT };
            (tokio::time::timeout(grace, &mut saved).await.unwrap_or(false), f)
        }
    };
    if back {
        set_moved(private, &fp, None, false);
        return Some(private.to_string());
    }
    there.then_some(new)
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

/// The tunnel of the box leads to another certificate: the local address of its
/// forwarder, where the app's own pinned connection shows which certificate it is
/// (for the warning of D41). `None` when the tunnel answered with the pinned
/// certificate, did not answer, or was not checked. Set by [`address`].
pub fn tunnel_mismatch(private: &str) -> Option<String> {
    with(|m| m.get(private).and_then(|b| b.mismatch.as_ref().map(|f| f.addr().to_string())))
}

/// Did the box answer on its private address, with its pinned certificate, within PROBE_TIMEOUT?
pub async fn probe(private: &str, pinned: Arc<rustls::ClientConfig>) -> bool {
    handshake(private, pinned, PROBE_TIMEOUT).await == Handshake::Pinned
}

/// How a pinned TLS handshake ended.
#[derive(Debug, PartialEq, Eq)]
enum Handshake {
    /// The pinned certificate.
    Pinned,
    /// A TLS server answered with a certificate the pin refuses.
    OtherCertificate,
    /// No answer, a closed connection or a time-out.
    NoAnswer,
}

/// A TLS handshake with the pinned certificate at `host_port` within `limit`.
async fn handshake(host_port: &str, pinned: Arc<rustls::ClientConfig>, limit: Duration) -> Handshake {
    let host = host_of(host_port).trim_start_matches('[').trim_end_matches(']').to_string();
    let Ok(name) = rustls::pki_types::ServerName::try_from(host) else { return Handshake::NoAnswer };
    let attempt = async {
        let Ok(tcp) = tokio::net::TcpStream::connect(host_port).await else { return Handshake::NoAnswer };
        match tokio_rustls::TlsConnector::from(pinned).connect(name, tcp).await {
            Ok(_) => Handshake::Pinned,
            Err(e) if refused_certificate(&e) => Handshake::OtherCertificate,
            Err(_) => Handshake::NoAnswer,
        }
    };
    tokio::time::timeout(limit, attempt).await.unwrap_or(Handshake::NoAnswer)
}

/// The handshake failed because the certificate verifier refused the
/// certificate. The apps' pin verifiers return `General` or `InvalidCertificate`;
/// a closed or broken connection is an I/O error with no rustls error in it.
fn refused_certificate(e: &std::io::Error) -> bool {
    matches!(
        e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()),
        Some(rustls::Error::General(_) | rustls::Error::InvalidCertificate(_))
    )
}

/// The address to connect to now (`host:port`) and which way it is. A box with no
/// tunnel is always reached on the private network: at its saved address, or at the one
/// where its certificate answers now ([`identify`], D192).
pub async fn address(private: &str) -> (String, Way) {
    let Some(asking) = with(|m| m.get(private).map(|b| b.asking.clone())) else {
        return (private.to_string(), Way::Private);
    };
    let came = Instant::now();
    let _one = asking.lock().await;
    let as_saved = || {
        with(|m| m.get_mut(private).map(|b| b.nowhere = Some(Instant::now())));
        (private.to_string(), Way::Private)
    };
    if with(|m| m.get(private).and_then(|b| b.nowhere)).is_some_and(|t| t >= came) {
        return (private.to_string(), Way::Private);
    }
    let Some((tunnel, pinned, known, fresh)) = with(|m| {
        m.get(private).map(|b| {
            let fresh = match b.way {
                Some((Way::Private, t)) if t.elapsed() < PRIVATE_FRESH => {
                    Some((b.moved.clone().unwrap_or_else(|| private.to_string()), Way::Private))
                }
                Some((Way::Tunnel, _)) => b.fwd.as_ref().map(|f| (f.addr().to_string(), Way::Tunnel)),
                _ => None,
            };
            (b.tunnel.clone(), b.pinned.clone(), !b.fp.is_empty(), fresh)
        })
    }) else {
        return as_saved();
    };
    if tunnel.is_none() && !known {
        return as_saved();
    }
    if let Some(f) = fresh {
        return f;
    }
    let private_at = |at: String| {
        set_mismatch(private, None);
        set(private, Way::Private, None);
        (at, Way::Private)
    };
    if let Some(at) = answers(private, &pinned).await {
        return private_at(at);
    }
    // Not where it was. The network is searched, and the tunnel starts a little later: at home
    // the box itself is faster than the internet, and away the search must not hold up the app.
    let mut search = std::pin::pin!(locate(private, search_due(private)));
    let Some(tunnel) = tunnel else {
        return search.await.map_or_else(as_saved, private_at);
    };
    let found = tokio::time::timeout(HEAD_START, &mut search).await;
    if let Ok(Some(at)) = found {
        return private_at(at);
    }
    let searched = found.is_ok();
    let mut through = std::pin::pin!(through_tunnel(private, tunnel, pinned));
    if searched {
        return through.await.unwrap_or_else(as_saved);
    }
    tokio::select! {
        at = &mut search => match at {
            Some(at) => private_at(at),
            None => through.await.unwrap_or_else(as_saved),
        },
        t = &mut through => match t {
            Some(t) => t,
            None => search.await.map_or_else(as_saved, private_at),
        },
    }
}

/// How long the search of the network has before the tunnel is tried too.
const HEAD_START: Duration = Duration::from_millis(1500);

/// The box behind its tunnel, with its own certificate; `None` when the tunnel is not used.
async fn through_tunnel(private: &str, tunnel: String, pinned: Arc<rustls::ClientConfig>) -> Option<(String, Way)> {
    let existing = with(|m| m.get(private).and_then(|b| b.fwd.clone()).filter(|f| f.url() == tunnel));
    let fwd = match existing {
        Some(f) => f,
        None => match Forwarder::start(&tunnel).await {
            Ok(f) => Arc::new(f),
            Err(e) => {
                log::warn!("tapkvm-reach: no tunnel forwarder ({:?})", e.kind());
                log::debug!("tapkvm-reach: no tunnel forwarder for {private}: {e}");
                set_mismatch(private, None);
                return None;
            }
        },
    };
    let a = fwd.addr();
    // The box behind the tunnel, with its own certificate, or the tunnel is not used.
    match handshake(&a.to_string(), pinned, TUNNEL_PROBE_TIMEOUT).await {
        Handshake::Pinned => {}
        Handshake::OtherCertificate => {
            log::warn!("tapkvm-reach: the tunnel of a box presents another certificate: not used");
            log::debug!("tapkvm-reach: the tunnel of {private} presents another certificate");
            set_mismatch(private, Some(fwd));
            return None;
        }
        Handshake::NoAnswer => {
            log::warn!("tapkvm-reach: a box answers neither on the private network nor through its tunnel");
            log::debug!("tapkvm-reach: {private} answers neither on the private network nor through its tunnel");
            set_mismatch(private, None);
            return None;
        }
    }
    set_mismatch(private, None);
    set(private, Way::Tunnel, Some(fwd));
    log::info!("tapkvm-reach: a box does not answer on the private network: using its tunnel");
    log::debug!("tapkvm-reach: {private} does not answer on the private network: using its tunnel");
    Some((a.to_string(), Way::Tunnel))
}

fn set_mismatch(private: &str, fwd: Option<Arc<Forwarder>>) {
    with(|m| {
        if let Some(b) = m.get_mut(private) {
            b.mismatch = fwd;
        }
    });
}

pub(crate) fn set(private: &str, way: Way, fwd: Option<Arc<Forwarder>>) {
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
/// caller then reconnects (the stream picks the private network). It also looks for a new
/// address of the box, with a search at the first tries and then at each fourth: away from
/// home there is nothing to find. Never returns for a box without a tunnel.
pub async fn wait_for_private(private: &str) {
    let Some(pinned) = with(|m| m.get(private).filter(|b| b.tunnel.is_some()).map(|b| b.pinned.clone())) else {
        return std::future::pending().await;
    };
    let mut s = Schedule::new(Instant::now());
    let mut tries = 0u32;
    loop {
        tokio::time::sleep_until(s.next().into()).await;
        let search = tries < 4 || tries.is_multiple_of(4);
        tries += 1;
        let ok = answers(private, &pinned).await.is_some() || locate(private, search).await.is_some();
        if s.result(ok, Instant::now()) {
            log::info!("tapkvm-reach: a box answers on the private network again: moving back");
            log::debug!("tapkvm-reach: {private} answers on the private network again: moving back");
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
