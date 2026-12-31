//! What the engine needs from the app: the functions of `TapkvmApp`, behind the traits of the engine.

use std::any::Any;
use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tapkvm_mobile::decoder::{Hardware, HwError, Place, Screen, Shown};
use tapkvm_mobile::live::Frame;
use tapkvm_mobile::sound::{Decoder, Device, Phone};
use tapkvm_mobile::store::Sealer;
use tapkvm_proto::audio_out::Jitter;
use tapkvm_proto::h264::Info;

/// As in `ios/tapkvm.h`, which says what each function does.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TapkvmApp {
    pub seal: extern "C" fn(open: bool, data: *const u8, len: usize, out: *mut u8, room: usize) -> isize,
    pub picture: extern "C" fn(rgba: *const u8, w: usize, h: usize),
    pub log: extern "C" fn(line: *const c_char),
    pub sound_open: extern "C" fn() -> u32,
    pub sound_close: extern "C" fn(),
    pub opus_new: extern "C" fn() -> *mut c_void,
    pub opus_decode: extern "C" fn(decoder: *mut c_void, packet: *const u8, len: usize, out: *mut f32, room: usize) -> isize,
    pub opus_free: extern "C" fn(decoder: *mut c_void),
    pub video_open: extern "C" fn() -> *mut c_void,
    pub video_decode: extern "C" fn(decoder: *mut c_void, unit: *const u8, len: usize) -> i32,
    pub video_close: extern "C" fn(decoder: *mut c_void),
}

/// The token of a box, sealed with a key in the keychain of the device.
pub struct Keychain(pub TapkvmApp);

impl Keychain {
    fn call(&self, open: bool, data: &[u8]) -> Option<Vec<u8>> {
        // The seal adds a number and a check: 28 bytes.
        let mut out = vec![0; data.len() + 64];
        let n = (self.0.seal)(open, data.as_ptr(), data.len(), out.as_mut_ptr(), out.len());
        out.truncate(usize::try_from(n).ok().filter(|n| *n <= out.len())?);
        Some(out)
    }
}

impl Sealer for Keychain {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        self.call(false, plain)
    }
    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        self.call(true, sealed)
    }
}

/// The picture of the viewer.
pub struct Pictures(pub TapkvmApp);

impl Screen for Pictures {
    fn draw(&self, f: &Frame) {
        // The app reads all of it: a picture without all its bytes is not shown.
        if f.w > 0 && f.h > 0 && f.w.checked_mul(f.h).and_then(|n| n.checked_mul(4)) == Some(f.rgba.len()) {
            (self.0.picture)(f.rgba.as_ptr(), f.w, f.h);
        }
    }
    /// The layer of the viewer takes pictures from software and from hardware, in any order.
    fn place(&self) -> Place {
        Place::Ready
    }
    fn open(&self, _name: &str, s: &Info, _way: tapkvm_mobile::memory::Way) -> Result<Box<dyn Hardware>, HwError> {
        let d = (self.0.video_open)();
        if d.is_null() {
            return Err(HwError::Failed("iOS has no video hardware".into()));
        }
        Ok(Box::new(Video { app: self.0, decoder: d, size: (s.width, s.height), shown: None }))
    }
}

/// The video hardware. Swift shows its pictures itself.
struct Video {
    app: TapkvmApp,
    decoder: *mut c_void,
    size: (u32, u32),
    shown: Option<Shown>,
}

// SAFETY: one thread at a time uses the decoder, and Swift does not tie it to a thread.
unsafe impl Send for Video {}

impl Hardware for Video {
    fn put(&mut self, data: &[u8], packet: u64) -> Result<bool, HwError> {
        match (self.app.video_decode)(self.decoder, data.as_ptr(), data.len()) {
            1 => {
                let count = self.shown.map_or(0, |s| s.count) + 1;
                self.shown = Some(Shown { w: self.size.0, h: self.size.1, packet, count });
                Ok(true)
            }
            0 => Ok(true),
            _ => Err(HwError::Failed("VideoToolbox cannot decode this video".into())),
        }
    }
    fn take(&mut self, wait: Duration) -> Result<Option<Shown>, HwError> {
        // The picture comes during `put`: there is nothing to wait for, but for the next packet.
        if self.shown.is_none() {
            std::thread::sleep(wait.min(Duration::from_millis(2)));
        }
        Ok(self.shown.take())
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        (self.app.video_close)(self.decoder);
    }
}

/// The open sound device: what it plays next, and its mark for "gone".
type Playing = (Arc<Mutex<Jitter>>, Arc<AtomicBool>);

static PLAYING: Mutex<Option<Playing>> = Mutex::new(None);

fn playing() -> Option<Playing> {
    PLAYING.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The next sound of the open device.
pub fn fill(out: &mut [f32]) {
    if let Some((queue, _)) = playing() {
        queue.lock().unwrap_or_else(PoisonError::into_inner).fill(out);
    }
}

pub fn lost() {
    if let Some((_, gone)) = playing() {
        gone.store(true, Ordering::Relaxed);
    }
}

/// The speaker or the headphones, as iOS selects.
pub struct Speaker(pub TapkvmApp);

/// Closes the device with the engine's `Device`.
struct Close(TapkvmApp);

impl Drop for Close {
    fn drop(&mut self) {
        *PLAYING.lock().unwrap_or_else(PoisonError::into_inner) = None;
        (self.0.sound_close)();
    }
}

impl Phone for Speaker {
    fn device(&self) -> Result<Device, String> {
        let rate = (self.0.sound_open)();
        if !(8_000..=192_000).contains(&rate) {
            return Err("no sound device".into());
        }
        let queue = Arc::new(Mutex::new(Jitter::new(rate, 2)));
        let lost = Arc::new(AtomicBool::new(false));
        *PLAYING.lock().unwrap_or_else(PoisonError::into_inner) = Some((queue.clone(), lost.clone()));
        let handle: Box<dyn Any> = Box::new(Close(self.0));
        Ok(Device { rate, queue, lost, handle })
    }
    fn decoder(&self) -> Result<Box<dyn Decoder>, String> {
        let d = (self.0.opus_new)();
        if d.is_null() { Err("iOS has no Opus decoder".into()) } else { Ok(Box::new(Opus(self.0, d))) }
    }
}

struct Opus(TapkvmApp, *mut c_void);

/// The longest Opus packet: 120 ms, two channels.
const ROOM: usize = 5_760 * 2;

impl Decoder for Opus {
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        let from = out.len();
        out.resize(from + ROOM, 0.0);
        let n = (self.0.opus_decode)(self.1, packet.as_ptr(), packet.len(), out[from..].as_mut_ptr(), ROOM);
        let good = usize::try_from(n).ok().filter(|n| *n <= ROOM);
        out.truncate(from + good.unwrap_or(0));
        good.map(|_| ()).ok_or_else(|| "the sound of the box cannot be decoded".into())
    }
}

impl Drop for Opus {
    fn drop(&mut self) {
        (self.0.opus_free)(self.1);
    }
}

struct Log(TapkvmApp);

impl log::Log for Log {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata())
            && let Ok(line) = CString::new(format!("{}: {}", r.level(), r.args()))
        {
            (self.0.log)(line.as_ptr());
        }
    }
    fn flush(&self) {}
}

/// The log of the engine goes to the log of iOS.
pub fn log_to(app: TapkvmApp) {
    if log::set_boxed_logger(Box::new(Log(app))).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}
