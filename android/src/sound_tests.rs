use super::*;
use std::sync::atomic::AtomicUsize;

/// 20 packets of 20 ms: a tone of 1 kHz at half volume in stereo, made with GStreamer's opusenc.
pub(crate) fn tone() -> Vec<Vec<u8>> {
    let mut b = include_bytes!("fixtures/tone-1khz.opus-packets").as_slice();
    let mut all = vec![];
    while let [l, h, rest @ ..] = b {
        let (p, next) = rest.split_at(usize::from(u16::from_le_bytes([*l, *h])));
        all.push(p.to_vec());
        b = next;
    }
    all
}

/// The queue of a device, and its mark for "gone".
type Opened = (Arc<Mutex<Jitter>>, Arc<AtomicBool>);

/// The devices that a test opened, the last one last. `fail`: this many tries fail first.
#[derive(Default)]
pub(crate) struct Bench {
    queues: Mutex<Vec<Opened>>,
    tries: AtomicUsize,
    fail: AtomicUsize,
    decoders: AtomicUsize,
    open_now: Arc<AtomicUsize>,
}

/// Counts the devices that are open.
struct Handle(Arc<AtomicUsize>);
impl Drop for Handle {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The decoder of the desktop client. A packet that is not Opus is an error, as it is with MediaCodec.
struct Library(opus_decoder::OpusDecoder);
impl Decoder for Library {
    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        let mut pcm = [0f32; 5760 * 2];
        let n = self.0.decode_float(packet, &mut pcm, false).map_err(|e| format!("{e:?}"))?;
        out.extend(&pcm[..n * 2]);
        Ok(())
    }
}

impl Phone for Arc<Bench> {
    fn device(&self) -> Result<Device, String> {
        self.tries.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) > 0 {
            self.fail.fetch_sub(1, Ordering::SeqCst);
            return Err("busy".into());
        }
        let (queue, lost) = (Arc::new(Mutex::new(Jitter::new(48_000, 2))), Arc::new(AtomicBool::new(false)));
        self.queues.lock().unwrap().push((queue.clone(), lost.clone()));
        self.open_now.fetch_add(1, Ordering::SeqCst);
        Ok(Device { rate: 48_000, queue, lost, handle: Box::new(Handle(self.open_now.clone())) })
    }
    fn decoder(&self) -> Result<Box<dyn Decoder>, String> {
        self.decoders.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Library(opus_decoder::OpusDecoder::new(48_000, 2).unwrap())))
    }
}

impl Bench {
    pub(crate) fn sound(self: &Arc<Self>) -> Arc<Sound> {
        Arc::new(Sound::new(Box::new(self.clone())))
    }
    fn open(&self) -> usize {
        self.open_now.load(Ordering::SeqCst)
    }
    fn tries(&self) -> usize {
        self.tries.load(Ordering::SeqCst)
    }
    /// What the speaker of the last device plays next.
    pub(crate) fn heard(&self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        if let Some((q, _)) = self.queues.lock().unwrap().last() {
            q.lock().unwrap().fill(&mut out);
        }
        out
    }
}

/// The strength of `hz` in the left channel.
pub(crate) fn level(x: &[f32], hz: f32) -> f32 {
    let (mut s, mut c) = (0.0, 0.0);
    for (i, v) in x.chunks(2).map(|f| f[0]).enumerate() {
        let a = std::f32::consts::TAU * hz * i as f32 / 48_000.0;
        s += v * a.sin();
        c += v * a.cos();
    }
    2.0 * s.hypot(c) / (x.len() / 2) as f32
}

fn player(b: &Arc<Bench>) -> (Player, Arc<Sound>) {
    let s = b.sound();
    (Player::new(s.clone(), Arc::default()), s)
}

fn pk(data: &[u8], generation: u16) -> Packet {
    Packet { generation, data: data.to_vec() }
}

fn said(p: &Player) -> String {
    p.stats.lock().unwrap().sound.clone()
}

#[test]
fn the_tone_of_the_box_comes_out_of_the_speaker() {
    let b = Arc::new(Bench::default());
    let (mut p, _) = player(&b);
    let t = Instant::now();
    for d in &tone()[..12] {
        p.packet(&pk(d, 1), t);
    }
    assert_eq!((b.tries(), b.open()), (1, 1), "one device for the stream");
    assert!(p.stats.lock().unwrap().playing);
    b.heard(48 * 60); // the start: Opus and the buffer fade in
    let x = b.heard(48 * 100);
    assert!((level(&x, 1000.0) - 0.5).abs() < 0.08, "{}", level(&x, 1000.0));
    assert!(level(&x, 700.0) < 0.02);
    assert!(said(&p).ends_with(" 0 gaps"), "{}", said(&p));
}

#[test]
fn off_fades_out_and_closes_the_device_and_on_opens_it_again() {
    let b = Arc::new(Bench::default());
    let (mut p, s) = player(&b);
    let (t, all) = (Instant::now(), tone());
    for d in &all[..6] {
        p.packet(&pk(d, 1), t);
    }
    s.set(false, 100);
    p.packet(&pk(&all[6], 1), t);
    assert_eq!((b.open(), said(&p).as_str()), (1, "off"), "it fades out first");
    assert!(!p.stats.lock().unwrap().playing);
    assert_eq!(b.queues.lock().unwrap()[0].0.lock().unwrap().level(), 0, "nothing more is played");
    p.packet(&pk(&all[7], 1), t + FADE);
    assert_eq!(b.open(), 0);
    p.packet(&pk(&all[8], 1), t + 3 * FADE);
    p.idle(t + 4 * FADE);
    assert_eq!((b.open(), b.tries()), (0, 1), "off opens nothing");
    s.set(true, 100);
    p.packet(&pk(&all[9], 1), t + 5 * FADE);
    assert_eq!((b.open(), b.tries()), (1, 2));
}

#[test]
fn the_volume_is_a_square_and_changes_without_a_click() {
    let b = Arc::new(Bench::default());
    let (mut p, s) = player(&b);
    let (t, all) = (Instant::now(), tone());
    s.set(true, 50);
    for d in &all[..7] {
        p.packet(&pk(d, 1), t);
    }
    s.set(true, 900); // 100 is the most
    for d in &all[7..10] {
        p.packet(&pk(d, 1), t);
    }
    b.heard(48 * 60);
    let quiet = level(&b.heard(48 * 50), 1000.0);
    assert!((quiet - 0.125).abs() < 0.02, "a quarter of 0.5: {quiet}");
    let x = b.heard(48 * 80);
    let loud = level(&x[48 * 50 * 2..], 1000.0);
    assert!((loud - 0.5).abs() < 0.08, "{loud}");
    // 1 kHz at 0.5 moves 0.066 a sample at most. A click moves more.
    let jump = x.chunks(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(jump < 0.08, "{jump}");
}

#[test]
fn off_and_on_again_at_once_keeps_the_device() {
    let b = Arc::new(Bench::default());
    let (mut p, s) = player(&b);
    let (t, all) = (Instant::now(), tone());
    p.packet(&pk(&all[0], 1), t);
    s.set(false, 100);
    p.packet(&pk(&all[1], 1), t);
    s.set(true, 100);
    p.packet(&pk(&all[2], 1), t + FADE / 2);
    p.packet(&pk(&all[3], 1), t + 3 * FADE);
    p.idle(t + 4 * FADE);
    assert_eq!((b.open(), b.tries()), (1, 1));
}

#[test]
fn the_device_closes_when_no_sound_comes() {
    let b = Arc::new(Bench::default());
    let (mut p, _) = player(&b);
    let t = Instant::now();
    p.packet(&pk(&tone()[0], 1), t);
    p.idle(t + IDLE - FADE);
    assert_eq!(b.open(), 1);
    p.idle(t + IDLE);
    p.idle(t + IDLE + FADE);
    assert_eq!((b.open(), said(&p).as_str()), (0, "none"));
}

#[test]
fn a_device_that_is_gone_is_opened_again_at_once() {
    let b = Arc::new(Bench::default());
    let (mut p, _) = player(&b);
    let (t, all) = (Instant::now(), tone());
    p.packet(&pk(&all[0], 1), t);
    b.queues.lock().unwrap()[0].1.store(true, Ordering::Relaxed); // the headphones are out
    p.packet(&pk(&all[1], 1), t);
    assert_eq!((b.open(), b.tries()), (1, 2));
}

#[test]
fn a_device_that_does_not_open_is_tried_again_with_longer_waits() {
    let b = Arc::new(Bench::default());
    b.fail.store(3, Ordering::SeqCst);
    let (mut p, _) = player(&b);
    let (t, d) = (Instant::now(), tone().remove(0));
    let mut at = vec![];
    for ms in (0..20_000).step_by(20) {
        let before = b.tries();
        p.packet(&pk(&d, 1), t + Duration::from_millis(ms));
        if b.tries() > before {
            at.push(ms);
        }
    }
    assert_eq!(at, [0, 2_000, 6_000, 14_000]);
    assert_eq!(b.open(), 1);
}

#[test]
fn a_new_encoder_on_the_box_starts_with_an_empty_queue() {
    let b = Arc::new(Bench::default());
    let (mut p, _) = player(&b);
    let (t, all) = (Instant::now(), tone());
    let queued = || b.queues.lock().unwrap()[0].0.lock().unwrap().level();
    for d in &all[..4] {
        p.packet(&pk(d, 1), t);
    }
    assert!(queued() > 48 * 60);
    p.packet(&pk(&all[0], 2), t);
    assert!(queued() <= 48 * 20, "{}", queued());
}

/// A packet that the decoder refuses: a pause and a new decoder, not a new one for each packet.
#[test]
fn after_a_bad_packet_a_new_decoder_plays_on() {
    let b = Arc::new(Bench::default());
    let (mut p, _) = player(&b);
    let (t, all) = (Instant::now(), tone());
    p.packet(&pk(&all[0], 1), t);
    for _ in 0..50 {
        p.packet(&pk(&[0xff; 3], 1), t); // three frames of no known size
    }
    assert_eq!(b.decoders.load(Ordering::SeqCst), 1);
    assert!(said(&p).starts_with("failed ("), "{}", said(&p));
    for d in &all[..12] {
        p.packet(&pk(d, 1), t + RETRY);
    }
    assert_eq!((b.decoders.load(Ordering::SeqCst), b.tries()), (2, 1), "the device stays open");
    b.heard(48 * 60);
    assert!(level(&b.heard(48 * 100), 1000.0) > 0.4);
    assert_eq!(p.wait, RETRY, "the next failure waits the short time again");
}

#[test]
fn a_message_that_is_not_sound_is_no_packet() {
    assert!(packet(&[]).is_none() && packet(&[1, 2, 3]).is_none());
}
