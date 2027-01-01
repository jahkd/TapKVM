//! Which decoder plays the stream (D215). The video hardware of the phone is
//! tried at the first keyframe. After an error, no picture for one second, or
//! a picture of the wrong size, OpenH264 goes on at the next keyframe, until
//! the stream is opened again. The hardware itself (MediaCodec) is behind two
//! traits, so that all the rules here have tests on a PC. codec_sys.rs has
//! the calls of Android.

use crate::live::{Frame, Packet, Stats};
use crate::memory::{Check, Way};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::Control;
use tapkvm_proto::h264::{self, Info, Reader};
use tapkvm_proto::yuv::{Chroma, Colours, Picture};
use tapkvm_reach::video_queue::Receiver;
use tokio::sync::watch;

#[cfg(test)]
#[path = "decoder_tests.rs"]
pub(crate) mod tests;

/// *Video decoding* on *Automatic*: does it use the video hardware on Android? `false`: software.
/// *Hardware* in the settings uses it in both cases.
pub const AUTOMATIC_USES_HARDWARE: bool = false;

/// The same for the system of this app. iOS has one video decoder for all its devices, and the
/// desktop client uses it on a Mac too (D231).
fn automatic_uses_hardware(system: &str) -> bool {
    AUTOMATIC_USES_HARDWARE || system == "iOS"
}

/// Does the app look at the colours on the screen (D244)? VideoToolbox of iOS gives finished colours.
fn looks_at_colours(system: &str) -> bool {
    system != "iOS"
}

/// *Video decoding* in the settings. The screens and the diagnostics have the same names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// The app selects ([`AUTOMATIC_USES_HARDWARE`]).
    #[default]
    Automatic,
    Hardware,
    Software,
}

impl Choice {
    pub const ALL: [Choice; 3] = [Choice::Automatic, Choice::Hardware, Choice::Software];

    /// The choice with this name, else Automatic.
    pub fn named(name: &str) -> Self {
        Self::ALL.into_iter().find(|c| c.name() == name).unwrap_or_default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Choice::Automatic => "Automatic",
            Choice::Hardware => "Hardware",
            Choice::Software => "Software",
        }
    }
}

/// Hardware that takes nothing or shows nothing for this long does not work.
const PATIENCE: Duration = Duration::from_secs(1);
/// All ways of the hardware together get this many times [`PATIENCE`] for a first picture. Then
/// software starts with the next keyframe, thus after about 5 seconds (D263).
const TRIES: u32 = 4;

/// Hardware that keeps two or more pictures back for this long is slower than software.
const HELD: Duration = Duration::from_secs(3);

/// H.264 has no larger sizes at the levels that a box uses.
const LARGEST: u32 = 4096;

/// What a phone without video hardware is good for: 1080p30 (openh264).
const SOFTWARE: (u32, u32, u32) = (1920, 1080, 30);

/// Whether software keeps up with a stream of this size, in which `packets` came in `time`:
/// 1080p30, or a smaller picture with as many pixels a second, as 720p60. The network does not
/// bring the packets at an exact rate, thus a tenth more is the same rate.
fn software_plays(w: u32, h: u32, packets: u64, time: Duration) -> bool {
    let (width, height, fps) = SOFTWARE;
    let most = f64::from(width * height * fps) * 1.1;
    w * h <= width * height && f64::from(w * h) * packets as f64 <= most * time.as_secs_f64()
}

/// Whether the surface of the viewer can take the pictures of a hardware decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// There is no surface now.
    None,
    Ready,
    /// A software picture was drawn on it: Android then refuses a hardware decoder on it.
    Used,
}

/// Why the hardware gave no picture.
#[derive(Debug, PartialEq, Eq)]
pub enum HwError {
    /// The surface went away, as when the screen turns. The decoder itself is good.
    Gone,
    Failed(String),
}

/// The pictures that the hardware showed since the last question: the newest one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub w: u32,
    pub h: u32,
    /// The number of the newest packet that is done.
    pub packet: u64,
    /// How many packets are done.
    pub count: u64,
}

/// A hardware decoder that puts its pictures on the surface.
pub trait Hardware: Send {
    /// Give it one access unit. `false`: it has no room now.
    fn put(&mut self, data: &[u8], packet: u64) -> Result<bool, HwError>;
    /// Show what is ready. Wait at most `wait` for it.
    fn take(&mut self, wait: Duration) -> Result<Option<Shown>, HwError>;
    /// How its pictures come, when they do not go to the surface directly (memory.rs).
    fn way(&self) -> Option<String> {
        None
    }
}

/// Where the pictures go: the surface of the viewer on a phone, a function in the tests.
pub trait Screen: Send + Sync {
    /// Draw a picture that was decoded in software.
    fn draw(&self, f: &Frame);
    fn place(&self) -> Place {
        Place::None
    }
    /// While on, software draws nothing on a new surface: the hardware takes it.
    fn keep_for_hardware(&self, _on: bool) {}
    /// Ask the screen for a new surface, once for each surface.
    fn new_surface(&self) {}
    /// How many times a new surface was necessary (the screen makes one when it changes).
    fn surfaces_asked(&self) -> u32 {
        0
    }
    /// `memory`: the decoder gives its pictures in memory, and the screen draws them (memory.rs).
    fn open(&self, _name: &str, _s: &Info, _way: Way) -> Result<Box<dyn Hardware>, HwError> {
        Err(HwError::Failed("no video hardware here".into()))
    }
}

impl<F: Fn(&Frame) + Send + Sync> Screen for F {
    fn draw(&self, f: &Frame) {
        self(f)
    }
}

/// The hardware decoder of this phone and its limits, as Android gives them (Decoder.kt).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caps {
    pub name: String,
    pub low_latency: bool,
    min: (u32, u32),
    max: (u32, u32),
    /// The largest usual picture with at least 30 frames a second, and its frame rate.
    best: (u32, u32, u32),
    /// Not the surface when the colours there are wrong: seen before on this device, or known.
    pub way: Way,
}

impl Caps {
    /// `{name, lowLatency, minWidth, minHeight, maxWidth, maxHeight, modes: [{width, height, fps}]}`
    pub fn parse(text: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let n = |v: &serde_json::Value, k: &str| v[k].as_u64().and_then(|n| u32::try_from(n).ok());
        let name = v["name"].as_str().filter(|n| !n.is_empty() && n.len() <= 128 && n.bytes().all(|b| b.is_ascii_graphic()))?;
        let modes = v["modes"].as_array()?.iter().filter_map(|m| Some((n(m, "width")?, n(m, "height")?, n(m, "fps")?)));
        let modes = modes.filter(|(w, h, fps)| (16..=LARGEST).contains(w) && (16..=LARGEST).contains(h) && *fps >= 30);
        let (w, h, fps) = modes.max_by_key(|(w, h, fps)| (w * h, *fps))?;
        Some(Self {
            name: name.to_string(),
            low_latency: v["lowLatency"].as_bool().unwrap_or(false),
            min: (n(&v, "minWidth")?, n(&v, "minHeight")?),
            max: (n(&v, "maxWidth")?.min(LARGEST), n(&v, "maxHeight")?.min(LARGEST)),
            best: (w, h, fps.min(240)),
            way: if v["memory"] == true || crate::memory::known(name) { Way::Images } else { Way::Surface },
        })
    }

    fn plays(&self, s: &Info) -> bool {
        s.common && (self.min.0..=self.max.0).contains(&s.width) && (self.min.1..=self.max.1).contains(&s.height)
    }

    /// For the diagnostics.
    pub fn words(&self) -> String {
        let (w, h, fps) = self.best;
        format!("{}, up to {w}×{h} at {fps} fps{}", self.name, if self.low_latency { ", low latency" } else { "" })
    }
}

/// The choice of the person and the hardware of the phone. The engine and the stream share it.
pub struct Decoding {
    automatic_uses_hardware: bool,
    now: Mutex<(Choice, Option<Caps>)>,
    /// Each video hardware of the device, and the one in use (D265).
    all: Mutex<(Vec<Caps>, usize)>,
    /// The person lets the box show the details of this device (D259).
    pub share: AtomicBool,
    /// Are the colours on the screen those of the stream?
    pub check: Mutex<Check>,
}

impl Default for Decoding {
    fn default() -> Self {
        Self::with(automatic_uses_hardware(crate::app::get().system))
    }
}

impl Decoding {
    pub fn with(automatic_uses_hardware: bool) -> Self {
        Self {
            automatic_uses_hardware,
            now: Mutex::default(),
            all: Mutex::default(),
            share: AtomicBool::new(false),
            check: Mutex::default(),
        }
    }

    fn get(&self) -> std::sync::MutexGuard<'_, (Choice, Option<Caps>)> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn choose(&self, c: Choice) {
        self.get().0 = c;
    }

    pub fn choice(&self) -> Choice {
        self.get().0
    }

    /// The hardware decoders: the first one, with the next ones in `others`. None for a text that is not one.
    pub fn set_caps(&self, text: &str) {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let others = v["others"].as_array().into_iter().flatten().map(|o| o.to_string());
        let all: Vec<Caps> = std::iter::once(text.to_string()).chain(others).filter_map(|t| Caps::parse(&t)).collect();
        self.get().1 = all.first().cloned();
        *self.all.lock().unwrap_or_else(|e| e.into_inner()) = (all, 0);
    }

    /// The hardware in use failed: take the next one that can play `s`. False: there is none,
    /// and the next stream begins with the first one.
    fn next_hardware(&self, s: &Info) -> bool {
        let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        let next = (all.1 + 1..all.0.len()).find(|n| all.0[*n].plays(s));
        all.1 = next.unwrap_or(0);
        self.get().1 = all.0.get(all.1).cloned();
        next.is_some()
    }

    /// The colours on the screen, small, in rows (0xAARRGGBB). The app calls this in the first
    /// seconds of a stream. The answer is what it has to remember: "", "memory" or "software".
    pub fn look(&self, screen: &[i32]) -> &'static str {
        let mut check = self.check.lock().unwrap_or_else(|e| e.into_inner());
        if !check.look(screen) {
            return "";
        }
        let mut now = self.get();
        match now.1.as_mut().and_then(|c| Some((c.way.next()?, c))) {
            Some((next, c)) => {
                c.way = next;
                "memory"
            }
            None => "software",
        }
    }

    /// The pictures did not come in this way. True: there is one more to try. False: there is
    /// none, and the next stream begins again.
    fn no_picture(&self, way: Way) -> bool {
        let mut now = self.get();
        let Some(c) = &mut now.1 else { return false };
        c.way = match way {
            Way::Surface => return false,
            Way::Images => Way::Buffers,
            Way::Buffers => Way::Images,
        };
        way == Way::Images
    }

    pub fn caps(&self) -> Option<Caps> {
        self.get().1.clone()
    }

    fn permits_hardware(&self, c: Choice) -> bool {
        match c {
            Choice::Automatic => self.automatic_uses_hardware,
            Choice::Hardware => true,
            Choice::Software => false,
        }
    }

    /// The hardware to use, if the choice permits it.
    fn hardware(&self) -> Option<Caps> {
        let g = self.get();
        if self.permits_hardware(g.0) { g.1.clone() } else { None }
    }

    /// What this phone can play, for the box, when hardware did not fail (`failed`).
    pub fn info(&self, failed: bool) -> Control {
        let caps = self.hardware().filter(|_| !failed);
        let (width, height, fps) = caps.as_ref().map_or(SOFTWARE, |c| c.best);
        let hardware = caps.is_some();
        let chip = if crate::app::get().system == "iOS" { "videotoolbox" } else { "mediacodec" };
        Control::DecoderInfo { decoder: if hardware { chip } else { "openh264" }.into(), hardware, width, height, fps }
    }
}

impl Decoding {
    /// What the box shows in the details of this viewer (D259). `playing`: [`Stats::decoder`].
    pub fn about(&self, playing: &str) -> Control {
        let app = crate::app::get();
        let hardware = self.caps().map_or("no video hardware for H.264".into(), |c| c.words());
        Control::ClientInfo {
            app: format!("TapKVM for {} {}", app.system, app.version),
            system: crate::app::device().into(),
            playing: playing.into(),
            hardware: format!("{} selected. This device: {hardware}", self.choice().name()),
            keep: true,
        }
    }
}

struct Playing {
    dec: Box<dyn Hardware>,
    sps: Info,
    /// The packets that gave no picture yet, with their time.
    waiting: VecDeque<(u64, Instant)>,
    /// It showed a picture.
    shown: bool,
    /// How its pictures come.
    way: Way,
}

enum Active {
    None,
    Software(Box<openh264::decoder::Decoder>),
    Hardware(Playing),
}

/// The decoder of one stream.
pub struct Player {
    pub sink: Arc<dyn Screen>,
    pub decoding: Arc<Decoding>,
    pub frame: Arc<Mutex<Option<Frame>>>,
    pub stats: Arc<Mutex<Stats>>,
    /// Set when only a keyframe helps: the stream then asks the box for one.
    pub broken: Arc<AtomicBool>,
    pub info: watch::Sender<Control>,
    active: Active,
    /// The choice of the person that the decoder follows now.
    choice: Choice,
    /// Why the hardware is not used any more in this stream.
    failed: Option<String>,
    /// Why the first way through memory gave no picture.
    before: Option<String>,
    /// The hardware waits for a surface.
    wants_surface: bool,
    need_key: bool,
    colours: Colours,
    packets: u64,
    seq: u64,
    rgba: Vec<u8>,
    /// The pictures of this second, for the frame rate.
    second: (Instant, u32),
    patience: Duration,
    /// Since when the hardware tries to show its first picture, in each way that it has.
    trying: Option<Instant>,
    /// Since when it keeps two or more pictures back, with the number of the packet then, and how
    /// long it may.
    held: Option<(Instant, u64)>,
    held_limit: Duration,
}

impl Player {
    pub fn new(
        sink: Arc<dyn Screen>,
        decoding: Arc<Decoding>,
        frame: Arc<Mutex<Option<Frame>>>,
        stats: Arc<Mutex<Stats>>,
        broken: Arc<AtomicBool>,
        info: watch::Sender<Control>,
    ) -> Self {
        // From the first picture on: software must not take the surface before the hardware.
        sink.keep_for_hardware(decoding.hardware().is_some());
        let choice = decoding.choice();
        decoding.check.lock().unwrap_or_else(|e| e.into_inner()).start();
        Self {
            sink,
            decoding,
            frame,
            stats,
            broken,
            info,
            active: Active::None,
            choice,
            failed: None,
            before: None,
            wants_surface: false,
            need_key: true,
            colours: Default::default(),
            packets: 0,
            seq: 0,
            rgba: Vec::new(),
            second: (Instant::now(), 0),
            patience: PATIENCE,
            trying: None,
            held: None,
            held_limit: HELD,
        }
    }

    /// Play the packets until the stream ends.
    pub fn run(mut self, packets: Receiver<Packet>) {
        loop {
            let next = if self.waits() {
                packets.try_recv().map_err(|e| e == TryRecvError::Disconnected)
            } else {
                packets.recv_timeout(Duration::from_millis(100)).map_err(|e| e == RecvTimeoutError::Disconnected)
            };
            match next {
                Ok(p) => self.packet(&p),
                Err(true) => return,
                Err(false) => {}
            }
            self.tick();
        }
    }

    fn stats(&self) -> std::sync::MutexGuard<'_, Stats> {
        self.stats.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The hardware works on a packet now.
    fn waits(&self) -> bool {
        matches!(&self.active, Active::Hardware(p) if !p.waiting.is_empty())
    }

    /// Nothing can show before a keyframe: ask for one now.
    fn wait_for_key(&mut self) {
        self.need_key = true;
        self.broken.store(true, Ordering::Relaxed);
    }

    /// The hardware does not work: software from now on.
    fn fail(&mut self, why: String) {
        log::warn!("tapkvm: the video hardware is not used any more in this stream: {why}");
        self.failed = Some(why);
        self.trying = None;
        self.stats().fell_back = true;
        self.active = Active::None;
        self.wants_surface = false;
        self.sink.keep_for_hardware(false);
        self.tell();
    }

    /// Tell the box when the decoder changed.
    fn tell(&self) {
        let now = self.decoding.info(self.failed.is_some());
        self.info.send_if_modified(|i| {
            let changed = *i != now;
            *i = now;
            changed
        });
    }

    pub fn packet(&mut self, p: &Packet) {
        if p.reset {
            self.active = Active::None;
            self.need_key = true;
        }
        if self.need_key && !p.key {
            return;
        }
        if p.key {
            self.choose(&p.data);
            self.need_key = false;
        }
        match self.active {
            Active::None => self.need_key = true,
            Active::Software(_) => self.software(&p.data, p.key),
            Active::Hardware(_) => self.hardware(&p.data, p.key),
        }
    }

    /// The decoder for a keyframe and the pictures after it.
    fn choose(&mut self, data: &[u8]) {
        let found = h264::info(data);
        if let Some(s) = found {
            self.colours = s.colours;
        }
        let caps = self.decoding.hardware().filter(|_| self.failed.is_none());
        self.wants_surface = false;
        if let (Active::Hardware(p), Some(c)) = (&self.active, &caps) {
            // The same picture as before: the decoder goes on.
            if p.way == c.way && found.is_none_or(|s| s.same_picture(&p.sps) && c.plays(&s)) {
                return self.keep_colours(data);
            }
        }
        if let (Some(c), Some(s)) = (caps.filter(|c| found.is_some_and(|s| c.plays(&s))), found) {
            self.sink.keep_for_hardware(true);
            match self.sink.place() {
                Place::Ready => {
                    // The old one leaves the surface first.
                    self.active = Active::None;
                    self.trying.get_or_insert_with(Instant::now);
                    match self.sink.open(&c.name, &s, c.way) {
                        Ok(dec) => {
                            self.held = None;
                            self.active = Active::Hardware(Playing { dec, sps: s, waiting: VecDeque::new(), shown: false, way: c.way });
                            self.name(format!("{} (hardware)", c.name));
                            return self.keep_colours(data);
                        }
                        Err(HwError::Gone) => self.wants_surface = true,
                        Err(HwError::Failed(e)) => {
                            if self.failed_in(c.way, &s, e) {
                                return self.choose(data);
                            }
                        }
                    }
                }
                place => {
                    self.wants_surface = true;
                    if place == Place::Used {
                        self.sink.new_surface();
                    }
                }
            }
        } else if self.failed.is_none() && found.is_some() {
            // Too large for the hardware, or the person wants software.
            self.sink.keep_for_hardware(false);
        }
        if !matches!(self.active, Active::Software(_)) {
            self.active = Active::None;
            match openh264::decoder::Decoder::new() {
                Ok(d) => self.active = Active::Software(Box::new(d)),
                Err(e) => self.stats().state = format!("decoder failed: {e}"),
            }
        }
        let why = self.failed.as_ref().map(|e| format!(". The hardware failed: {e}")).unwrap_or_default();
        self.name(format!("OpenH264 (software){why}"));
    }

    /// What the screen must show soon: this keyframe, decoded in software. Only while the app looks.
    fn keep_colours(&self, data: &[u8]) {
        let wanted = self.decoding.check.lock().unwrap_or_else(|e| e.into_inner()).wanted();
        if !wanted || !looks_at_colours(crate::app::get().system) {
            return;
        }
        let data = h264::low_delay(data, Reader::OpenH264);
        let Ok(mut dec) = openh264::decoder::Decoder::new() else { return };
        let Ok(Some(yuv)) = dec.decode(&data) else { return };
        use openh264::formats::YUVSource;
        let (size, (y_stride, u_stride, v_stride)) = (yuv.dimensions(), yuv.strides());
        let chroma = Chroma::I420 { u: yuv.u(), v: yuv.v(), u_stride, v_stride };
        let mut rgba = Vec::new();
        if (Picture { size, y: yuv.y(), y_stride, chroma }).to_rgba(self.colours, &mut rgba) {
            self.decoding.check.lock().unwrap_or_else(|e| e.into_inner()).right(&rgba, size);
        }
    }

    /// The decoder in use, for the statistics.
    fn name(&self, name: String) {
        let mut s = self.stats();
        if s.decoder != name {
            log::info!("tapkvm: decoder {name}");
            (s.decoder, s.decode_ms, s.waiting) = (name, 0.0, 0);
        }
    }

    fn software(&mut self, data: &[u8], key: bool) {
        let began = Instant::now();
        let Active::Software(dec) = &mut self.active else { return };
        let data = h264::low_delay(data, Reader::OpenH264);
        // Damaged data before it can leave OpenH264 in a state in which it refuses a good keyframe:
        // a new decoder gets it one more time.
        let mut got = dec.decode(&data);
        if key
            && got.is_err()
            && let Ok(new) = openh264::decoder::Decoder::new()
        {
            **dec = new;
            got = dec.decode(&data);
        }
        match got {
            Ok(Some(yuv)) => {
                use openh264::formats::YUVSource;
                let ((w, h), (y_stride, u_stride, v_stride)) = (yuv.dimensions(), yuv.strides());
                let chroma = Chroma::I420 { u: yuv.u(), v: yuv.v(), u_stride, v_stride };
                let picture = Picture { size: (w, h), y: yuv.y(), y_stride, chroma };
                let mut rgba = std::mem::take(&mut self.rgba);
                if !picture.to_rgba(self.colours, &mut rgba) {
                    self.stats().decode_errors += 1;
                    return;
                }
                self.seq += 1;
                let f = Frame { w, h, rgba, seq: self.seq };
                self.sink.draw(&f);
                // The buffer of the picture before this one takes the next picture.
                let old = self.frame.lock().unwrap_or_else(|e| e.into_inner()).replace(f);
                self.rgba = old.map_or_else(Vec::new, |old| old.rgba);
                self.showed(w, h, 1, began.elapsed(), 0);
            }
            Ok(None) => {}
            Err(_) => {
                self.stats().decode_errors += 1;
                self.wait_for_key();
            }
        }
    }

    fn hardware(&mut self, data: &[u8], key: bool) {
        let began = Instant::now();
        let better = if key { h264::low_delay(data, Reader::Standard) } else { data.into() };
        let data = &better[..];
        self.packets += 1;
        let n = self.packets;
        while let Active::Hardware(p) = &mut self.active {
            match p.dec.put(data, n) {
                Ok(true) => {
                    p.waiting.push_back((n, Instant::now()));
                    return;
                }
                // It has room again when it showed a picture.
                Ok(false) if began.elapsed() < self.patience => self.show(Duration::from_millis(2)),
                Ok(false) => self.gave_up(HwError::Failed("it takes no data".into())),
                Err(e) => self.gave_up(e),
            }
        }
    }

    /// The hardware stopped: its surface went away, or it does not work.
    fn gave_up(&mut self, e: HwError) {
        let old = std::mem::replace(&mut self.active, Active::None);
        if let (HwError::Failed(why), Active::Hardware(p)) = (e, old) {
            // It leaves the surface before the next decoder comes.
            drop(p.dec);
            self.failed_in(p.way, &p.sps, why);
        }
        self.wait_for_key();
    }

    /// The hardware failed in this way. True: the other way through memory or the next hardware
    /// of the device has its turn. False: software.
    fn failed_in(&mut self, way: Way, s: &Info, why: String) -> bool {
        if self.decoding.no_picture(way) {
            log::warn!("tapkvm: {} ({why}): the other way is next", way.name());
            self.before = Some(format!("{}: {why}", way.name()));
            return true;
        }
        let why = match self.before.take() {
            Some(first) => format!("{first}, {}: {why}", way.name()),
            None => why,
        };
        // Not if the tries before it used up the time.
        if self.trying.is_none_or(|t| t.elapsed() < self.patience * TRIES) && self.decoding.next_hardware(s) {
            log::warn!("tapkvm: {why}: the next hardware has its turn");
            self.before = Some(why);
            return true;
        }
        self.fail(why);
        false
    }

    /// Show what the hardware has, and see whether it still works.
    pub fn tick(&mut self) {
        let choice = self.decoding.choice();
        if choice != self.choice {
            // The person changed it. This also tries hardware that failed before.
            let before = self.decoding.permits_hardware(self.choice) && self.failed.is_none();
            let now = self.decoding.hardware().is_some();
            self.choice = choice;
            (self.failed, self.before, self.trying) = (None, None, None);
            if !now && !matches!(self.active, Active::Hardware(_)) {
                // Software plays already, and goes on.
                self.wants_surface = false;
                self.sink.keep_for_hardware(false);
            } else if now != before {
                // Another decoder starts at a keyframe, thus ask for one now.
                self.wait_for_key();
            }
        }
        self.tell();
        let way = self.decoding.hardware().map(|c| c.way);
        let other = matches!(&self.active, Active::Hardware(p) if way.is_some_and(|w| w != p.way));
        if other && !self.need_key {
            // The colours were wrong: the other way starts at a keyframe.
            self.wait_for_key();
        }
        if std::mem::take(&mut self.decoding.check.lock().unwrap_or_else(|e| e.into_inner()).again) {
            // Compare with a new picture. The stream goes on meanwhile.
            self.broken.store(true, Ordering::Relaxed);
        }
        if self.wants_surface && self.sink.place() == Place::Ready {
            self.wants_surface = false;
            self.wait_for_key();
        }
        if self.waits() {
            self.show(Duration::from_millis(3));
        }
    }

    fn show(&mut self, wait: Duration) {
        let Active::Hardware(p) = &mut self.active else { return };
        let shown = match p.dec.take(wait) {
            Ok(Some(s)) => s,
            Ok(None) => {
                // One or two pictures kept back while the box sends nothing are no failure.
                // The first picture through memory can take longer: the system makes room for it.
                // But not if the ways before it used up the time.
                let time = self.trying.is_none_or(|t| t.elapsed() < self.patience * TRIES);
                let patience = if p.shown || p.way == Way::Surface || !time { self.patience } else { self.patience * 2 };
                let late = p.waiting.front().is_some_and(|(_, t)| t.elapsed() > patience);
                if late && (!p.shown || p.waiting.len() > 2) {
                    let more = p.dec.way().map(|w| format!(" ({w})")).unwrap_or_default();
                    self.gave_up(HwError::Failed(format!("no picture came{more}")));
                }
                return;
            }
            Err(e) => return self.gave_up(e),
        };
        if (shown.w, shown.h) != (p.sps.width, p.sps.height) {
            let (w, h) = (p.sps.width, p.sps.height);
            return self.gave_up(HwError::Failed(format!("a picture of {}×{} and not {w}×{h}", shown.w, shown.h)));
        }
        if !p.shown
            && let Some(way) = p.dec.way()
        {
            let mut s = self.stats.lock().unwrap_or_else(|e| e.into_inner());
            s.decoder = format!("{}, {way}", s.decoder);
            log::info!("tapkvm: decoder {}", s.decoder);
        }
        p.shown = true;
        self.trying = None;
        let mut took = Duration::ZERO;
        while let Some((_, t)) = p.waiting.pop_front_if(|(n, _)| *n <= shown.packet) {
            took = t.elapsed();
        }
        let waiting = p.waiting.len();
        self.held = if waiting >= 2 { self.held.or(Some((Instant::now(), self.packets))) } else { None };
        self.showed(shown.w as usize, shown.h as usize, shown.count, took, waiting);
        let Some((since, first)) = self.held else { return };
        let time = since.elapsed();
        if time > self.held_limit {
            if software_plays(shown.w, shown.h, self.packets - first, time) {
                return self.gave_up(HwError::Failed(format!("it keeps {waiting} pictures back")));
            }
            // Software would be slower still. The box can go down to a lower rate: measure again.
            self.held = Some((Instant::now(), self.packets));
        }
    }

    /// Pictures came on the screen: the numbers for the statistics.
    fn showed(&mut self, w: usize, h: usize, count: u64, took: Duration, waiting: usize) {
        let now = Instant::now();
        self.second.1 += count as u32;
        let fps = (now - self.second.0 >= Duration::from_secs(1)).then(|| {
            let fps = self.second.1 as f32 / (now - self.second.0).as_secs_f32();
            self.second = (now, 0);
            fps
        });
        let mut s = self.stats();
        s.size = (w, h);
        s.frames_decoded += count;
        s.last_frame = Some(now);
        let took = took.as_secs_f32() * 1000.0;
        s.decode_ms = if s.decode_ms == 0.0 { took } else { s.decode_ms * 0.9 + took * 0.1 };
        s.waiting = waiting;
        if s.first_frame_ms.is_none() {
            s.first_frame_ms = s.started.map(|t| t.elapsed().as_millis());
            log::info!("tapkvm: first picture {w}×{h} after {:?} ms", s.first_frame_ms);
        }
        if let Some(fps) = fps {
            s.fps = fps;
        }
    }
}
