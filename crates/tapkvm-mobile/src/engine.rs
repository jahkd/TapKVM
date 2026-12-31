//! The engine behind the native Android app (D166). The Kotlin screens
//! (android/app) call it through jni_sys.rs, and it answers in JSON. It holds
//! the saved boxes, checks them, finds boxes on this network, pairs, signs in
//! and runs the stream. Everything here builds and is tested on a PC.

use crate::decoder::Decoding;
use crate::live::{self, Frame, Output, Sink};
use crate::recording::{self, Recording};
use crate::sound::Sound;
use crate::status::{Checker, Status, Target};
use crate::store::{Saved, Sealer};
use crate::{keys, nearby::Nearby, pairing, store, tls};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use tapkvm_proto::Control;
use tapkvm_proto::record::Saved as Recorded;
use tapkvm_reach::restart::{CALLED_OFF, Postpone};

/// Said once when software takes over from the video hardware (D215).
const FELL_BACK: &str = "The video hardware did not work correctly. TapKVM now decodes the picture in software.";

const NOT_LISTED: &str = "This box is not on the list.";

pub struct Engine {
    path: Option<PathBuf>,
    /// The name a box lists this phone under (sign-in and pairing).
    device: String,
    sealer: Box<dyn Sealer>,
    saved: Vec<Saved>,
    checker: Checker,
    nearby: Nearby,
    watching: bool,
    /// The open stream: the box's address and the stream.
    live: Option<(String, live::Live)>,
    sink: Sink,
    /// The video hardware of this phone, and *Video decoding* in the settings (D215).
    pub decoding: Arc<Decoding>,
    /// *Sound* in the viewer (D226).
    pub sound: Arc<Sound>,
    /// The recording of the open stream, and how the last one ended (D227).
    recording: Arc<Recording>,
    recorded: Option<Result<Recorded, String>>,
    /// The dev build's sample boxes (D162).
    samples: bool,
    /// The number of the last pairing ([`Engine::new_pairing`]).
    pairing: i32,
}

/// The dev build's sample boxes: on the list to try the screens, with no stream.
const SAMPLES: [(&str, &str, Status); 2] =
    [("Rack DVR", "rack-dvr.example:443", Status::Online), ("Office DVR", "office-dvr.example:443", Status::Offline)];

/// Whether two addresses name the same box (`host` and `host:443`, any case).
pub fn same_box(a: &str, b: &str) -> bool {
    live::host_port(a).eq_ignore_ascii_case(&live::host_port(b))
}

fn error(e: impl std::fmt::Display) -> String {
    json!({ "error": e.to_string() }).to_string()
}

impl Engine {
    /// The engine with the boxes kept in `path` (none in tests), and `sink` for each new picture.
    pub fn new(path: Option<PathBuf>, sealer: Box<dyn Sealer>, sink: Sink) -> Self {
        let saved = path.as_deref().map(|p| store::load(p, sealer.as_ref())).unwrap_or_default();
        Engine {
            path,
            device: crate::app::get().system.into(),
            sealer,
            saved,
            checker: Checker::default(),
            nearby: Nearby::default(),
            watching: false,
            live: None,
            sink,
            decoding: Default::default(),
            sound: Default::default(),
            recording: Default::default(),
            recorded: None,
            samples: cfg!(feature = "samples"),
            pairing: 0,
        }
    }

    /// Name this phone after its `model`, with a mark that the first start makes and keeps: a
    /// box takes two phones with one name as one device, and revokes them together.
    pub fn name_device(&mut self, model: &str) {
        let file = self.path.as_ref().map(|p| p.with_file_name("device-mark"));
        let kept = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|m| m.trim().to_string());
        let mark = kept.filter(|m| m.len() == 4 && m.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or_else(|| {
            let m = tapkvm_reach::device::new_mark();
            if let Some(Err(e)) = file.as_ref().map(|f| std::fs::write(f, &m)) {
                log::warn!("tapkvm: the name of this phone is only for this run: {e}");
            }
            m
        });
        let model = Some(model.trim()).filter(|m| !m.is_empty()).unwrap_or(crate::app::get().system);
        self.device = tapkvm_reach::device::marked(model, &mark);
    }

    /// The name a box lists this phone under.
    pub fn device_name(&self) -> String {
        self.device.clone()
    }

    fn persist(&mut self) {
        if let Some(p) = &self.path
            && let Err(e) = store::save(p, &self.saved, self.sealer.as_ref())
        {
            log::warn!("tapkvm: keeping the boxes in {}: {e}", p.display());
        }
        self.retarget();
    }

    fn retarget(&mut self) {
        let targets = self
            .saved
            .iter()
            .map(|b| Target { addr: b.addr.clone(), fp: b.fp.clone(), tunnel: b.tunnel.clone(), also: b.elsewhere() })
            .collect();
        self.checker.watch(self.watching, targets);
    }

    /// Keep a box: one entry for each box.
    fn keep(&mut self, b: Saved) {
        match self.saved.iter_mut().find(|x| same_box(&x.addr, &b.addr)) {
            Some(x) => *x = b,
            None => self.saved.push(b),
        }
        self.persist();
    }

    fn find(&self, addr: &str) -> Option<&Saved> {
        self.saved.iter().find(|b| same_box(&b.addr, addr))
    }

    /// The box a screen means. A screen that is open can still name the address before the
    /// box moved (D192). Trust and pairing use [`Self::find`]: another box can have that address now.
    fn shown(&self, addr: &str) -> Option<&Saved> {
        self.find(addr).or_else(|| self.saved.iter().find(|b| b.was.iter().any(|a| same_box(a, addr))))
    }

    /// The box at `old` answers at `new` now: only its address changes. Not when another
    /// entry has that address: the route still finds the box.
    fn relocate(&mut self, old: &str, new: &str) -> bool {
        if self.find(new).is_some() {
            return false;
        }
        let Some(b) = self.saved.iter_mut().find(|b| same_box(&b.addr, old)) else { return false };
        let old = std::mem::replace(&mut b.addr, new.to_string());
        b.was.retain(|a| !same_box(a, new) && !same_box(a, &old));
        b.was.insert(0, live::host_port(&old));
        b.was.truncate(4);
        self.checker.renamed(&old, new);
        true
    }

    /// Save where the boxes are now (D192).
    fn keep_new_addresses(&mut self) {
        let moved = |b: &Saved| Some((b.addr.clone(), tapkvm_reach::route::moved(&live::host_port(&b.addr), &b.fp)?));
        let moved: Vec<_> = self.saved.iter().filter_map(moved).collect();
        let changed = moved.iter().filter(|(old, new)| self.relocate(old, new)).count();
        if changed > 0 {
            self.persist();
        }
    }

    /// The saved boxes and how each answers. The internet address is never given out.
    pub fn boxes(&mut self) -> String {
        self.keep_new_addresses();
        self.list()
    }

    fn list(&self) -> String {
        let mut v: Vec<Value> = self
            .saved
            .iter()
            .map(|b| {
                let status = match self.checker.get(&b.addr) {
                    Some(Status::Online) => "online",
                    Some(Status::Offline) => "offline",
                    Some(Status::OtherBox) => "other",
                    None => "unknown",
                };
                json!({ "name": b.name, "address": b.addr, "signedIn": b.token.is_some(), "tunnel": b.tunnel.is_some(), "status": status, "id": tls::normalize_fp(&b.fp) })
            })
            .collect();
        if self.samples {
            for (name, addr, s) in SAMPLES {
                let status = if s == Status::Online { "online" } else { "offline" };
                v.push(json!({ "name": name, "address": addr, "signedIn": true, "tunnel": false, "status": status }));
            }
        }
        Value::Array(v).to_string()
    }

    /// Boxes on this network that are not saved yet.
    /// The boxes that the system found (D231).
    pub fn found(&self, json: &str) {
        self.nearby.offer(json);
    }

    /// See [`Nearby::finder`].
    pub fn finder(&self) -> impl Fn(&str) -> Vec<String> + Send + Sync + 'static {
        self.nearby.finder()
    }

    pub fn nearby(&self) -> String {
        let known = self.saved.iter().map(|b| crate::nearby::Known { address: &b.addr, fingerprint: &b.fp });
        let found = crate::nearby::unsaved(&self.nearby.get(), known);
        Value::Array(found.into_iter().map(|f| json!({ "name": f.name, "address": f.address })).collect()).to_string()
    }

    /// Check the saved boxes and look for others while the list shows.
    pub fn watch(&mut self, on: bool) {
        self.watching = on;
        self.nearby.watch(on);
        self.retarget();
    }

    pub fn refresh(&mut self) {
        self.checker.refresh();
        self.nearby.refresh();
    }

    /// First contact (network): the box's name and the certificate it presents.
    pub fn contact(address: &str) -> String {
        match first_contact(address) {
            Ok((name, protocol, fp, reported)) => {
                json!({ "name": name, "protocol": protocol, "fingerprint": fp, "reported": reported }).to_string()
            }
            Err(e) => error(e),
        }
    }

    /// Save a box with the certificate the person accepted: "" or the reason.
    /// Add never re-pins a saved box: for another certificate the person removes
    /// the box first. With the same certificate, the box keeps its token.
    pub fn trust(&mut self, address: &str, name: &str, fp: &str) -> String {
        let fp = tls::normalize_fp(fp);
        let b = match self.find(address) {
            Some(b) if tls::normalize_fp(&b.fp) != fp => {
                log::warn!("tapkvm: refused to trust a saved box with another certificate");
                return format!("{} is on the list with another certificate. Remove the box first to trust this certificate.", b.name);
            }
            Some(b) => Saved { name: name.to_string(), ..b.clone() },
            None => Saved { name: name.to_string(), addr: address.trim().to_string(), fp, ..Default::default() },
        };
        self.keep(b);
        String::new()
    }

    /// A saved box, as kept (for the network steps that run without the engine's lock).
    pub fn saved(&self, address: &str) -> Option<Saved> {
        self.shown(address).cloned()
    }

    /// Sign in (network): "" when done, else the reason. The password is not kept.
    pub fn sign_in(&mut self, address: &str, user: &str, password: &str, code: &str) -> String {
        let Some(b) = self.saved(address) else { return NOT_LISTED.into() };
        match live::sign_in(&b.addr, &b.fp, user, password, code, &self.device) {
            Ok(token) => self.signed_in(b, token),
            Err(e) => e,
        }
    }

    /// Keep the token a sign-in gave to the box `b`: "" when kept, else the reason. The person
    /// can remove the box while the sign-in runs, or add another one at its address: then the
    /// token is for no box on the list, and is not kept.
    pub fn signed_in(&mut self, b: Saved, token: String) -> String {
        let same = |now: &Saved| tls::normalize_fp(&now.fp) == tls::normalize_fp(&b.fp);
        let Some(now) = self.saved(&b.addr).filter(same) else { return NOT_LISTED.into() };
        self.keep(Saved { token: Some(token), ..now });
        String::new()
    }

    /// A pairing link, read.
    pub fn pair_link(&self, text: &str) -> String {
        match pairing::parse(text) {
            Ok(l) => match self.re_pin(&l) {
                Some(e) => e,
                None => json!({ "host": l.host, "code": l.code, "fingerprint": l.fp }).to_string(),
            },
            Err(e) => error(e),
        }
    }

    /// A link can come from any app or page: it never re-pins a box this phone already
    /// trusts with another certificate (the desktop warns when a box's certificate changes).
    pub(crate) fn re_pin(&self, l: &pairing::PairLink) -> Option<String> {
        let b = self.find(&l.host)?;
        if tls::normalize_fp(&b.fp) == tls::normalize_fp(&l.fp) {
            return None;
        }
        log::warn!("tapkvm: refused a pairing code for a saved box: it names another certificate");
        Some(error(format!(
            "The certificate in this pairing code is not the one this phone trusts for {}. This phone sends nothing to it.",
            b.name
        )))
    }

    /// The number of a pairing that starts now. A pairing with a number from before is not
    /// kept: the person does not wait for it any more. So closing its sheet asks for one too.
    pub fn new_pairing(&mut self) -> i32 {
        self.pairing = self.pairing.wrapping_add(1);
        self.pairing
    }

    /// Keep a box that paired, with the number `no` of the pairing: `{name}`. `Err` is the answer
    /// when it is not kept: `{stopped}`, or the error.
    pub fn paired(&mut self, l: &pairing::PairLink, done: pairing::Paired, no: i32) -> Result<String, String> {
        if no != self.pairing {
            return Err(json!({ "stopped": done.name }).to_string());
        }
        if let Some(e) = self.re_pin(l) {
            return Err(e);
        }
        let old = self.find(&l.host).cloned().unwrap_or_else(|| Saved { name: done.name, ..Default::default() });
        let name = old.name.clone();
        self.keep(Saved { addr: l.host.clone(), fp: l.fp.clone(), token: Some(done.token), tunnel: done.tunnel, ..old });
        Ok(json!({ "name": name }).to_string())
    }

    /// Rename a box, and set its internet address (empty text keeps it): "" or the reason.
    pub fn edit(&mut self, address: &str, name: &str, tunnel: &str) -> String {
        let name = name.trim();
        if name.is_empty() {
            return "Give the box a name.".into();
        }
        let t = match tapkvm_reach::tunnel_host(tunnel) {
            Ok(t) => t,
            Err(e) => return e.to_string(),
        };
        let Some(address) = self.shown(address).map(|b| b.addr.clone()) else { return NOT_LISTED.into() };
        let Some(b) = self.saved.iter_mut().find(|b| b.addr == address) else { return NOT_LISTED.into() };
        b.name = name.to_string();
        if t.is_some() {
            b.tunnel = t;
        }
        self.persist();
        self.checker.refresh();
        String::new()
    }

    /// Remove a box and its token from this phone.
    pub fn remove(&mut self, address: &str) {
        // A pairing that still runs can be for this box: it does not bring the box back.
        self.new_pairing();
        let open = self.live.as_ref().and_then(|(a, _)| self.shown(a)).map(|b| b.addr.clone());
        if open.is_some() && open == self.shown(address).map(|b| b.addr.clone()) {
            self.close();
        }
        let Some(address) = self.shown(address).map(|b| b.addr.clone()) else { return };
        self.saved.retain(|b| b.addr != address);
        self.persist();
    }

    /// Start the stream to a box: "" or the reason.
    pub fn open(&mut self, address: &str) -> String {
        if self.samples && SAMPLES.iter().any(|(_, a, _)| same_box(a, address)) {
            return "A sample box: the dev build has no stream for it.".into();
        }
        let Some(b) = self.shown(address).cloned() else { return NOT_LISTED.into() };
        let Some(token) = b.token.clone() else { return "Sign in to this box first.".into() };
        self.close();
        self.recording = Default::default();
        let out = Output {
            sink: self.sink.clone(),
            decoding: self.decoding.clone(),
            sound: self.sound.clone(),
            recording: self.recording.clone(),
        };
        self.live = Some((b.addr.clone(), live::start(&b.addr, &b.fp, b.tunnel.clone(), b.elsewhere(), token, out)));
        String::new()
    }

    /// The folder of the recordings that the screens did not copy yet.
    fn recordings(&self) -> Option<PathBuf> {
        Some(self.path.as_ref()?.with_file_name("recordings"))
    }

    /// Record the open stream into a file with this name: "" or the reason.
    pub fn record(&mut self, name: &str) -> String {
        let (Some((_, lv)), Some(folder)) = (&self.live, self.recordings()) else { return "Open a box to record it.".into() };
        if self.recording.seconds().is_some() {
            return String::new();
        }
        let sound = lv.stats.lock().unwrap_or_else(|e| e.into_inner()).sends_sound != Some(false);
        if let Err(e) = self.recording.start(&recording::growing(&folder), name, sound) {
            return e;
        }
        // The file starts with a full picture: do not wait for the next one.
        self.keyframe();
        String::new()
    }

    /// End the recording, if there is one. The complete files, also of a run before that Android
    /// ended: `{files, sound, error}`, `sound` and `error` for the recording that ended last.
    pub fn stop_recording(&mut self) -> String {
        let ended = self.recording.finish().or(self.recorded.take());
        let files = self.recordings().map(|f| recording::complete(&f)).unwrap_or_default();
        let (sound, error) = match ended {
            Some(Ok(s)) => (Some(s.audio_packets > 0), None),
            Some(Err(e)) => (None, Some(e)),
            None => (None, None),
        };
        json!({ "files": files, "sound": sound, "error": error }).to_string()
    }

    /// Stop the stream. Control goes back to the box first.
    pub fn close(&mut self) {
        if let Some(r) = self.recording.finish() {
            self.recorded = Some(r);
        }
        self.keep_learned_tunnel();
        if let Some((_, lv)) = self.live.take()
            && lv.stats.lock().unwrap_or_else(|e| e.into_inner()).you
        {
            lv.control(Control::KvmRelease);
        }
    }

    /// Save the tunnel that the stream learned on the box's own network (D159), and the
    /// addresses the box says it has (D192).
    fn keep_learned_tunnel(&mut self) {
        let Some((addr, lv)) = &self.live else { return };
        let (tunnel, also) = {
            let mut s = lv.stats.lock().unwrap_or_else(|e| e.into_inner());
            (s.tunnel_learned.take(), s.also_learned.take())
        };
        if tunnel.is_none() && also.is_none() {
            return;
        }
        let Some(old) = self.shown(addr).cloned() else { return };
        let new =
            Saved { tunnel: tunnel.unwrap_or_else(|| old.tunnel.clone()), also: also.unwrap_or_else(|| old.also.clone()), ..old.clone() };
        if new != old {
            self.keep(new);
        }
    }

    /// The stream, for the viewer.
    pub fn stream(&mut self) -> String {
        self.keep_learned_tunnel();
        let Some((_, lv)) = &self.live else { return json!({ "state": "Not connected", "ended": "Not connected" }).to_string() };
        let (st, say) = {
            let mut s = lv.stats.lock().unwrap_or_else(|e| e.into_inner());
            // One at a time: the other one waits for the next question.
            let say = if std::mem::take(&mut s.restart_off) {
                Some(CALLED_OFF.to_string())
            } else if std::mem::take(&mut s.fell_back) {
                Some(FELL_BACK.to_string())
            } else {
                self.recording.failed().or_else(|| s.answers.pop_front())
            };
            (s.clone(), say)
        };
        let now = Instant::now();
        let restart = st.restart.as_ref().map(|r| {
            let postpone = match r.postpone(now) {
                Postpone::No => "no",
                Postpone::Offer => "offer",
                Postpone::Asked => "asked",
            };
            json!({ "text": r.words(now), "reason": r.reason(), "postpone": postpone })
        });
        let (w, h) = st.size;
        let details = format!(
            "{} · {}{}\n{} · input {}\ndecoder {}: {:.0} ms a picture, {} waiting\nvideo frames {} in, {} shown ({:.1} fps, {w}×{h}) · errors {}\nsound {}\n{:.1} MB · first picture {} ms",
            st.server.trim(),
            st.state,
            if st.route.is_empty() { String::new() } else { format!(" · {}", st.route) },
            st.video,
            st.input,
            if st.decoder.is_empty() { "–" } else { &st.decoder },
            st.decode_ms,
            st.waiting,
            st.frames_in,
            st.frames_decoded,
            st.fps_now(now),
            st.decode_errors,
            if st.sound.is_empty() { "none" } else { &st.sound },
            st.bytes as f64 / 1e6,
            st.first_frame_ms.map_or("–".into(), |v| v.to_string())
        );
        let quality = st.tune.as_ref().filter(|t| !t.levels.is_empty()).map(|t| {
            let levels: Vec<String> = t.levels.iter().map(|l| l.words()).collect();
            json!({ "may": t.may_quality, "auto": t.auto, "level": t.level, "levels": levels })
        });
        // Only while connected: after a lost connection the input is an old answer.
        let state = if st.state == "Connected" && st.input == "lost" { "No HDMI signal" } else { &st.state };
        json!({
            "state": state,
            "route": st.route,
            "control": st.you,
            "keyboard": st.kvm_available,
            "note": st.kvm_note,
            "controller": st.controller,
            "mouse": st.mouse,
            "mayMouse": st.tune.as_ref().is_some_and(|t| t.may_mouse),
            "macros": st.macros,
            "quality": quality,
            "decoder": st.decoder,
            "hardware": st.decoder.contains("(hardware)") && st.frames_decoded > 0,
            "width": w,
            "height": h,
            "fps": st.fps_now(now),
            "details": details,
            "ended": if st.ended { Some(st.state.clone()) } else { None },
            "restart": restart,
            // False only when the box says that it has no sound.
            "sound": st.sends_sound != Some(false),
            "playing": st.playing,
            // The seconds of the recording, while one runs.
            "recording": self.recording.seconds(),
            // Another number: the viewer makes a new surface (D215).
            "surface": self.sink.surfaces_asked(),
            // A short message to show once.
            "say": say,
        })
        .to_string()
    }

    fn send(&self, c: Vec<Control>) {
        if let Some((_, lv)) = &self.live {
            c.into_iter().for_each(|c| lv.control(c));
        }
    }

    /// The pointer on the picture: x and y from 0 to 1.
    pub fn pointer(&self, x: f32, y: f32, buttons: u8, wheel: i8) {
        self.send(vec![Control::KvmPointer { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0), buttons, wheel }]);
    }

    /// The pointer by this many pixels of the picture, as a plugged-in mouse (the relative mouse type).
    pub fn moved(&self, dx: i32, dy: i32, buttons: u8, wheel: i8) {
        let px = |v: i32| v.clamp(-2000, 2000) as i16;
        self.send(vec![Control::KvmMove { dx: px(dx), dy: px(dy), buttons, wheel }]);
    }

    pub fn play_macro(&self, name: &str) {
        self.send(vec![Control::KvmMacro { name: name.into() }]);
    }

    /// Put the pointer of the relative mouse type back to a known place.
    pub fn rehome(&self) {
        self.send(vec![Control::KvmRehome]);
    }

    /// `wake` or `press`: other actions are only on the admin page (D75).
    pub fn power(&self, action: &str) {
        if matches!(action, "wake" | "press") {
            self.send(vec![Control::Power { action: action.into() }]);
        }
    }

    /// For everyone who watches the box (D125): the mouse type, or the quality (`auto` or a level). "" leaves one as it is.
    pub fn tune(&self, mouse: &str, quality: &str) {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        self.send(vec![Control::Tune { mouse_mode: some(mouse), quality: some(quality) }]);
    }

    /// *Connection details*: `[[name, value]]`, as in the desktop client.
    pub fn details(&self) -> String {
        let Some((addr, lv)) = &self.live else { return "[]".into() };
        let s = lv.stats.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let saved = self.shown(addr);
        let mut rows = vec![("Server", saved.map_or(String::new(), |b| b.name.clone())), ("Address", addr.clone())];
        let connected = s.state == "Connected";
        rows.push(("Server version", s.version.clone()));
        rows.push(("Signed in as", if s.role.is_empty() { s.user.clone() } else { format!("{} ({})", s.user, s.role) }));
        rows.push(("This device", self.device_name()));
        rows.push(("State", s.state.clone()));
        rows.push(("Encryption", "Encrypted (TLS, certificate pinned)".into()));
        if connected {
            rows.push(("Route", s.route.clone()));
        }
        rows.push(("Certificate", saved.map_or(String::new(), |b| b.fp.clone())));
        rows.push(("Picture", s.video.clone()));
        rows.push(("Received", format!("{:.1} fps", s.fps_now(Instant::now()))));
        if let Some(t) = &s.tune
            && let Some(l) = t.levels.get(t.level as usize)
        {
            rows.push(("Quality", format!("level {} ({}), {}", t.level, l.words(), if t.auto { "chosen by the box" } else { "fixed" })));
        }
        rows.push((
            "Mouse type",
            match s.mouse.as_str() {
                "relative" => "relative mouse".into(),
                "" => String::new(),
                _ => "absolute mouse".into(),
            },
        ));
        rows.push((
            "Remote control",
            match (&s.controller, s.you, s.kvm_available) {
                (_, true, _) => "this phone".to_string(),
                (Some(c), ..) => format!("held by {c}"),
                (None, _, true) => "free".to_string(),
                (None, _, false) => s.kvm_note.clone().unwrap_or_else(|| "not available".into()),
            },
        ));
        if s.viewers > 0 {
            rows.push(("Viewers", s.viewers.to_string()));
        }
        rows.retain(|(_, v)| !v.is_empty());
        json!(rows).to_string()
    }

    pub fn control(&self, take: bool) {
        self.send(vec![if take { Control::KvmTake } else { Control::KvmRelease }]);
    }

    pub fn special_keys(&self) -> String {
        json!(keys::special_labels()).to_string()
    }

    pub fn send_special(&self, i: usize) {
        self.send(keys::special(i));
    }

    pub fn key(&self, code: &str, sticky: &[String]) {
        self.send(keys::key_press(sticky, code));
    }

    /// A key of a real keyboard went down, or up.
    pub fn hold(&self, code: &str, down: bool) {
        self.send(vec![Control::KvmKey { code: code.into(), down }]);
    }

    /// No key and no button is down any more, as when the app loses the keyboard.
    pub fn keys_up(&self) {
        self.send(vec![Control::KvmKeysUp]);
    }

    pub fn typed(&self, text: &str, sticky: &[String]) {
        self.send(keys::typed_events(text, sticky));
    }

    pub fn text(&self, text: &str) {
        if !text.is_empty() {
            self.send(vec![Control::KvmText { text: text.to_string() }]);
        }
    }

    pub fn keyframe(&self) {
        self.send(vec![Control::RequestKeyframe]);
    }

    /// *Postpone* on the card of a restart: asks the box, once until it answers (D198).
    pub fn postpone_restart(&self) {
        let Some((_, lv)) = &self.live else { return };
        let mut st = lv.stats.lock().unwrap_or_else(|e| e.into_inner());
        if st.restart.as_mut().is_some_and(|r| r.ask(Instant::now())) {
            lv.control(Control::PostponeRestart);
        }
    }

    /// What runs on this phone, for a fault report. No addresses, names or tokens.
    pub fn diagnostics(&self) -> String {
        [
            format!("TapKVM {} (protocol {})", crate::app::get().version, tapkvm_proto::PROTOCOL_VERSION),
            format!("video decoding: {}", self.decoding.choice().name().to_lowercase()),
            format!("video hardware: {}", self.decoding.caps().map_or("none for H.264".into(), |c| c.words())),
            format!("openh264 decoder: {}", if openh264::decoder::Decoder::new().is_ok() { "ok" } else { "failed" }),
            format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH),
            format!("saved boxes: {}, signed in: {}", self.saved.len(), self.saved.iter().filter(|b| b.token.is_some()).count()),
            format!("boxes on this network: {}", self.nearby.get().len()),
            format!("stream: {}", if self.live.is_some() { "open" } else { "closed" }),
        ]
        .join("\n")
    }
}

/// Pair (network): the box adds this phone and gives it a token. `no`: the number from
/// [`Engine::new_pairing`]. The engine is locked only before and after the network. A sign-in
/// that is not kept is ended on the box.
pub fn pair(engine: &Mutex<Engine>, text: &str, device: &str, no: i32) -> String {
    let lock = || -> MutexGuard<Engine> { engine.lock().unwrap_or_else(|e| e.into_inner()) };
    let l = match pairing::parse(text) {
        Ok(l) => l,
        Err(e) => return error(e),
    };
    // Never send the code to another certificate for a box this phone trusts (D177).
    if let Some(refused) = lock().re_pin(&l) {
        return refused;
    }
    let done = match pairing::pair(&l, device) {
        Ok(done) => done,
        Err(e) => return error(e),
    };
    let token = done.token.clone();
    let kept = lock().paired(&l, done, no);
    kept.unwrap_or_else(|not_kept| {
        if let Err(e) = live::sign_out(&l.host, &l.fp, &token) {
            log::warn!("tapkvm: a pairing that is not kept is not ended on the box: {e}");
        }
        not_kept
    })
}

/// First contact, as the desktop's `net::info`: the box's name, its protocol and
/// the certificate it presented (any certificate is accepted this once).
fn first_contact(address: &str) -> Result<(String, u32, String, String), String> {
    live::block_on(async {
        use tapkvm_reach::first_contact::{Refused, check};
        // Only private addresses, and only the ones checked here: on the internet, another
        // computer can answer with its own certificate and then get the password (D176).
        let at = check(&live::host_port(address)).await.map_err(|e| match e {
            Refused::Public(h) => format!(
                "\"{h}\" is an address on the internet. The app does not make the first contact there. \
                 To add a box over the internet, scan its pairing code from the box's admin page."
            ),
            e => e.to_string(),
        })?;
        let (b, seen) = live::https_builder(None);
        let c = b
            .resolve_to_addrs(at.host(), at.addrs())
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let host = at.host_port();
        let r = c.get(format!("https://{host}/api/info")).send().await.map_err(|e| format!("{e:#}"))?;
        let v: Value = r.json().await.map_err(|e| e.to_string())?;
        let fp = seen.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
        Ok((
            v["name"].as_str().unwrap_or("tapkvm").to_string(),
            v["protocol"].as_u64().unwrap_or(0) as u32,
            fp,
            v["fingerprint"].as_str().unwrap_or("").to_string(),
        ))
    })
}

/// A sink that drops pictures (tests, and before the screen gives a surface).
pub fn no_sink() -> Sink {
    std::sync::Arc::new(|_: &Frame| {})
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
