//! `GET /api/stream`: the viewer WebSocket (protocol in `docs/PROTOCOL.md`).
//!
//! Per viewer:
//! 1. Server sends `hello`; client must send `auth {token}` within 10 s.
//! 2. Server sends `auth_ok`, `config`, `status` (an app on TLS also gets `addresses`), then the cached GOP, then live media.
//! 3. **Lag control.** If the next message for a viewer is older than 0.75 s, the
//!    viewer is marked *lagging* (the quality controller sees this). Past 3 s, or if
//!    the broadcast channel overflows, the stream is skipped until a keyframe younger
//!    than 0.75 s, so a slow viewer never stalls anyone else, never builds unbounded
//!    latency, and continues at the live picture.
//!    With a second stream, a viewer that lags or cannot play the main one gets the
//!    light one (`viewer_stream.rs`), from a keyframe on.
//! 4. Server pings every 5 s (RTT shown in the admin GUI); a viewer silent for
//!    30 s is dropped.

use crate::app::App;
use crate::hub::{Media, ViewerHandle};
use crate::perm::Perm;
use crate::quality::Decoder;
use crate::viewer_stream::{Facts, Follow, StreamId, Why};
use axum::extract::ws::{Message, WebSocket};
use futures_util::StreamExt;
use futures_util::stream::SplitSink;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tapkvm_proto::{Control, FrameHeader, MediaKind, PROTOCOL_VERSION, VideoConfig};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::time::MissedTickBehavior;
use tracing::{debug, info};

/// Age of the next message (µs) above which a viewer counts as lagging. Time, not
/// a number of messages: without sound there are far fewer of them each second.
const LAG_US: u64 = 750_000;
/// Age above which we skip to a keyframe that is not lagging.
const SKIP_US: u64 = 3_000_000;

/// What a viewer is told when an admin disconnects it.
const KICKED: &str = "disconnected by admin";

/// Power control from an app (D75): only the two gentle actions, only with
/// the permission, never on an unencrypted link. Audited like the admin page.
async fn power_over_stream(app: &App, user: &str, ip: &str, plain: bool, allowed: bool, action: &str) -> Result<String, String> {
    use crate::power::Action;
    if plain || !allowed {
        return Err("you do not have the power-control permission".into());
    }
    let a = match Action::parse(action) {
        Some(a) if !a.disruptive() => a,
        Some(_) => return Err("forcing the source off or resetting it is only possible in the admin page".into()),
        None => return Err("unknown power action".into()),
    };
    let r = crate::power::act(app, a).await;
    let _ = app.db.audit(user, ip, &format!("power.{}", a.as_str()), r.as_deref().unwrap_or(""), if r.is_ok() { "ok" } else { "failed" });
    r
}

async fn send_ctl(ws: &mut futures_util::stream::SplitSink<WebSocket, Message>, c: &Control) -> bool {
    send_msg(ws, Message::Text(c.to_json().into())).await
}

use crate::ws_send::send as send_msg;

/// The box's private addresses, for a connection that gets them (D192). An empty list is not sent.
async fn send_addresses(
    ws: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    rx: &mut Option<tokio::sync::watch::Receiver<Vec<String>>>,
) -> bool {
    let Some(addresses) = rx.as_mut().map(|r| r.borrow_and_update().clone()).filter(|a| !a.is_empty()) else { return true };
    send_ctl(ws, &Control::Addresses { addresses }).await
}

async fn send_close(ws: &mut futures_util::stream::SplitSink<WebSocket, Message>) {
    crate::ws_send::close(ws, Message::Close(None)).await
}

/// The permission a connection needs to watch: apps (device tokens)
/// `stream.view`, the browser preview (stream tokens) `preview.view`.
fn watch_perm(s: &crate::db::Session) -> Perm {
    if s.kind == "stream" { Perm::PreviewView } else { Perm::StreamView }
}

/// The way a viewer connection came in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// HTTPS on the box's own network.
    Https,
    /// Through the Cloudflare tunnel (D159).
    Tunnel,
    /// The preview of an admin page opened through the tunnel (D185).
    TunnelPage,
    /// The unencrypted listener of the local network (D62).
    Plain,
}

/// May a token of `kind` open the stream on `link`? An allow-list (D175): on HTTPS
/// an app's sign-in (`device`) or the admin page's preview token (`stream`);
/// through the tunnel only an app's sign-in; on the unencrypted listener only its
/// own single-use token (`plain`). Every other kind (the admin page's session, the
/// terminal's and the serial console's tokens) is refused.
pub fn token_fits(kind: &str, link: Link) -> bool {
    match link {
        Link::Https => matches!(kind, "device" | "stream"),
        Link::Tunnel => kind == "device",
        Link::TunnelPage => kind == "stream",
        Link::Plain => kind == "plain",
    }
}

/// Input from a person on a connection of the admin page (remote control, the
/// web terminal, the serial console) keeps the page's sign-in active, like a
/// click on the page. Watching and automatic messages do not.
#[derive(Default)]
pub(crate) struct Activity(Option<Instant>);

impl Activity {
    /// `parent`: the token hash of the admin-page sign-in. Renewed at most once
    /// a second. The absolute limit of the sign-in does not change.
    pub fn input(&mut self, app: &App, parent: &str) {
        if self.0.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            self.0 = Some(Instant::now());
            app.sessions.lookup_hash(parent);
        }
    }
}

/// Does this message come from a person who uses the keyboard or mouse? The apps
/// send the others by themselves too (keys up when the window loses focus).
fn is_input(m: &Control) -> bool {
    matches!(
        m,
        Control::KvmPointer { .. }
            | Control::KvmMove { .. }
            | Control::KvmKey { down: true, .. }
            | Control::KvmText { .. }
            | Control::KvmMacro { .. }
    )
}

/// Is this address on the local network (private, link-local, loopback)?
/// Unencrypted streams are only served to these (D62).
pub fn is_local(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback(),
        std::net::IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return m.is_private() || m.is_link_local() || m.is_loopback();
            }
            v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Re-validate a live connection. Device tokens: the token is looked up again
/// (revoked device, disabled user, expiry). Browser preview: the web sign-in
/// that issued the stream token must still be live. Returns the current
/// permissions, or None to disconnect.
fn recheck(app: &App, s: &crate::db::Session, token: &str) -> Option<crate::perm::PermSet> {
    if s.kind == "stream" {
        if !s.parent.as_deref().is_some_and(|p| app.sessions.web_alive(p)) {
            return None;
        }
        app.db.user_by_id(s.user_id).ok().flatten().filter(|u| !u.disabled)?;
    } else if s.kind == "plain" {
        // The device sign-in that asked for the plain token must still be valid,
        // and the admin must not have turned unencrypted streams off since.
        app.sessions.lookup_hash(s.parent.as_deref()?)?;
        if !crate::plain::enabled(app) {
            return None;
        }
    } else {
        app.sessions.lookup(token)?;
    }
    let p = app.db.user_perms(s.user_id).ok()?;
    p.contains(&watch_perm(s)).then_some(p)
}

/// The query of the stream's address.
#[derive(serde::Deserialize, Default)]
pub struct StreamQuery {
    /// `1`: a full-screen display that nobody has to sit at (D197). A restart after
    /// system updates does not wait for it. It gives no rights.
    display: Option<String>,
}

impl StreamQuery {
    pub fn display(&self) -> bool {
        self.display.as_deref() == Some("1")
    }
}

/// Can a viewer with this decoder play all of these?
fn playable(media: &[Arc<Media>], decoder: Option<&Decoder>) -> bool {
    media.iter().filter_map(|m| m.large).all(|l| decoder.is_some_and(|d| d.plays(&l)))
}

/// The pictures since the last keyframe, for a viewer that starts now.
async fn send_gop(tx: &mut SplitSink<WebSocket, Message>, out: &mut Out, app: &App, h: &ViewerHandle, gop: Vec<Arc<Media>>) -> bool {
    for m in gop {
        if out.send(tx, app, h, &m).await.is_err() {
            return false;
        }
    }
    true
}

/// What the viewer has, and the way to it.
struct Out {
    /// The stream of its picture.
    shown: StreamId,
    /// The next keyframe is the first one of another stream.
    switch: Option<StreamId>,
    /// The last configuration that came from a keyframe.
    config: Option<VideoConfig>,
    /// The time of the last sound that it has.
    sound_us: u64,
    /// Sound up to this time came through the other stream.
    sound_from: u64,
    /// The time of the last keyframe that it has.
    key_us: Option<u64>,
}

impl Out {
    fn new() -> Self {
        Self { shown: StreamId::Main, switch: None, config: None, sound_us: 0, sound_from: 0, key_us: None }
    }

    /// Send one message. At the first keyframe of another stream its configuration comes
    /// before it, and DISCONTINUITY tells the decoder to start again. Every app since
    /// protocol 1 does that. `Err`: the connection is gone.
    async fn send(&mut self, tx: &mut SplitSink<WebSocket, Message>, app: &App, h: &ViewerHandle, m: &Media) -> Result<(), ()> {
        let mut msg = m.msg.clone();
        if m.kind == MediaKind::Audio {
            if m.pts_us <= self.sound_from {
                return Ok(());
            }
            self.sound_us = m.pts_us;
        } else if m.keyframe {
            self.key_us = Some(m.pts_us);
            let switch = self.switch.take();
            let new = m.config.as_deref();
            // The main stream says it to everybody at once (`Hub::set_video_config`).
            if switch.is_some() || (self.shown == StreamId::Light && new != self.config.as_ref()) {
                let c = Control::Config { video: new.cloned(), audio: app.hub.audio_config() };
                if new.is_some() && !send_ctl(tx, &c).await {
                    return Err(());
                }
                self.config = new.cloned();
            }
            if let Some(stream) = switch {
                if let Ok((mut head, data)) = FrameHeader::decode(&m.msg) {
                    head.flags |= tapkvm_proto::flags::DISCONTINUITY;
                    msg = head.encode(data).into();
                }
                self.shown = stream;
                app.hub.note_stream(h.id, stream);
            }
        }
        let n = msg.len() as u64;
        if let Some(tb) = &app.hub.throttle {
            tb.acquire(n).await;
        }
        if !send_msg(tx, Message::Binary(msg)).await {
            return Err(());
        }
        h.bytes_sent.fetch_add(n, Ordering::Relaxed);
        app.hub.add_sent(n);
        Ok(())
    }

    /// A control message for everybody, as this viewer must get it: a configuration has the
    /// video of its own stream.
    fn own(&self, c: Control) -> Control {
        match c {
            Control::Config { audio, .. } if self.shown == StreamId::Light => Control::Config { video: self.config.clone(), audio },
            c => c,
        }
    }
}

/// Why this viewer cannot play the main stream that runs now.
fn cannot_play(app: &App, decoder: Option<&Decoder>, since: Instant) -> Option<Why> {
    let l = app.hub.main_level().filter(|l| !l.is_basic())?;
    match decoder {
        Some(d) => (!d.plays(&l)).then_some(Why::Decoder),
        None => (since.elapsed() >= crate::hub::DECODER_WAIT).then_some(Why::Silent),
    }
}

/// May this viewer use the light stream for this reason? A slow one only while somebody else
/// follows the main stream. Alone, the main stream becomes smaller for it, which is better.
fn light_allowed(app: &App, id: u64, why: Why) -> bool {
    why != Why::Slow || app.recorder.status.lock().unwrap().active || app.hub.main_level().is_some_and(|l| app.hub.others_follow(id, &l))
}

/// May viewer `id`, which was slow, try more, for example the main stream? Only if the level in
/// use fits the uplink budget with it too, or if nobody else follows that stream. Else its
/// return lowers the picture for all.
pub(crate) fn may_return(app: &App, id: u64) -> bool {
    let q = app.quality.lock().unwrap();
    app.hub.may_try(id, &q.current(), &q, Instant::now())
}

pub async fn handle(socket: WebSocket, app: Arc<App>, addr: SocketAddr, display: bool) {
    handle_link(socket, app, addr, Link::Https, display).await
}

/// `plain`: the unencrypted LAN listener (D62). Only plain tokens are
/// accepted there, and remote control is refused (keys stay encrypted).
pub async fn handle_with(socket: WebSocket, app: Arc<App>, addr: SocketAddr, plain: bool, display: bool) {
    handle_link(socket, app, addr, if plain { Link::Plain } else { Link::Https }, display).await
}

/// One viewer connection that came in on `link`.
pub async fn handle_link(socket: WebSocket, app: Arc<App>, addr: SocketAddr, link: Link, display: bool) {
    let plain = link == Link::Plain;
    let ip = addr.ip().to_string();
    let (mut tx, mut rx) = socket.split();
    let hello = Control::Hello {
        protocol: PROTOCOL_VERSION,
        server_name: app.server_name(),
        // Not before sign-in: the version tells an attacker which flaws to try
        // (security review A7). Signed-in admins see it on the dashboard.
        server_version: String::new(),
    };
    if !send_ctl(&mut tx, &hello).await {
        return;
    }

    // ---- authenticate
    // The first meaningful client message must be `auth` (within 10 s).
    // Harmless messages that a client may send early (ping/pong/stats) are skipped.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let session = loop {
        let msg = match tokio::time::timeout_at(deadline, rx.next()).await {
            Ok(Some(Ok(m))) => m,
            // Nothing was refused: the link was slow. An `auth_error` would tell the client
            // that its device was removed.
            Err(_) => {
                debug!("stream auth from {ip}: no auth message in time");
                send_close(&mut tx).await;
                return;
            }
            other => {
                debug!("stream auth from {ip}: no auth message ({:?})", other.map(|m| m.map(|r| r.is_ok())));
                break None;
            }
        };
        let Message::Text(t) = msg else { continue };
        match Control::from_json(&t) {
            Ok(Control::Auth { token }) => {
                // Web cookies are for the REST API only; browsers use a stream token.
                // Plain (unencrypted) connections take only plain tokens, and plain
                // tokens work only there: a sniffed one is useless on HTTPS (D62).
                // Only the kinds made for the stream, per link (D175).
                let s = app.sessions.lookup(&token).filter(|s| token_fits(&s.kind, link));
                if s.as_ref().is_some_and(|s| s.kind == "stream" || s.kind == "plain") {
                    app.sessions.delete(&token); // single use
                }
                // Apps need stream.view, the browser preview preview.view (D49).
                let s = s.filter(|s| s.perms.contains(&watch_perm(s)));
                if s.is_none() {
                    debug!("stream auth from {ip}: token not valid or no permission to watch");
                }
                break s.map(|s| (s, token));
            }
            Ok(Control::Ping { .. } | Control::Pong { .. } | Control::ClientStats { .. }) => continue,
            other => {
                debug!("stream auth from {ip}: unexpected message before auth: {other:?}");
                break None;
            }
        }
    };
    let Some((mut session, token)) = session else {
        let _ = send_ctl(&mut tx, &Control::AuthError { reason: "invalid or expired token".into() }).await;
        send_close(&mut tx).await;
        debug!("stream auth failed from {ip}");
        return;
    };
    // Disconnected on the unencrypted link a moment ago: the client asks here whether
    // that was true, because anyone on the network can forge it there (D62).
    if !plain && app.hub.take_kick(&crate::auth::token_hash(&token), Instant::now()) {
        let _ = send_ctl(&mut tx, &Control::Kicked { reason: KICKED.into() }).await;
        send_close(&mut tx).await;
        info!("viewer {} from {ip}: the disconnect on the unencrypted link repeated over TLS", session.username);
        return;
    }
    app.hub.drop_silent(session.device_id, &session.username, &ip, app.cfg.server.max_viewers);
    if app.hub.viewer_count() >= app.cfg.server.max_viewers {
        let _ = send_ctl(&mut tx, &Control::Kicked { reason: format!("server full ({} viewers)", app.cfg.server.max_viewers) }).await;
        send_close(&mut tx).await;
        info!("viewer {} from {ip} rejected: server full", session.username);
        return;
    }

    let (device_name, platform) = match session.device_id.and_then(|d| app.db.device(d).ok().flatten()) {
        Some(d) => {
            app.seen.lock().unwrap().insert(d.id, (crate::db::unix_now(), ip.clone()));
            (d.name, d.platform)
        }
        None => ("browser".to_string(), "web".to_string()),
    };
    let wait = Some(crate::hub::DECODER_WAIT);
    let h = app.hub.register_as(session.username.clone(), session.device_id, device_name.clone(), platform.clone(), ip.clone(), wait);
    // The preview of the admin page is a person who watches.
    if display && session.kind != "stream" {
        app.hub.mark_display(h.id);
    }
    h.heard();
    info!("viewer connected: {} ({device_name}, {platform}) from {ip}", session.username);

    let _ =
        send_ctl(&mut tx, &Control::AuthOk { user: session.username.clone(), role: session.role.clone(), device_id: session.device_id })
            .await;
    let mut ctl_rx = app.hub.subscribe_control();
    let mut kvm_rx = app.hub.subscribe_kvm();
    // Remote control: kvm.control, re-checked every 5 s with the sign-in.
    // D137: not for an account `auth.require_totp` blocks (watching stays possible).
    let mut is_admin =
        !plain && session.perms.contains(&Perm::KvmControl) && !crate::api::mfa_blocked(&app, session.user_id, &session.perms);
    let (gop, mut media_rx) = app.hub.subscribe();
    // Where the app finds the box in the private network (D192). Never on the unencrypted
    // link; the browser has no use for it.
    let mut addresses = (!plain && session.kind == "device").then(|| app.addresses.list.subscribe());
    // The restart after system updates (D197): also to an app that connects during the countdown.
    let mut restart_rx = app.os_updates.countdown.subscribe();
    restart_rx.mark_unchanged();
    let may_postpone = |app: &App| !plain && crate::os_updates::restart::may_postpone(app, session.user_id);
    let restart = crate::os_updates::restart::notice(&app, may_postpone(&app));
    let ok = send_ctl(&mut tx, &app.hub.config_msg()).await
        && send_ctl(&mut tx, &app.hub.status_msg()).await
        && (!is_admin || send_ctl(&mut tx, &app.kvm.state_for(&app, h.id)).await)
        && send_addresses(&mut tx, &mut addresses).await
        // What this connection may change (D125); nothing to offer on the unencrypted link.
        && (plain || send_ctl(&mut tx, &crate::tune::options(&app, &session.perms, plain, h.id)).await)
        && match restart {
            Some(c) => send_ctl(&mut tx, &c).await,
            None => true,
        };

    // What this viewer can decode, and whether a picture is held back until it says so.
    let mut decoder: Option<Decoder> = None;
    let mut waiting = !playable(&gop, None);
    let mut out = Out::new();
    let mut alive = ok && (waiting || send_gop(&mut tx, &mut out, &app, &h, gop).await);

    // Which stream it gets (`viewer_stream.rs`): what it needs, the one that it gets media
    // from, and the main stream while it waits there for a keyframe.
    let mut follow = Follow::default();
    let mut need: Option<Why> = None;
    let mut on = StreamId::Main;
    let mut back: Option<broadcast::Receiver<Arc<Media>>> = None;
    let mut light = app.hub.watch_light();
    let mut choose = tokio::time::interval(Duration::from_millis(500));
    choose.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // Since when it is behind.
    let mut behind: Option<Instant> = None;
    let tunnel = matches!(link, Link::Tunnel | Link::TunnelPage);

    let mut skip_to_key = false;
    let mut ping = tokio::time::interval(Duration::from_secs(5));
    let mut last_heard = Instant::now();
    let mut calm_since: Option<Instant> = None;
    let mut activity = Activity::default();
    let started = Instant::now();
    let mut reason = "disconnected";

    loop {
        if !alive {
            break; // the cached-GOP send above already failed
        }
        let mut look = false;
        tokio::select! {
            m = media_rx.recv() => {
                let m = match m {
                    Ok(m) => m,
                    Err(RecvError::Lagged(n)) => {
                        h.lagging.store(true, Ordering::Relaxed);
                        behind.get_or_insert_with(|| Instant::now() - Duration::from_micros(SKIP_US));
                        h.skipped.fetch_add(n, Ordering::Relaxed);
                        skip_to_key = true;
                        continue;
                    }
                    Err(RecvError::Closed) => break,
                };
                // Above 1080p30 only for a viewer that can play it. The level for everyone
                // follows within some seconds (quality.rs), with a new keyframe.
                if !playable(std::slice::from_ref(&m), decoder.as_ref()) {
                    waiting = true;
                    continue;
                }
                if waiting && m.kind == MediaKind::Video {
                    waiting = false;
                    skip_to_key = true;
                }
                let age = app.hub.pts_us().saturating_sub(m.pts_us);
                if age > LAG_US {
                    h.lagging.store(true, Ordering::Relaxed);
                    behind.get_or_insert_with(|| Instant::now() - Duration::from_micros(age.min(SKIP_US)));
                    calm_since = None;
                } else if media_rx.len() < 10 {
                    let c = *calm_since.get_or_insert(Instant::now());
                    if c.elapsed() > Duration::from_secs(2) {
                        behind = None;
                        h.lagging.store(false, Ordering::Relaxed);
                    }
                }
                if age > SKIP_US {
                    skip_to_key = true;
                }
                if skip_to_key {
                    // Old sound goes too: on a very slow link it alone would keep
                    // the queue old, and no keyframe would be young enough.
                    if age > LAG_US || (m.kind == MediaKind::Video && !m.keyframe) {
                        h.skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    if m.kind == MediaKind::Video {
                        skip_to_key = false;
                    }
                }
                if out.send(&mut tx, &app, &h, &m).await.is_err() {
                    reason = "send failed/timeout";
                    break;
                }
            }
            // On the light stream, and the main one can come back: at its next keyframe.
            m = async { back.as_mut()?.recv().await.ok() }, if back.is_some() => {
                if let Some(m) = m.filter(|m| m.keyframe && playable(std::slice::from_ref(m), decoder.as_ref())) {
                    // The sound that is still in the queue of the light stream.
                    while let Ok(old) = media_rx.try_recv() {
                        if old.kind == MediaKind::Audio && alive {
                            alive = out.send(&mut tx, &app, &h, &old).await.is_ok();
                        }
                    }
                    out.sound_from = out.sound_us;
                    out.switch = Some(StreamId::Main);
                    alive = alive && out.send(&mut tx, &app, &h, &m).await.is_ok();
                    media_rx = back.take().expect("there is a way back");
                    (on, waiting, skip_to_key) = (StreamId::Main, false, false);
                }
            }
            _ = choose.tick() => look = true,
            Ok(()) = light.changed() => look = true,
            c = ctl_rx.recv() => {
                match c {
                    Ok(c) => if !send_ctl(&mut tx, &out.own(c)).await { break },
                    Err(RecvError::Lagged(_)) => {
                        // Resync with current state.
                        if !send_ctl(&mut tx, &out.own(app.hub.config_msg())).await || !send_ctl(&mut tx, &app.hub.status_msg()).await { break }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            msg = rx.next() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        last_heard = Instant::now();
                        h.heard();
                        match Control::from_json(&t) {
                            Ok(Control::Ping { t }) => { if !send_ctl(&mut tx, &Control::Pong { t }).await { break } }
                            Ok(Control::Pong { t }) => {
                                let now = started.elapsed().as_millis() as u64;
                                app.hub.note_rtt(h.id, now.saturating_sub(t) as u32);
                            }
                            Ok(Control::ClientStats { fps, .. }) => app.hub.note_client_fps(h.id, fps),
                            Ok(Control::DecoderInfo { decoder: name, hardware, width, height, fps }) => {
                                let d = Decoder::new(&name, hardware, width, height, fps);
                                app.hub.note_decoder(h.id, &d);
                                if waiting {
                                    // The picture that was held back, from its last keyframe. A viewer
                                    // that has this keyframe waits for the next one. Else its messages
                                    // could bring the same pictures again and again.
                                    let (gop, live) = app.hub.subscribe();
                                    let new = gop.first().is_none_or(|m| Some(m.pts_us) != out.key_us);
                                    if new && playable(&gop, Some(&d)) {
                                        (media_rx, waiting) = (live, false);
                                        alive = send_gop(&mut tx, &mut out, &app, &h, gop).await;
                                    }
                                }
                                decoder = Some(d);
                                look = true;
                            }
                            // About the device of a person: never over the unencrypted link (D262).
                            Ok(Control::ClientInfo { .. } | Control::StreamReport(_)) if plain => {}
                            Ok(Control::ClientInfo { app: name, system, playing, hardware, keep }) => {
                                app.hub.note_about(h.id, crate::hub::About::new(&name, &system, &playing, &hardware), keep);
                            }
                            Ok(Control::StreamReport(r)) => app.hub.note_report(h.id, &r),
                            Ok(Control::RequestKeyframe) => {} // keyframes come every second anyway
                            Ok(
                                m @ (Control::KvmTake
                                | Control::KvmRelease
                                | Control::KvmPointer { .. }
                                | Control::KvmKey { .. }
                                | Control::KvmKeysUp
                                | Control::KvmRehome
                                | Control::KvmMove { .. }
                                | Control::KvmText { .. }
                                | Control::KvmMacro { .. }),
                            ) => {
                                if session.kind == "stream"
                                    && is_input(&m)
                                    && app.kvm.controller().is_some_and(|c| c.viewer == h.id)
                                    && let Some(parent) = &session.parent
                                {
                                    activity.input(&app, parent);
                                }
                                if let Some(r) = crate::kvm::handle(&app, h.id, &session.username, is_admin, &ip, &m)
                                    && !send_ctl(&mut tx, &r).await
                                {
                                    break;
                                }
                            }
                            Ok(Control::Tune { mouse_mode, quality }) => {
                                let r = crate::tune::set(&app, h.id, &session.username, &ip, &session.perms, plain, mouse_mode.as_deref(), quality.as_deref()).await;
                                let c = match r {
                                    Ok(message) => Control::TuneResult { ok: true, message },
                                    Err(message) => Control::TuneResult { ok: false, message },
                                };
                                if !send_ctl(&mut tx, &c).await || !send_ctl(&mut tx, &crate::tune::options(&app, &session.perms, plain, h.id)).await {
                                    break;
                                }
                            }
                            Ok(Control::PostponeRestart) => {
                                use crate::os_updates::{Env, restart};
                                // Everybody hears of it through the countdown. A refusal is only for this one.
                                let done = may_postpone(&app)
                                    && restart::postpone(&app, &Env::live(&app), &session.username, &ip, restart::Until::Hour).is_ok();
                                if !done {
                                    let c = restart::notice(&app, may_postpone(&app)).unwrap_or_else(restart::no_notice);
                                    if !send_ctl(&mut tx, &c).await { break }
                                }
                            }
                            Ok(Control::Power { action }) => {
                                let r = power_over_stream(&app, &session.username, &ip, plain, session.perms.contains(&Perm::PowerControl), &action).await;
                                let c = match r {
                                    Ok(message) => Control::PowerResult { ok: true, message },
                                    Err(message) => Control::PowerResult { ok: false, message },
                                };
                                if !send_ctl(&mut tx, &c).await {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {
                        last_heard = Instant::now();
                        h.heard();
                    }
                }
            }
            _ = ping.tick() => {
                if last_heard.elapsed() > Duration::from_secs(30) {
                    reason = "timed out";
                    break;
                }
                // Still signed in, still allowed? (security review A2: signing
                // out, an idle timeout, a revoked device or removed permissions
                // end live video and remote control within 5 s.)
                match recheck(&app, &session, &token) {
                    Some(p) => {
                        session.perms = p;
                        let kvm_now = !plain
                            && session.perms.contains(&Perm::KvmControl)
                            && !crate::api::mfa_blocked(&app, session.user_id, &session.perms);
                        if is_admin && !kvm_now {
                            app.kvm.release(&app, Some(h.id), "permission removed");
                        }
                        if is_admin != kvm_now {
                            is_admin = kvm_now;
                            // What changed while this connection had no part in it is in the state below.
                            kvm_rx = app.hub.subscribe_kvm();
                            let state = if kvm_now { app.kvm.state_for(&app, h.id) } else { crate::kvm::not_allowed(&app) };
                            if !send_ctl(&mut tx, &state).await
                                || !send_ctl(&mut tx, &crate::tune::options(&app, &session.perms, plain, h.id)).await
                            {
                                break;
                            }
                        }
                    }
                    None => {
                        let _ = send_ctl(&mut tx, &Control::Kicked { reason: "signed out or access removed".into() }).await;
                        reason = "signed out or access removed";
                        break;
                    }
                }
                let t = started.elapsed().as_millis() as u64;
                if !send_ctl(&mut tx, &Control::Ping { t }).await { break }
            }
            k = kvm_rx.recv(), if is_admin => {
                // Who controls decides who may change the mouse type: say so again (D125).
                if !matches!(k, Err(RecvError::Closed))
                    && (!send_ctl(&mut tx, &app.kvm.state_for(&app, h.id)).await
                        || !send_ctl(&mut tx, &crate::tune::options(&app, &session.perms, plain, h.id)).await)
                {
                    break;
                }
            }
            Ok(()) = restart_rx.changed() => {
                use crate::os_updates::restart;
                let c = restart::notice(&app, may_postpone(&app)).unwrap_or_else(restart::no_notice);
                if !send_ctl(&mut tx, &c).await { break }
            }
            Some(Ok(())) = async { Some(addresses.as_mut()?.changed().await) }, if addresses.is_some() => {
                if !send_addresses(&mut tx, &mut addresses).await { break }
            }
            _ = h.kick.notified() => {
                if h.replaced.load(Ordering::Relaxed) {
                    reason = "silent, replaced by a new connection";
                } else {
                    // Before the message, so that the client's next stream finds it.
                    if plain && let Some(sign_in) = &session.parent {
                        app.hub.remember_kick(sign_in, Instant::now());
                    }
                    let _ = send_ctl(&mut tx, &Control::Kicked { reason: KICKED.into() }).await;
                    reason = "kicked by admin";
                }
                break;
            }
        }
        if !look {
            continue;
        }
        let now = Instant::now();
        let main = app.hub.main_level();
        let facts = Facts {
            cannot_play: cannot_play(&app, decoder.as_ref(), started),
            behind_since: behind,
            tunnel,
            on_light: on == StreamId::Light,
            light: main.is_some_and(|l| app.hub.light_helps(h.id, &l)),
            main_kbps: main.map(|l| l.bitrate_kbps),
            levels: app.quality.lock().unwrap().bitrates(),
        };
        let was = (need, follow.limit());
        need = follow.decide(now, &facts, || may_return(&app, h.id));
        if (need, follow.limit()) != was {
            app.hub.note_follow(h.id, need, follow.limit());
        }
        let there = *light.borrow_and_update();
        match need {
            Some(why) if there && on == StreamId::Main && light_allowed(&app, h.id, why) => {
                debug!("viewer {} gets the light stream: {why:?}", session.username);
                let (gop, live) = app.hub.subscribe_to(StreamId::Light);
                (media_rx, on, out.switch) = (live, StreamId::Light, Some(StreamId::Light));
                // What waits on the main stream is old. The light one starts at its next
                // keyframe, or now for a viewer that has no picture.
                (skip_to_key, behind, calm_since) = (true, None, None);
                h.lagging.store(false, Ordering::Relaxed);
                if std::mem::take(&mut waiting) && !gop.is_empty() {
                    skip_to_key = false;
                    alive = send_gop(&mut tx, &mut out, &app, &h, gop).await;
                }
            }
            _ if on == StreamId::Light && !there => {
                debug!("viewer {}: the light stream ended", session.username);
                let (gop, live) = app.hub.subscribe();
                (media_rx, on, back, out.switch) = (live, StreamId::Main, None, Some(StreamId::Main));
                (skip_to_key, waiting) = (true, !playable(&gop, decoder.as_ref()));
                if !waiting && !gop.is_empty() {
                    skip_to_key = false;
                    alive = send_gop(&mut tx, &mut out, &app, &h, gop).await;
                }
            }
            None if on == StreamId::Light && back.is_none() => back = Some(app.hub.subscribe().1),
            Some(_) => back = None,
            None => {}
        }
    }
    send_close(&mut tx).await;
    app.kvm.release(&app, Some(h.id), "viewer disconnected");
    app.hub.unregister(h.id);
    info!(
        "viewer disconnected: {} ({device_name}) from {ip} after {}s, {} ({:.1} MB sent)",
        session.username,
        started.elapsed().as_secs(),
        reason,
        h.bytes_sent.load(Ordering::Relaxed) as f64 / 1e6
    );
}
