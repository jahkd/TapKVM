//! The sound of a stream (D226): Opus from the box to the speaker of the phone.
//!
//! The packets go through the jitter buffer of the desktop client (`audio_out`, D134), on a
//! thread of their own: opening a sound device takes time, and the network must not wait.
//! The device and the Opus decoder of Android are in sound_sys.rs. They are open only while
//! sound comes and *Sound* is on.

use crate::live::Stats;
use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::audio_out::{Jitter, Resampler};
use tapkvm_proto::{FrameHeader, MediaKind};

#[cfg(test)]
#[path = "sound_tests.rs"]
pub(crate) mod tests;

/// An open sound device: it plays what is in `queue` (two channels).
pub struct Device {
    pub rate: u32,
    pub queue: Arc<Mutex<Jitter>>,
    /// Set by the device when it is gone, for example with the headphones.
    pub lost: Arc<AtomicBool>,
    /// Keeps the device open.
    pub handle: Box<dyn Any>,
}

/// An Opus decoder: 48 kHz, two channels.
pub trait Decoder {
    /// Decode one packet. The samples that are ready go to the end of `out`: a decoder can
    /// give them with a later packet. After an error, the decoder is not used again.
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), String>;
}

/// What this phone plays sound with.
pub trait Phone: Send + Sync {
    fn device(&self) -> Result<Device, String>;
    fn decoder(&self) -> Result<Box<dyn Decoder>, String>;
}

/// No sound device (tests, and systems other than Android).
struct Silent;

impl Phone for Silent {
    fn device(&self) -> Result<Device, String> {
        Err("no sound device".into())
    }
    fn decoder(&self) -> Result<Box<dyn Decoder>, String> {
        Err("no decoder".into())
    }
}

/// *Sound* in the viewer, and the phone that plays it.
pub struct Sound {
    on: AtomicBool,
    /// 0 to 100.
    volume: AtomicU32,
    phone: Box<dyn Phone>,
}

impl Default for Sound {
    fn default() -> Self {
        Self::new(Box::new(Silent))
    }
}

/// One packet of sound from the box.
pub struct Packet {
    pub generation: u16,
    pub data: Vec<u8>,
}

/// The packet in a binary message of the stream, if it is sound.
pub fn packet(message: &[u8]) -> Option<Packet> {
    let (h, data) = FrameHeader::decode(message).ok()?;
    (h.kind == MediaKind::Audio).then(|| Packet { generation: h.generation, data: data.to_vec() })
}

/// Packets that wait for the thread (20 ms each). More than this only while a device opens.
const WAITING: usize = 50;
/// Without a packet for this long, the device is closed.
const IDLE: Duration = Duration::from_secs(5);
/// The time to fade out before the device is closed.
const FADE: Duration = Duration::from_millis(100);
/// After a failed try to open the device or the decoder: the first wait, and the longest.
const RETRY: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);

impl Sound {
    pub fn new(phone: Box<dyn Phone>) -> Self {
        Self { on: AtomicBool::new(true), volume: AtomicU32::new(100), phone }
    }

    /// On or off, and the volume from 0 to 100. The volume keys of the phone come on top.
    pub fn set(&self, on: bool, volume: u32) {
        self.on.store(on, Ordering::Relaxed);
        self.volume.store(volume.min(100), Ordering::Relaxed);
    }

    pub fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// What each sample is multiplied by: the square of the volume, as in the desktop client,
    /// because it then sounds even over the whole slider.
    fn gain(&self) -> f32 {
        let v = self.volume.load(Ordering::Relaxed) as f32 / 100.0;
        v * v
    }

    /// The thread that plays one stream. It ends when the sender is gone.
    pub fn play(self: Arc<Self>, stats: Arc<Mutex<Stats>>) -> SyncSender<Packet> {
        let (tx, rx) = sync_channel(WAITING);
        std::thread::spawn(move || Player::new(self, stats).run(&rx));
        tx
    }
}

struct Player {
    sound: Arc<Sound>,
    stats: Arc<Mutex<Stats>>,
    device: Option<Device>,
    decoder: Option<Box<dyn Decoder>>,
    resampler: Resampler,
    /// The gain at the end of the last packet.
    gain: f32,
    generation: Option<u16>,
    last_packet: Instant,
    /// When the queue started to fade out for the close.
    closing: Option<Instant>,
    retry_at: Option<Instant>,
    wait: Duration,
}

impl Player {
    fn new(sound: Arc<Sound>, stats: Arc<Mutex<Stats>>) -> Self {
        let gain = sound.gain();
        Self {
            sound,
            stats,
            device: None,
            decoder: None,
            resampler: Resampler::default(),
            gain,
            generation: None,
            last_packet: Instant::now(),
            closing: None,
            retry_at: None,
            wait: RETRY,
        }
    }

    fn run(mut self, rx: &Receiver<Packet>) {
        loop {
            match rx.recv_timeout(FADE) {
                Ok(p) => self.packet(&p, Instant::now()),
                Err(RecvTimeoutError::Timeout) => self.idle(Instant::now()),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn say(&self, text: String) {
        let mut s = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        s.sound = text;
        s.playing = self.device.is_some() && self.closing.is_none();
    }

    /// Fade out, then close the device.
    fn close(&mut self, now: Instant) {
        let Some(d) = &self.device else { return };
        match self.closing {
            None => {
                d.queue.lock().unwrap_or_else(|e| e.into_inner()).clear();
                self.closing = Some(now);
            }
            Some(t) if now.saturating_duration_since(t) >= FADE => {
                self.device = None;
                self.decoder = None;
                self.closing = None;
            }
            Some(_) => {}
        }
    }

    /// No packet came.
    fn idle(&mut self, now: Instant) {
        let off = !self.sound.on();
        if off || self.closing.is_some() || now.saturating_duration_since(self.last_packet) >= IDLE {
            self.close(now);
            self.say(if off { "off" } else { "none" }.into());
        }
    }

    fn packet(&mut self, p: &Packet, now: Instant) {
        self.last_packet = now;
        if !self.sound.on() {
            self.close(now);
            return self.say("off".into());
        }
        self.closing = None;
        if self.device.as_ref().is_some_and(|d| d.lost.load(Ordering::Relaxed)) {
            log::info!("tapkvm: the sound device is gone, open the new one");
            self.device = None;
            self.retry_at = None;
        }
        // A new encoder on the box: nothing of the old sound goes into the new one.
        if self.generation.replace(p.generation).is_some_and(|g| g != p.generation) {
            self.decoder = None;
            self.resampler = Resampler::default();
            if let Some(d) = &self.device {
                d.queue.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
        }
        if self.retry_at.is_some_and(|t| now < t) {
            return;
        }
        if let Err(e) = self.play(p) {
            log::warn!("tapkvm: no sound: {e}");
            self.decoder = None;
            self.say(format!("failed ({e})"));
            self.retry_at = Some(now + self.wait);
            self.wait = (self.wait * 2).min(RETRY_MAX);
        }
    }

    /// Open what is not open, then decode the packet into the queue of the device.
    fn play(&mut self, p: &Packet) -> Result<(), String> {
        let phone = &self.sound.phone;
        let d = match &mut self.device {
            Some(d) => d,
            none => {
                self.resampler = Resampler::default();
                none.insert(phone.device()?)
            }
        };
        let decoder = match &mut self.decoder {
            Some(x) => x,
            none => none.insert(phone.decoder()?),
        };
        let mut pcm = Vec::new();
        decoder.decode(&p.data, &mut pcm)?;
        if pcm.is_empty() {
            return Ok(());
        }
        (self.retry_at, self.wait) = (None, RETRY);
        // A new volume comes in over the packet: a jump would click.
        let (from, to, frames) = (self.gain, self.sound.gain(), pcm.len() / 2);
        for (i, f) in pcm.chunks_mut(2).enumerate() {
            let g = from + (to - from) * (i + 1) as f32 / frames as f32;
            f.iter_mut().for_each(|s| *s *= g);
        }
        self.gain = to;
        let mut q = d.queue.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::with_capacity(pcm.len() + 16);
        self.resampler.process(&pcm, pcm.len() / 2, 48_000.0 / f64::from(d.rate) * q.speed(), 2, &mut out);
        q.push(&out);
        let text = format!("{} of {} ms, {} gaps", q.ms(q.level()), q.ms(q.target()), q.underruns);
        let (gaps, buffer) = (q.underruns, q.ms(q.level()));
        drop(q);
        self.say(text);
        let mut s = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        (s.sound_gaps, s.sound_buffer_ms) = (gaps, buffer);
        Ok(())
    }
}
