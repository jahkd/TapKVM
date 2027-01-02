//! Video decoding: one access unit in, one picture out.
//!
//! OpenH264 (software) always works. If the setting permits it ([`Want`]), the graphics
//! chip takes over when it is ready, at a keyframe. It runs in a process of its own
//! ([`worker`]): a driver that crashes or hangs ends only that process. After an
//! error, no picture for one second or a wrong size, the app goes on with OpenH264.

#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
mod d3d11_sys;
mod load;
#[cfg(any(windows, target_os = "linux", test))]
mod rows;
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod slices;
// Its steps are also in the tests of the other systems, with a stand-in for the kernel.
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod v4l2;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod v4l2_sys;
#[cfg(target_os = "linux")]
mod vaapi_sys;
// Also in the tests of the other systems, with stand-ins for the functions of macOS.
#[cfg(any(target_os = "macos", test))]
mod videotoolbox;
#[cfg(target_os = "macos")]
mod videotoolbox_sys;
#[cfg(all(any(target_os = "linux", windows), any(target_arch = "x86_64", target_arch = "aarch64")))]
mod vulkan_sys;
pub mod worker;

use crate::config::VideoDecoding;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tapkvm_proto::h264;
use tapkvm_proto::yuv::{Chroma, Colours, Picture};

/// The ways to a graphics chip, as the box gets to know them: Linux and Windows, and macOS.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const VULKAN: &str = "vulkan";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const VIDEO_TOOLBOX: &str = "videotoolbox";
/// The second way on Windows: its own decoder, for drivers without Vulkan Video.
#[cfg_attr(not(windows), allow(dead_code))]
const D3D11: &str = "d3d11";
/// The same on Linux: VA-API.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const VAAPI: &str = "vaapi";
/// The third way on Linux: the decoder of an ARM board.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const V4L2: &str = "v4l2";

/// Video decoding on *Automatic*: does it use the graphics chip on Windows? `false`: software.
/// *Hardware* in the preferences uses the chip in both cases.
const HARDWARE_ON_WINDOWS: bool = false;
/// The same for the system that this program is for. Linux and macOS use the graphics chip.
pub const AUTOMATIC_USES_HARDWARE: bool = !cfg!(windows) || HARDWARE_ON_WINDOWS;

/// Which decoder the setting permits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Want {
    Software,
    /// The graphics chip, if it is not slower than software.
    #[default]
    Best,
    /// The graphics chip, as long as it works.
    Hardware,
}

impl Want {
    /// What the setting means where Automatic uses hardware, or does not.
    pub fn of(setting: VideoDecoding, automatic_uses_hardware: bool) -> Self {
        match setting {
            VideoDecoding::Software => Self::Software,
            VideoDecoding::Hardware => Self::Hardware,
            VideoDecoding::Automatic if automatic_uses_hardware => Self::Best,
            VideoDecoding::Automatic => Self::Software,
        }
    }
}

/// The setting, from the window to the decoder thread. The thread looks at it before each keyframe.
pub struct Setting(AtomicU8);

impl Default for Setting {
    fn default() -> Self {
        Self(AtomicU8::new(Want::default() as u8))
    }
}

impl Setting {
    pub fn set(&self, w: Want) {
        self.0.store(w as u8, Ordering::Relaxed);
    }
    pub fn get(&self) -> Want {
        [Want::Software, Want::Best, Want::Hardware].into_iter().find(|w| *w as u8 == self.0.load(Ordering::Relaxed)).unwrap_or_default()
    }
}

/// The width and height of a picture.
pub type Size = (usize, usize);

/// A decoder. Each picture is RGBA, opaque. All decoders follow the colours of the stream by
/// the same rule (`tapkvm_proto::yuv`).
pub trait Decoder: Send {
    /// The name for the box: `openh264`, `vulkan`, `d3d11`, `vaapi`, `v4l2` or `videotoolbox`.
    fn id(&self) -> &'static str;
    /// The name in the statistics.
    fn label(&self) -> String;
    /// The largest picture that it plays without a delay.
    fn claim(&self) -> Claim;
    /// One Annex-B access unit. `Ok(None)`: no picture (yet).
    fn decode(&mut self, au: &[u8], rgba: &mut Vec<u8>) -> Result<Option<Size>, String>;
    /// A new stream starts with the next access unit.
    fn reset(&mut self) -> Result<(), String>;
}

/// The largest picture that a decoder plays without a delay, and its pictures a second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Claim {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// The most that a claim says: more is of no use, and a wrong measurement stays harmless.
const MOST_FPS: f32 = 240.0;

impl Claim {
    /// From the measured time for one million pixels, with a margin for harder pictures.
    fn measured(ms_per_mpx: f32, margin: f32, largest: (u32, u32)) -> Self {
        const SIZES: [(u32, u32); 6] = [(4096, 2304), (3840, 2160), (2560, 1440), (1920, 1200), (1920, 1080), (1280, 720)];
        let fps = |(w, h): (u32, u32)| (1000.0 / (ms_per_mpx * margin * (w * h) as f32 / 1e6)).clamp(1.0, MOST_FPS);
        let fits = |s: &(u32, u32)| s.0 <= largest.0 && s.1 <= largest.1;
        let size = SIZES.into_iter().filter(fits).find(|s| fps(*s) >= 30.0).unwrap_or(SIZES[5]);
        Self { width: size.0, height: size.1, fps: fps(size) as u32 }
    }
    fn pixel_rate(&self) -> u64 {
        self.width as u64 * self.height as u64 * self.fps as u64
    }
    /// Clearly less than the other one: the two measurements are not exact.
    fn is_clearly_below(&self, other: &Claim) -> bool {
        self.pixel_rate() * 5 < other.pixel_rate() * 4
    }
}

// ================================================================ software

/// OpenH264. Its pictures are the reference for the graphics chips.
pub struct Software {
    dec: openh264::decoder::Decoder,
    claim: Claim,
    colours: Colours,
}

impl Software {
    /// With a short measurement of this computer.
    pub fn new() -> Result<Self, String> {
        let mut s = Self { dec: Self::open()?, claim: Claim::default(), colours: Colours::default() };
        // Test pictures are easy to decode: a large margin.
        s.claim = match TestClip::new(640, 360).and_then(|c| c.time(&mut s)) {
            Ok(ms) => Claim::measured(ms, 2.5, (4096, 2304)),
            Err(_) => Claim { width: 1280, height: 720, fps: 30 },
        };
        s.reset()?;
        Ok(s)
    }
    fn open() -> Result<openh264::decoder::Decoder, String> {
        openh264::decoder::Decoder::new().map_err(|e| e.to_string())
    }
}

impl Decoder for Software {
    fn id(&self) -> &'static str {
        "openh264"
    }
    fn label(&self) -> String {
        "OpenH264 (software)".into()
    }
    fn claim(&self) -> Claim {
        self.claim
    }
    fn decode(&mut self, au: &[u8], rgba: &mut Vec<u8>) -> Result<Option<Size>, String> {
        use openh264::formats::YUVSource;
        self.colours = h264::info(au).map_or(self.colours, |i| i.colours);
        let Some(yuv) = self.dec.decode(&h264::low_delay(au, h264::Reader::OpenH264)).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let (size, (y_stride, u_stride, v_stride)) = (yuv.dimensions(), yuv.strides());
        let chroma = Chroma::I420 { u: yuv.u(), v: yuv.v(), u_stride, v_stride };
        let picture = Picture { size, y: yuv.y(), y_stride, chroma };
        if picture.to_rgba(self.colours, rgba) { Ok(Some(size)) } else { Err("a picture of a wrong size".into()) }
    }
    fn reset(&mut self) -> Result<(), String> {
        self.dec = Self::open()?;
        Ok(())
    }
}

/// A few pictures that the app encodes itself: is a decoder right, and how fast is it?
struct TestClip {
    size: Size,
    aus: Vec<Vec<u8>>,
}

impl TestClip {
    fn new(w: usize, h: usize) -> Result<Self, String> {
        use openh264::encoder::{Encoder, EncoderConfig, RateControlMode};
        use openh264::formats::YUVBuffer;
        // A fixed quality: with a bit rate, the encoder leaves pictures out.
        let how = EncoderConfig::new().skip_frames(false).rate_control_mode(RateControlMode::Off);
        let mut enc = Encoder::with_api_config(openh264::OpenH264API::from_source(), how).map_err(|e| e.to_string())?;
        let mut aus = vec![];
        for n in 0..6 {
            let mut yuv = vec![0u8; w * h * 3 / 2];
            let (luma, chroma) = yuv.split_at_mut(w * h);
            for (y, row) in luma.chunks_mut(w).enumerate() {
                for (x, p) in row.iter_mut().enumerate() {
                    // Moving stripes, with a part that looks like noise.
                    let grain = if y % 64 < 16 { (x * 31 + y * 17 + n * 7) * 13 % 29 } else { 0 };
                    *p = (16 + ((x + 8 * n) / 4 + y / 8) % 190 + grain) as u8;
                }
            }
            for (i, p) in chroma.iter_mut().enumerate() {
                *p = (40 + (i / 7 + n) % 170) as u8;
            }
            aus.push(enc.encode(&YUVBuffer::from_vec(yuv, w, h)).map_err(|e| e.to_string())?.to_vec());
        }
        Ok(Self { size: (w, h), aus })
    }

    /// Milliseconds for one million pixels. The first pictures do not count: they set the decoder up.
    fn time(&self, d: &mut dyn Decoder) -> Result<f32, String> {
        let mut rgba = vec![];
        let mut times = vec![];
        for (n, au) in self.aus.iter().enumerate() {
            let t = Instant::now();
            if d.decode(au, &mut rgba)? != Some(self.size) {
                return Err(format!("no picture for test picture {}", n + 1));
            }
            times.push(t.elapsed().as_secs_f32() * 1000.0);
        }
        // The best time: another program that is busy now must not count for the whole session.
        let best = times.into_iter().skip(2).fold(f32::INFINITY, f32::min);
        Ok(best * 1e6 / (self.size.0 * self.size.1) as f32)
    }

    /// The pictures as NV12, from OpenH264.
    fn right(&self) -> Result<Vec<Vec<u8>>, String> {
        use openh264::formats::YUVSource;
        let mut dec = Software::open()?;
        let (w, h) = self.size;
        let mut all = vec![];
        for au in &self.aus {
            let yuv = dec.decode(au).map_err(|e| e.to_string())?.ok_or("no picture from OpenH264")?;
            let (sy, su, sv) = yuv.strides();
            let mut nv12 = Vec::with_capacity(w * h * 3 / 2);
            for row in yuv.y().chunks(sy).take(h) {
                nv12.extend_from_slice(&row[..w]);
            }
            for (u, v) in yuv.u().chunks(su).zip(yuv.v().chunks(sv)).take(h / 2) {
                nv12.extend(u[..w / 2].iter().zip(&v[..w / 2]).flat_map(|(u, v)| [*u, *v]));
            }
            all.push(nv12);
        }
        Ok(all)
    }
}

// ================================================================ the choice

/// Opens the graphics chip in the background; the answer comes on the channel.
pub type Opener = Arc<dyn Fn() -> mpsc::Receiver<Result<Box<dyn Decoder>, String>> + Send + Sync>;

/// The opener of this computer.
pub fn opener() -> Opener {
    Arc::new(|| {
        let (tx, rx) = mpsc::channel();
        // The tests never use the hardware of the computer that they run on.
        if cfg!(test) {
            let _ = tx.send(Err("not in the tests".into()));
        } else {
            let _ = std::thread::Builder::new().name("tapkvm-open-gpu".into()).spawn(move || {
                let _ = tx.send(worker::open(&worker::spawn_self));
            });
        }
        rx
    })
}

/// What the statistics, the notice and the box get to know.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub id: &'static str,
    pub label: String,
    pub hardware: bool,
    pub claim: Claim,
    /// The claim without a busy moment of the computer.
    pub full_claim: Claim,
    /// Why the graphics chip is not used.
    pub why: Option<String>,
    /// Hardware decoding failed while it was in use: said once.
    pub failed: bool,
}

impl State {
    /// The box of a new connection hears the full claim.
    pub fn new_connection(&mut self) {
        self.claim = self.full_claim;
    }
    /// The decoder, and why it is not the graphics chip.
    fn words(&self) -> String {
        let why = self.why.as_ref().map(|w| format!(". The graphics chip is not used: {w}")).unwrap_or_default();
        format!("{}{why}", self.label)
    }
    /// For Preferences: the choice of the person can be another one, when the hardware failed.
    pub fn in_use(&self) -> String {
        format!("In use now: {}", self.words())
    }
    /// For the details of this viewer on the box (D259).
    pub fn about(&self) -> tapkvm_proto::Control {
        let c = &self.full_claim;
        tapkvm_proto::Control::ClientInfo {
            app: concat!("TapKVM for computers ", env!("CARGO_PKG_VERSION")).into(),
            system: crate::computer::words().into(),
            playing: self.words(),
            hardware: match crate::computer::graphics() {
                "" => format!("Plays up to {}×{} at {}", c.width, c.height, c.fps),
                chips => format!("{chips}. Plays up to {}×{} at {}", c.width, c.height, c.fps),
            },
            keep: true,
        }
    }
    pub fn message(&self) -> tapkvm_proto::Control {
        tapkvm_proto::Control::DecoderInfo {
            decoder: self.id.into(),
            hardware: self.hardware,
            width: self.claim.width,
            height: self.claim.height,
            fps: self.claim.fps,
        }
    }
}

enum Hardware {
    /// The setting permits only software.
    Off,
    Opening(mpsc::Receiver<Result<Box<dyn Decoder>, String>>),
    Ready(Box<dyn Decoder>),
    InUse(Box<dyn Decoder>),
    /// It works, but software plays more. It is closed, and this was its claim.
    Slower(Claim),
    Gone(String),
}

/// What became of one access unit.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Picture(Size),
    /// No picture: before the first keyframe, or the decoder gave none.
    Nothing,
    Error,
}

/// No picture for this long: the graphics chip failed.
const NO_PICTURE: Duration = Duration::from_secs(1);
/// More pictures kept back than this: too much delay.
const MOST_KEPT: u32 = 1;
/// The slowest stream that software must play to stay in the place of a slower graphics chip.
const LEAST_FPS: u32 = 30;
/// A graphics chip that failed is opened again at a new connection. The first time at once,
/// then not before this time, which doubles.
const FIRST_RETRY: Duration = Duration::from_secs(60);
const MOST_RETRY: Duration = Duration::from_secs(3600);
/// A graphics chip that worked for this long before it failed: the waits start again.
const WORKED: Duration = Duration::from_secs(600);

/// The next wait: the first one, then twice as long each time.
fn longer(wait: Duration, first: Duration, most: Duration) -> Duration {
    (wait * 2).clamp(first, most)
}

/// When a graphics chip that failed is opened again.
struct Retry {
    /// There was a new connection since the fault.
    asked: bool,
    not_before: Instant,
    wait: Duration,
    /// Since when the graphics chip is in use.
    used: Instant,
}

impl Retry {
    fn new() -> Self {
        let now = Instant::now();
        Self { asked: false, not_before: now, wait: Duration::ZERO, used: now }
    }
    /// The graphics chip failed, or it could not be opened.
    fn failed(&mut self) {
        (self.asked, self.not_before) = (false, Instant::now() + self.wait);
        self.wait = longer(self.wait, FIRST_RETRY, MOST_RETRY);
    }
    fn is_due(&self) -> bool {
        self.asked && Instant::now() >= self.not_before
    }
}

pub struct Decoding {
    software: Software,
    hardware: Hardware,
    open: Opener,
    setting: Arc<Setting>,
    /// The setting that `hardware` follows.
    want: Want,
    need_key: bool,
    /// The size that the last parameter set gives.
    expected: Option<(u32, u32)>,
    /// Access units since the keyframe that gave no picture, and since when there is none.
    kept: u32,
    waiting: Option<Instant>,
    failed: bool,
    load: load::Load,
    retry: Retry,
    took_ms: f32,
}

impl Decoding {
    pub fn new(open: Opener, setting: Arc<Setting>) -> Result<Self, String> {
        let want = setting.get();
        let hardware = if want == Want::Software { Hardware::Off } else { Hardware::Opening(open()) };
        Ok(Self {
            software: Software::new()?,
            hardware,
            open,
            setting,
            want,
            need_key: true,
            expected: None,
            kept: 0,
            waiting: None,
            took_ms: 0.0,
            failed: false,
            load: load::Load::new(),
            retry: Retry::new(),
        })
    }

    fn current(&mut self) -> &mut dyn Decoder {
        match &mut self.hardware {
            Hardware::InUse(d) => d.as_mut(),
            _ => &mut self.software,
        }
    }

    pub fn state(&self) -> State {
        let (d, hardware): (&dyn Decoder, bool) = match &self.hardware {
            Hardware::InUse(d) => (d.as_ref(), true),
            _ => (&self.software, false),
        };
        let why = match &self.hardware {
            Hardware::Gone(why) => Some(why.clone()),
            Hardware::Slower(_) => Some("the graphics chip is slower than software on this computer".into()),
            _ => None,
        };
        let full_claim = d.claim();
        State { id: d.id(), label: d.label(), hardware, claim: self.load.limit.unwrap_or(full_claim), full_claim, why, failed: self.failed }
    }

    /// The time for a picture, as a moving average. 0: there was none.
    pub fn took_ms(&self) -> f32 {
        self.took_ms
    }

    /// The box accepted a new connection: what failed or was slow before gets a new chance.
    pub fn new_connection(&mut self) {
        self.load.forgive();
        self.retry.asked = true;
    }

    /// Does software stay in the place of a graphics chip with this claim?
    fn software_is_better(&self, chip: Claim) -> bool {
        if self.want == Want::Hardware {
            return false;
        }
        let software = self.software.claim;
        let plays = |(w, h)| software.pixel_rate() >= Claim { width: w, height: h, fps: LEAST_FPS }.pixel_rate();
        chip.is_clearly_below(&software)
            && self.expected.is_none_or(plays)
            && self.load.limit.is_none_or(|now| now.pixel_rate() >= chip.pixel_rate())
    }

    /// The setting and the graphics chip, looked at before a keyframe.
    fn choose(&mut self) {
        let want = self.setting.get();
        // From one use of the graphics chip to the other, a chip that works goes on.
        let goes_on = want != Want::Software && !matches!(self.hardware, Hardware::Off | Hardware::Gone(_));
        let changed = std::mem::replace(&mut self.want, want) != want;
        if changed {
            self.load.software_busy = false;
        }
        if changed && !goes_on {
            // A change of the setting also tries a graphics chip again that failed.
            self.hardware = if want == Want::Software { Hardware::Off } else { Hardware::Opening((self.open)()) };
            self.failed = false;
            self.retry = Retry::new();
            self.fresh();
            let _ = self.software.reset();
        }
        match self.hardware {
            Hardware::Gone(_) if self.retry.is_due() => self.hardware = Hardware::Opening((self.open)()),
            Hardware::Slower(chip) if !self.software_is_better(chip) => {
                self.hardware = Hardware::Opening((self.open)());
            }
            Hardware::InUse(ref d) if !self.load.software_busy && self.software_is_better(d.claim()) => {
                self.hardware = Hardware::Slower(d.claim());
                self.fresh();
                let _ = self.software.reset();
            }
            _ => {}
        }
        if let Hardware::Opening(rx) = &self.hardware {
            self.hardware = match rx.try_recv() {
                Ok(Ok(d)) => Hardware::Ready(d),
                Ok(Err(why)) => self.gone(why),
                Err(mpsc::TryRecvError::Disconnected) => self.gone("it could not be opened".into()),
                Err(mpsc::TryRecvError::Empty) => return,
            };
        }
        if matches!(self.hardware, Hardware::Ready(_))
            && let Hardware::Ready(d) = std::mem::replace(&mut self.hardware, Hardware::Off)
        {
            if self.software_is_better(d.claim()) {
                tracing::info!("video decoding stays in software: {:?} is more than {:?} of {}", self.software.claim, d.claim(), d.label());
                self.hardware = Hardware::Slower(d.claim());
                return;
            }
            // Until the computer has time again, or at a new connection.
            self.load.software_busy = d.claim().is_clearly_below(&self.software.claim);
            self.hardware = Hardware::InUse(d);
            self.failed = false;
            self.retry.used = Instant::now();
            self.fresh();
        }
    }

    fn gone(&mut self, why: String) -> Hardware {
        self.retry.failed();
        Hardware::Gone(why)
    }

    /// Another decoder: the counters start again.
    fn fresh(&mut self) {
        (self.kept, self.waiting) = (0, None);
        self.load.restart();
    }

    fn give_up(&mut self, why: String) {
        tracing::warn!("hardware video decoding stopped: {why}");
        if self.retry.used.elapsed() >= WORKED {
            self.retry.wait = Duration::ZERO;
        }
        self.hardware = self.gone(why);
        self.failed = true;
        self.fresh();
        let _ = self.software.reset();
    }

    /// One access unit. `rgba` gets the picture.
    pub fn feed(&mut self, au: &[u8], keyframe: bool, reset: bool, rgba: &mut Vec<u8>) -> Step {
        if reset {
            self.need_key = true;
            self.kept = 0;
            self.waiting = None;
            if let Err(e) = self.current().reset()
                && matches!(self.hardware, Hardware::InUse(_))
            {
                self.give_up(e);
            }
        }
        if self.need_key && !keyframe {
            return Step::Nothing;
        }
        if keyframe {
            // First the size: the choice depends on it.
            self.expected = h264::info(au).map(|i| (i.width, i.height)).or(self.expected);
            self.choose();
            self.kept = 0;
        }
        self.need_key = false;
        let start = Instant::now();
        let got = self.current().decode(au, rgba);
        if matches!(self.hardware, Hardware::InUse(_)) {
            let Err(why) = self.check(&got, start) else {
                if let Ok(Some(s)) = got {
                    self.measured(s, start);
                    return Step::Picture(s);
                }
                return Step::Nothing;
            };
            self.give_up(why);
            // A keyframe needs no picture before it: the software shows it now.
            self.need_key = true;
            return if keyframe { self.feed(au, true, false, rgba) } else { Step::Error };
        }
        // Damaged data before it can leave OpenH264 in a state in which it refuses a good keyframe:
        // a new decoder gets it one more time.
        let got = if keyframe && got.is_err() { self.current().reset().and_then(|()| self.current().decode(au, rgba)) } else { got };
        match got {
            Ok(Some(s)) => {
                self.measured(s, start);
                Step::Picture(s)
            }
            Ok(None) => Step::Nothing,
            Err(_) => {
                self.need_key = true;
                Step::Error
            }
        }
    }

    fn measured(&mut self, size: Size, start: Instant) {
        let claim = self.current().claim();
        self.load.picture(size, start, claim);
        let took = start.elapsed().as_secs_f32() * 1000.0;
        self.took_ms = if self.took_ms == 0.0 { took } else { self.took_ms * 0.9 + took * 0.1 };
    }

    /// Is the answer of the graphics chip good?
    fn check(&mut self, got: &Result<Option<Size>, String>, start: Instant) -> Result<(), String> {
        match got {
            Err(e) => Err(e.clone()),
            Ok(Some((w, h))) => {
                self.waiting = None;
                match self.expected {
                    Some((ew, eh)) if (ew as usize, eh as usize) != (*w, *h) => Err(format!("a picture of {w}×{h} in place of {ew}×{eh}")),
                    _ => Ok(()),
                }
            }
            Ok(None) => {
                self.kept += 1;
                if self.waiting.get_or_insert(start).elapsed() >= NO_PICTURE {
                    Err("no picture for 1 second".into())
                } else if self.kept > MOST_KEPT {
                    Err("it holds pictures back".into())
                } else {
                    Ok(())
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/decode.rs"]
pub(crate) mod tests;
