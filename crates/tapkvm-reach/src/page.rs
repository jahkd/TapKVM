//! The box's admin page on a loopback port (D185): the browser, or the page view in
//! the Android app, talks plain HTTP to 127.0.0.1, and each request goes to the box
//! over the TLS pinned to its certificate, on the way [`crate::route`] picks. So
//! there is no certificate warning, and the tunnel carries only what Cloudflare
//! cannot read.
//!
//! The port is open to every program on this device, so it trusts none of them:
//! - the link works once, for [`LINK_TTL`], and gives the browser a cookie that is
//!   good for this port only;
//! - the box's session stays in this proxy: the browser never sees it;
//! - the `Host` must be this port's (DNS rebinding), and a request that changes
//!   something or opens a WebSocket must come from this page (`Origin`). A browser
//!   counts every port of 127.0.0.1 as the same site, so the cookie is not enough.

use crate::route::{self, Way};
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::body::{Bytes, Incoming};
use hyper::client::conn::http1::SendRequest;
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the one-time link works.
pub const LINK_TTL: Duration = Duration::from_secs(60);
/// Browser connections at once (a browser opens six, and one for each WebSocket).
const MAX_CONNECTIONS: usize = 24;
/// Idle connections to the box that are kept for the next request.
const KEEP: usize = 4;
/// How long the box may take to accept a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

const REOPEN: &str = "This page was opened from the TapKVM app. Open it again from the app.";
const MOVED: &str = "The box is now reached over the internet. Open the admin page again from the TapKVM app.";

type Body = BoxBody<Bytes, hyper::Error>;
type Conn = SendRequest<Incoming>;

/// The one-time link's key.
#[derive(Clone)]
struct Link {
    key: String,
    made: Instant,
}

impl Link {
    fn new(key: String, made: Instant) -> Link {
        Link { key, made }
    }

    fn take(self, key: &str, now: Instant) -> bool {
        same(&self.key, key) && now.duration_since(self.made) < LINK_TTL
    }
}

/// Equal, in a time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// 256 random bits as hex.
fn secret() -> std::io::Result<String> {
    let mut b = [0u8; 32];
    let p = rustls::crypto::ring::default_provider();
    p.secure_random.fill(&mut b).map_err(|_| std::io::Error::other("no random numbers"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

struct Inner {
    at: SocketAddr,
    target: String,
    pinned: Arc<rustls::ClientConfig>,
    session: HeaderValue,
    opened: Way,
    cookie: String,
    link: Mutex<Option<Link>>,
    idle: Mutex<Vec<(String, Conn)>>,
    /// Dropped with the page: each open WebSocket watches it and ends too.
    open: tokio::sync::watch::Sender<()>,
}

/// A running proxy; it stops, with its connections, when dropped.
pub struct PageProxy {
    at: SocketAddr,
    link: String,
    task: tokio::task::AbortHandle,
}

impl Drop for PageProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl PageProxy {
    /// Serve the admin page of `target` (`host:port`, registered with [`route`]) with
    /// the box's page `session`, which was made on the way `opened`.
    pub async fn start(target: &str, pinned: Arc<rustls::ClientConfig>, session: String, opened: Way) -> std::io::Result<PageProxy> {
        let l = std::net::TcpListener::bind("127.0.0.1:0")?;
        l.set_nonblocking(true)?;
        let at = l.local_addr()?;
        let bad = |_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a session");
        let mut session = HeaderValue::from_str(&format!("tapkvm_session={session}")).map_err(bad)?;
        session.set_sensitive(true);
        let key = secret()?;
        let link = format!("http://{at}/open?k={key}");
        let inner = Arc::new(Inner {
            at,
            target: target.to_string(),
            pinned,
            session,
            opened,
            cookie: secret()?,
            link: Mutex::new(Some(Link::new(key, Instant::now()))),
            idle: Mutex::default(),
            open: tokio::sync::watch::channel(()).0,
        });
        let task = crate::forward::runtime().spawn(serve(l, inner)).abort_handle();
        Ok(PageProxy { at, link, task })
    }

    pub fn addr(&self) -> SocketAddr {
        self.at
    }

    /// The link to open, once. It is a secret for as long as it works: never log it.
    pub fn link(&self) -> &str {
        &self.link
    }
}

async fn serve(l: std::net::TcpListener, inner: Arc<Inner>) {
    let Ok(l) = tokio::net::TcpListener::from_std(l) else { return };
    // Dropped with this task: every connection ends with the page.
    let mut conns = tokio::task::JoinSet::new();
    loop {
        while conns.try_join_next().is_some() {}
        if conns.len() >= MAX_CONNECTIONS {
            conns.join_next().await;
            continue;
        }
        let Ok((s, _)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let inner = inner.clone();
        conns.spawn(async move {
            let svc = hyper::service::service_fn(move |r| {
                let inner = inner.clone();
                async move { Ok::<_, std::convert::Infallible>(inner.handle(r).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(s), svc).with_upgrades().await;
        });
    }
}

fn text(st: StatusCode, msg: &str) -> Response<Body> {
    // The page's scripts read `error`; a person who opens the address reads the same.
    let body = format!("{{\"error\":\"{msg}\"}}");
    let mut r = Response::new(Full::new(Bytes::from(body)).map_err(|e| match e {}).boxed());
    *r.status_mut() = st;
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn get<'a>(h: &'a HeaderMap, k: &str) -> Option<&'a str> {
    h.get(k).map(|v| v.to_str().unwrap_or("?"))
}

impl Inner {
    fn cookie_name(&self) -> String {
        format!("tapkvm_page_{}", self.at.port())
    }

    fn has_cookie(&self, h: &HeaderMap) -> bool {
        let name = self.cookie_name();
        let all = h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'));
        all.filter_map(|kv| kv.trim().split_once('=')).any(|(k, v)| k == name && same(v, &self.cookie))
    }

    /// Does the request come from this page itself?
    fn from_page(&self, r: &Request<Incoming>) -> bool {
        let h = r.headers();
        let own = format!("http://{}", self.at);
        let origin = get(h, "origin");
        if origin.is_some_and(|o| o != own) || get(h, "sec-fetch-site").is_some_and(|s| !matches!(s, "same-origin" | "none")) {
            return false;
        }
        let reads = matches!(*r.method(), Method::GET | Method::HEAD) && !h.contains_key(header::UPGRADE);
        reads || origin.is_some()
    }

    async fn handle(&self, r: Request<Incoming>) -> Response<Body> {
        let refused = || text(StatusCode::FORBIDDEN, REOPEN);
        if get(r.headers(), "host") != Some(self.at.to_string().as_str()) {
            return refused();
        }
        if r.uri().path() == "/open" {
            return self.enter(&r).unwrap_or_else(refused);
        }
        if !self.has_cookie(r.headers()) || !self.from_page(&r) || r.uri().path() == "/api/login" {
            return refused();
        }
        self.forward(r).await
    }

    /// The one-time link: a cookie for this port, then the page.
    fn enter(&self, r: &Request<Incoming>) -> Option<Response<Body>> {
        let key = r.uri().query()?.strip_prefix("k=")?;
        let mut slot = self.link.lock().unwrap_or_else(|e| e.into_inner());
        if !slot.clone()?.take(key, Instant::now()) {
            return None;
        }
        *slot = None;
        let cookie = format!("{}={}; HttpOnly; SameSite=Strict; Path=/", self.cookie_name(), self.cookie);
        let mut a = text(StatusCode::SEE_OTHER, "");
        a.headers_mut().insert(header::LOCATION, HeaderValue::from_static("/"));
        a.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
        a.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).ok()?);
        Some(a)
    }

    async fn forward(&self, mut r: Request<Incoming>) -> Response<Body> {
        let (at, way) = route::address(&self.target).await;
        // A page opened at home was opened without the check: the box refuses it here.
        if way == Way::Tunnel && self.opened == Way::Private {
            return text(StatusCode::SERVICE_UNAVAILABLE, MOVED);
        }
        let upgrade = r.headers().contains_key(header::UPGRADE);
        let browser = upgrade.then(|| hyper::upgrade::on(&mut r));
        let h = r.headers_mut();
        for k in [header::ORIGIN, header::REFERER, header::AUTHORIZATION] {
            h.remove(k);
        }
        h.insert(header::COOKIE, self.session.clone());
        if let Ok(v) = HeaderValue::from_str(&self.target) {
            h.insert(header::HOST, v);
        }
        if !upgrade {
            h.remove(header::CONNECTION);
        }
        let mut conn = match self.conn(&at).await {
            Ok(c) => c,
            Err(e) => {
                log::warn!("tapkvm-reach: the admin page: the box does not answer: {e}");
                route::forget(&self.target);
                return text(StatusCode::BAD_GATEWAY, "The box does not answer.");
            }
        };
        let mut a = match conn.send_request(r).await {
            Ok(a) => a,
            Err(e) => {
                log::warn!("tapkvm-reach: the admin page: {e}");
                route::forget(&self.target);
                return text(StatusCode::BAD_GATEWAY, "The connection to the box ended. Try again.");
            }
        };
        a.headers_mut().remove(header::SET_COOKIE);
        if a.status() == StatusCode::SWITCHING_PROTOCOLS {
            let the_box = hyper::upgrade::on(&mut a);
            if let Some(browser) = browser {
                // Ends when either side does, or with the page.
                let mut open = self.open.subscribe();
                tokio::spawn(async move {
                    let carry = async {
                        if let (Ok(b), Ok(x)) = tokio::join!(browser, the_box) {
                            let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(b), &mut TokioIo::new(x)).await;
                        }
                    };
                    tokio::select! {
                        _ = carry => {}
                        _ = open.changed() => {}
                    }
                });
            }
        } else {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            idle.retain(|(_, c)| !c.is_closed());
            if idle.len() < KEEP {
                idle.push((at, conn));
            }
        }
        a.map(|b| b.boxed())
    }

    /// A connection to the box at `at`: an idle one, or a new one with the pin checked.
    async fn conn(&self, at: &str) -> Result<Conn, String> {
        {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            idle.retain(|(a, c)| a == at && !c.is_closed());
            if let Some(i) = idle.iter().position(|(_, c)| c.is_ready()) {
                return Ok(idle.swap_remove(i).1);
            }
        }
        let connect = async {
            let s = tokio::net::TcpStream::connect(at).await.map_err(|e| e.to_string())?;
            let _ = s.set_nodelay(true);
            let name = rustls::pki_types::ServerName::try_from("tapkvm.local").map_err(|e| e.to_string())?;
            let t = tokio_rustls::TlsConnector::from(self.pinned.clone()).connect(name, s).await.map_err(|e| e.to_string())?;
            let (tx, c) = hyper::client::conn::http1::handshake(TokioIo::new(t)).await.map_err(|e| e.to_string())?;
            tokio::spawn(async move {
                let _ = c.with_upgrades().await;
            });
            Ok(tx)
        };
        tokio::time::timeout(CONNECT_TIMEOUT, connect).await.map_err(|_| "no answer in time".to_string())?
    }
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;
