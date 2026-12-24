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
/// How long one call of [`PageApi`] may take, and its largest answer.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ANSWER: usize = 64 * 1024;
/// How long the box may take to accept a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

const REOPEN: &str = "This page was opened from the TapKVM app. Open it again from the app.";
const MOVED: &str = "The box is now reached over the internet. Open the admin page again from the TapKVM app.";

/// The answer to the check of Elevate: the authenticator code, or the password of an
/// account without an authenticator. The box says which one it wants.
#[derive(Clone, Default)]
pub struct Confirm {
    pub code: Option<String>,
    pub password: Option<String>,
}

impl Confirm {
    /// What the person typed, as the box asked for it.
    pub fn typed(totp: bool, text: &str) -> Confirm {
        let t = Some(text.to_string());
        if totp { Confirm { code: t, password: None } } else { Confirm { code: None, password: t } }
    }
}

/// What the app shows for a box.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageStatus {
    /// The switch: the admin page over the internet.
    pub remote: bool,
    /// The box has remote access through the tunnel.
    pub tunnel: bool,
    pub can_open: bool,
    pub can_change: bool,
}

/// Why a call did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageError {
    /// The box wants the check: a code (`totp`) or the password.
    Confirm {
        totp: bool,
    },
    /// The answer to the check was wrong: ask again and say why.
    Wrong {
        totp: bool,
        why: String,
    },
    /// The box does not know these calls (before 1.3.0).
    TooOld,
    Failed(String),
}

/// The calls of an app to its box for the admin page (`target` as in [`PageProxy::start`],
/// `token` is the app's sign-in).
pub struct PageApi {
    pub target: String,
    pub pinned: Arc<rustls::ClientConfig>,
    pub token: String,
}

impl PageApi {
    pub async fn status(&self) -> Result<PageStatus, PageError> {
        let (v, _) = self.call(Method::GET, "/api/admin-page", None).await?;
        let b = |k: &str| v[k].as_bool().unwrap_or(false);
        Ok(PageStatus { remote: b("remote"), tunnel: b("tunnel"), can_open: b("can_open"), can_change: b("can_change") })
    }

    /// Change the switch. Returns what it is now.
    pub async fn set_remote(&self, on: bool, c: &Confirm) -> Result<bool, PageError> {
        let body = serde_json::json!({ "on": on, "code": c.code, "password": c.password });
        let (v, _) = self.call(Method::POST, "/api/admin-page", Some((body, c))).await?;
        Ok(v["remote"].as_bool().unwrap_or(on))
    }

    /// Open the page: a proxy with a one-time link.
    pub async fn open(&self, c: &Confirm) -> Result<PageProxy, PageError> {
        let body = serde_json::json!({ "code": c.code, "password": c.password });
        let (v, way) = self.call(Method::POST, "/api/admin-page/open", Some((body, c))).await?;
        let session =
            v["session"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| PageError::Failed("The box gave no session.".into()))?;
        let p = PageProxy::start(&self.target, self.pinned.clone(), session.to_string(), way).await;
        p.map_err(|e| PageError::Failed(format!("The page could not start on this device: {e}")))
    }

    /// One call, on the way [`route`] picks. The way comes back too: a page session is
    /// good for the way it was made on.
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<(serde_json::Value, &Confirm)>,
    ) -> Result<(serde_json::Value, Way), PageError> {
        // The phone can be at home again: only a look says so.
        if route::current(&self.target) == Some(Way::Tunnel) {
            route::forget(&self.target);
        }
        let (at, way) = route::address(&self.target).await;
        let fail = |e: String| {
            route::forget(&self.target);
            PageError::Failed(format!("The box does not answer: {e}"))
        };
        let work = async {
            let mut conn = dial(&at, &self.pinned).await.map_err(fail)?;
            let (json, confirm) = body.map_or((None, None), |(v, c)| (Some(v), Some(c)));
            let mut r = Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, &self.target)
                .header(header::AUTHORIZATION, format!("Bearer {}", self.token));
            if json.is_some() {
                r = r.header(header::CONTENT_TYPE, "application/json");
            }
            let bytes = json.map_or_else(Bytes::new, |v| Bytes::from(v.to_string()));
            let r = r.body(Full::new(bytes)).map_err(|e| PageError::Failed(e.to_string()))?;
            let a = conn.send_request(r).await.map_err(|e| fail(e.to_string()))?;
            let st = a.status();
            let limited = http_body_util::Limited::new(a.into_body(), MAX_ANSWER);
            let b = limited.collect().await.map_err(|e| fail(e.to_string()))?.to_bytes();
            let v: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
            if st.is_success() { Ok((v, way)) } else { Err(refusal(st, &v, confirm)) }
        };
        tokio::time::timeout(CALL_TIMEOUT, work).await.map_err(|_| fail("no answer in time".into()))?
    }
}

/// A refusal of the box as the app needs it.
fn refusal(st: StatusCode, v: &serde_json::Value, sent: Option<&Confirm>) -> PageError {
    let said = v["error"].as_str().map(str::to_string);
    if v["code"] == "confirm_required" {
        return PageError::Confirm { totp: v["totp"].as_bool().unwrap_or(true) };
    }
    if st == StatusCode::NOT_FOUND {
        return PageError::TooOld;
    }
    let why = said.unwrap_or_else(|| format!("The box answered {}.", st.as_u16()));
    match sent {
        // The app's sign-in is good (a status call or a first call worked): the answer was wrong.
        Some(c) if st == StatusCode::UNAUTHORIZED && (c.code.is_some() || c.password.is_some()) => {
            PageError::Wrong { totp: c.code.is_some(), why }
        }
        _ => PageError::Failed(why),
    }
}

type Body = BoxBody<Bytes, hyper::Error>;
type Conn = SendRequest<Incoming>;

/// A new connection to the box at `at`, with the pin checked.
async fn dial<B>(at: &str, pinned: &Arc<rustls::ClientConfig>) -> Result<SendRequest<B>, String>
where
    B: hyper::body::Body + Send + 'static,
    B::Data: Send,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let connect = async {
        let s = tokio::net::TcpStream::connect(at).await.map_err(|e| e.to_string())?;
        let _ = s.set_nodelay(true);
        let name = rustls::pki_types::ServerName::try_from("tapkvm.local").map_err(|e| e.to_string())?;
        let t = tokio_rustls::TlsConnector::from(pinned.clone()).connect(name, s).await.map_err(|e| e.to_string())?;
        let (tx, c) = hyper::client::conn::http1::handshake(TokioIo::new(t)).await.map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            let _ = c.with_upgrades().await;
        });
        Ok(tx)
    };
    tokio::time::timeout(CONNECT_TIMEOUT, connect).await.map_err(|_| "no answer in time".to_string())?
}

/// How long an idle connection to the box is used again.
pub const KEEP_FOR: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(15) };

/// Whose connection `from` -> `to` is: the user id in a table of `/proc/net` (`tcp`, `tcp6`).
#[cfg(target_os = "linux")]
fn owner_in(table: &str, from: SocketAddr, to: SocketAddr) -> Option<u32> {
    let end = |a: SocketAddr| {
        let std::net::IpAddr::V4(ip) = a.ip() else { return None };
        // The kernel prints the address as a number in the byte order of the computer.
        Some(format!("{:08X}:{:04X}", u32::from_ne_bytes(ip.octets()), a.port()))
    };
    let (from, to) = (end(from)?, end(to)?);
    let line = table.lines().map(|l| l.split_whitespace().collect::<Vec<_>>());
    // In `tcp6` an IPv4 address has a prefix.
    let mut mine = line.filter(|f| f.len() > 7 && f[1].ends_with(&from) && f[2].ends_with(&to));
    mine.next()?[7].parse().ok()
}

/// On Linux every user of the computer can read the link on the browser's command line and
/// connect to the port: only a connection of the user who runs this program is served.
#[cfg(target_os = "linux")]
fn is_own(from: SocketAddr, to: SocketAddr) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(me) = std::fs::metadata("/proc/self").map(|m| m.uid()) else { return false };
    let owner = |t: &str| std::fs::read_to_string(t).ok().and_then(|s| owner_in(&s, from, to));
    owner("/proc/net/tcp").or_else(|| owner("/proc/net/tcp6")) == Some(me)
}

/// Android keeps apps out of `/proc/net`; there the page opens inside the app. On Windows
/// and macOS other users cannot see the link.
#[cfg(not(target_os = "linux"))]
fn is_own(_: SocketAddr, _: SocketAddr) -> bool {
    true
}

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
    let p = crate::tls::provider();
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
    idle: Mutex<Vec<(String, Instant, Conn)>>,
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
        let Ok((s, from)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if !is_own(from, inner.at) {
            log::warn!("tapkvm-reach: the admin page: a connection of another user was refused");
            continue;
        }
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
    fn is_from_page(&self, r: &Request<Incoming>) -> bool {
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
        if !self.has_cookie(r.headers()) || !self.is_from_page(&r) || r.uri().path().starts_with("/api/login") {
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
        // For the page: with no session left it says "open it again from the app", not "sign in".
        a.headers_mut().append(header::SET_COOKIE, HeaderValue::from_static("tapkvm_from_app=1; SameSite=Strict; Path=/"));
        Some(a)
    }

    async fn forward(&self, mut r: Request<Incoming>) -> Response<Body> {
        let (mut at, mut way) = route::address(&self.target).await;
        if way == Way::Tunnel && self.opened == Way::Private {
            route::forget(&self.target);
            (at, way) = route::address(&self.target).await;
        }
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
            idle.retain(|(_, t, c)| t.elapsed() < KEEP_FOR && !c.is_closed());
            if idle.len() < KEEP {
                idle.push((at, Instant::now(), conn));
            }
        }
        a.map(|b| b.boxed())
    }

    /// A connection to the box at `at`: an idle one, or a new one with the pin checked.
    async fn conn(&self, at: &str) -> Result<Conn, String> {
        {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            idle.retain(|(a, t, c)| a == at && t.elapsed() < KEEP_FOR && !c.is_closed());
            if let Some(i) = idle.iter().position(|(_, _, c)| c.is_ready()) {
                return Ok(idle.swap_remove(i).2);
            }
        }
        dial(at, &self.pinned).await
    }
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;
