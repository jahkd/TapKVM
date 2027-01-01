//! The choice of the decoder and the way back to software, with a stand-in for
//! the video hardware and the surface of the phone.

use super::*;
use openh264::formats::{RgbaSliceU8, YUVBuffer};

pub(crate) const CAPS: &str = r#"{"name":"c2.maker.avc.decoder","lowLatency":true,"minWidth":32,"minHeight":32,"maxWidth":640,"maxHeight":480,
    "modes":[{"width":640,"height":480,"fps":60},{"width":320,"height":240,"fps":120}]}"#;

fn key(w: usize, h: usize) -> Vec<u8> {
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 90, 200, 255]).collect();
    openh264::encoder::Encoder::new().unwrap().encode(&YUVBuffer::from_rgb_source(RgbaSliceU8::new(&rgba, (w, h)))).unwrap().to_vec()
}

/// What the stand-in hardware does.
#[derive(Clone, Default)]
struct Plan {
    open: Option<String>,
    /// Only the decoders with these names open.
    only: Option<&'static [&'static str]>,
    /// The surface goes away while the decoder opens.
    gone: bool,
    put: Option<String>,
    /// It has no room, or it shows nothing.
    full: bool,
    silent: bool,
    /// Only in this way.
    silent_in: Option<Way>,
    /// It keeps this many packets back.
    holds: usize,
    size: Option<(u32, u32)>,
    /// It takes this long to open.
    slow: Duration,
}

#[derive(Default)]
struct State {
    place: Option<Place>,
    /// For each decoder that opened: how its pictures come.
    ways: Vec<Way>,
    kept: bool,
    asked: u32,
    plan: Plan,
    /// Each decoder that opened: its size.
    opened: Vec<(String, u32, u32)>,
    /// The packets of the hardware, and the sizes that software drew.
    put: Vec<u64>,
    bytes: Vec<Vec<u8>>,
    drawn: Vec<(usize, usize)>,
    /// A pixel in the middle of the last software picture.
    pixel: [u8; 3],
    /// Decoders that are open now.
    open_now: u32,
    /// The number of the surface: a decoder on an old one is gone.
    surface: u32,
}

#[derive(Clone, Default)]
struct Phone(Arc<Mutex<State>>);

struct Fake {
    phone: Phone,
    surface: u32,
    way: Way,
    size: (u32, u32),
    waiting: VecDeque<u64>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.phone.0.lock().unwrap().open_now -= 1;
    }
}

impl Hardware for Fake {
    fn put(&mut self, data: &[u8], packet: u64) -> Result<bool, HwError> {
        let mut s = self.phone.0.lock().unwrap();
        if s.surface != self.surface {
            return Err(HwError::Gone);
        }
        if let Some(e) = &s.plan.put {
            return Err(HwError::Failed(e.clone()));
        }
        if s.plan.full {
            return Ok(false);
        }
        s.put.push(packet);
        s.bytes.push(data.to_vec());
        self.waiting.push_back(packet);
        Ok(true)
    }

    fn take(&mut self, _wait: Duration) -> Result<Option<Shown>, HwError> {
        let s = self.phone.0.lock().unwrap();
        if s.surface != self.surface {
            return Err(HwError::Gone);
        }
        if s.plan.silent || s.plan.silent_in == Some(self.way) || self.waiting.len() <= s.plan.holds {
            return Ok(None);
        }
        let done: Vec<u64> = self.waiting.drain(..self.waiting.len() - s.plan.holds).collect();
        let (w, h) = s.plan.size.unwrap_or(self.size);
        Ok(Some(Shown { w, h, packet: *done.last().unwrap(), count: done.len() as u64 }))
    }
}

impl Screen for Phone {
    fn draw(&self, f: &Frame) {
        let mut s = self.0.lock().unwrap();
        // As window.rs: nothing on a new surface that the hardware takes.
        if s.kept && s.place == Some(Place::Ready) {
            return;
        }
        s.drawn.push((f.w, f.h));
        s.pixel = f.rgba[(f.h / 2 * f.w + f.w / 2) * 4..][..3].try_into().unwrap();
        s.place = s.place.map(|p| if p == Place::Ready { Place::Used } else { p });
    }
    fn place(&self) -> Place {
        self.0.lock().unwrap().place.unwrap_or(Place::None)
    }
    fn keep_for_hardware(&self, on: bool) {
        self.0.lock().unwrap().kept = on;
    }
    fn new_surface(&self) {
        self.0.lock().unwrap().asked += 1;
    }
    fn open(&self, name: &str, s: &Info, way: Way) -> Result<Box<dyn Hardware>, HwError> {
        let mut st = self.0.lock().unwrap();
        assert_eq!(st.place, Some(Place::Ready), "never on a surface that software used");
        if let Some(e) = &st.plan.open {
            return Err(HwError::Failed(e.clone()));
        }
        if st.plan.only.is_some_and(|o| !o.contains(&name)) {
            return Err(HwError::Failed(format!("{name}, configure: ErrorUnknown")));
        }
        if std::mem::take(&mut st.plan.gone) {
            st.place = None;
            return Err(HwError::Gone);
        }
        std::thread::sleep(st.plan.slow);
        st.opened.push((name.to_string(), s.width, s.height));
        st.open_now += 1;
        st.ways.push(way);
        assert_eq!(st.open_now, 1, "one decoder at a time");
        Ok(Box::new(Fake { phone: self.clone(), surface: st.surface, way, size: (s.width, s.height), waiting: VecDeque::new() }))
    }
}

impl Phone {
    fn with(plan: Plan) -> Self {
        let p = Phone::default();
        *p.0.lock().unwrap() = State { place: Some(Place::Ready), plan, ..Default::default() };
        p
    }

    /// The screen gives a surface that nobody used.
    fn fresh_surface(&self) {
        let mut s = self.0.lock().unwrap();
        s.surface += 1;
        s.place = Some(Place::Ready);
    }

    fn s(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
    // Each lets go of the lock, so that one line can use more than one.
    fn opened(&self) -> usize {
        self.s().opened.len()
    }
    fn open_now(&self) -> u32 {
        self.s().open_now
    }
    fn drawn(&self) -> usize {
        self.s().drawn.len()
    }
    fn put(&self) -> usize {
        self.s().put.len()
    }
    fn asked(&self) -> u32 {
        self.s().asked
    }
}

struct Rig {
    p: Player,
    phone: Phone,
    info: watch::Receiver<Control>,
}

fn rig(phone: Phone, caps: &str) -> Rig {
    let decoding = Arc::new(Decoding::with(true));
    decoding.set_caps(caps);
    let (tx, info) = watch::channel(decoding.info(false));
    let mut p = Player::new(Arc::new(phone.clone()), decoding, Default::default(), Default::default(), Default::default(), tx);
    p.patience = Duration::from_millis(40);
    Rig { p, phone, info }
}

impl Rig {
    fn send(&mut self, key: bool, data: &[u8]) {
        self.p.packet(&Packet { key, reset: false, data: data.to_vec() });
        self.p.tick();
    }
    fn stats(&self) -> Stats {
        self.p.stats().clone()
    }
    /// The stream was told to ask the box for a keyframe.
    fn asks_for_key(&self) -> bool {
        self.p.broken.swap(false, Ordering::Relaxed)
    }
    fn hardware_told(&self) -> bool {
        matches!(&*self.info.borrow(), Control::DecoderInfo { hardware: true, .. })
    }
}

#[test]
fn the_hardware_plays_from_the_first_keyframe() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    r.send(false, &[0, 0, 1, 0x41, 1]);
    assert!(r.phone.opened() == 0, "nothing before a keyframe");
    r.send(true, &key(64, 48));
    r.send(false, &[0, 0, 1, 0x41, 1]);
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.s().opened, [("c2.maker.avc.decoder".to_string(), 64, 48)], "one decoder for one size");
    assert_eq!(r.phone.put(), 3);
    assert!(r.phone.drawn() == 0, "software drew nothing on the surface");
    let s = r.stats();
    assert_eq!((s.frames_decoded, s.size, s.waiting), (3, (64, 48), 0));
    assert_eq!(s.decoder, "c2.maker.avc.decoder (hardware)");
    assert!(s.first_frame_ms.is_none() && s.last_frame.is_some(), "{s:?}");
    assert!(r.hardware_told() && !r.asks_for_key());
}

#[test]
fn software_is_used_when_the_person_wants_it_or_there_is_no_hardware() {
    for (caps, software) in [(CAPS, true), ("", false), ("{}", false)] {
        let mut r = rig(Phone::with(Plan::default()), caps);
        r.p.decoding.choose(if software { Choice::Software } else { Choice::Automatic });
        r.send(true, &key(64, 48));
        assert!(r.phone.opened() == 0);
        assert_eq!(r.phone.s().drawn, [(64, 48)]);
        assert_eq!(r.stats().decoder, "OpenH264 (software)");
        assert!(!r.hardware_told());
    }
}

/// Each way in which hardware can fail: software goes on at the next keyframe, the box
/// is told, and the hardware is not tried again in this stream.
#[test]
fn software_takes_over_from_hardware_that_fails() {
    let plans = [
        ("an error", Plan { put: Some("error -10000".into()), ..Default::default() }, "error -10000"),
        ("no room", Plan { full: true, ..Default::default() }, "takes no data"),
        ("no picture", Plan { silent: true, ..Default::default() }, "no picture came"),
        ("a wrong size", Plan { size: Some((64, 64)), ..Default::default() }, "64×64"),
    ];
    for (what, plan, why) in plans {
        let mut r = rig(Phone::with(plan), CAPS);
        r.send(true, &key(64, 48));
        std::thread::sleep(Duration::from_millis(60));
        r.p.tick();
        assert!(r.asks_for_key(), "{what}: a keyframe is necessary");
        assert!(!r.hardware_told(), "{what}: the box knows it");
        assert!(r.stats().fell_back, "{what}: the person is told");
        assert_eq!(r.phone.open_now(), 0, "{what}: the hardware is closed first");
        let before = r.stats().frames_decoded;
        r.send(false, &[0, 0, 1, 0x41, 1]);
        assert_eq!(r.stats().frames_decoded, before, "{what}: not before a keyframe");
        r.send(true, &key(64, 48));
        r.send(true, &key(64, 48));
        assert_eq!(r.phone.s().drawn, [(64, 48); 2], "{what}");
        assert_eq!(r.phone.opened(), 1, "{what}: not tried again");
        let s = r.stats();
        assert!(s.decoder.starts_with("OpenH264 (software)") && s.decoder.contains(why), "{what}: {}", s.decoder);
    }
}

#[test]
fn choosing_automatic_again_tries_the_hardware_again() {
    let mut r = rig(Phone::with(Plan { put: Some("error".into()), ..Default::default() }), CAPS);
    r.send(true, &key(64, 48));
    r.phone.s().plan = Plan::default();
    for software in [true, false] {
        r.p.decoding.choose(if software { Choice::Software } else { Choice::Automatic });
        r.p.tick();
    }
    assert!(r.hardware_told());
    r.send(true, &key(64, 48));
    assert_eq!((r.phone.opened(), r.phone.open_now()), (2, 1));
}

#[test]
fn hardware_that_does_not_open_loses_no_picture() {
    let mut r = rig(Phone::with(Plan { open: Some("error -1010".into()), ..Default::default() }), CAPS);
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.s().drawn, [(64, 48)], "software shows the same keyframe");
    assert!(!r.asks_for_key() && !r.hardware_told());
    assert!(r.stats().decoder.contains("error -1010"));
}

/// A decoder can keep a picture back until the next one comes, and the box can be silent
/// for a while. That is not a failure. Many pictures kept back are one.
#[test]
fn a_picture_kept_back_is_no_failure() {
    let mut r = rig(Phone::with(Plan { holds: 1, ..Default::default() }), CAPS);
    r.send(true, &key(64, 48));
    r.send(false, &[0, 0, 1, 0x41, 1]);
    assert_eq!((r.stats().frames_decoded, r.stats().waiting), (1, 1));
    std::thread::sleep(Duration::from_millis(60));
    r.p.tick();
    assert!(r.hardware_told(), "still the hardware");
    r.phone.s().plan.holds = 9;
    for _ in 0..3 {
        r.send(false, &[0, 0, 1, 0x41, 1]);
    }
    std::thread::sleep(Duration::from_millis(60));
    r.p.tick();
    assert!(!r.hardware_told());
}

/// Low delay is more important than speed: hardware that always keeps two or more pictures
/// back is slower than software, for a size that software can play.
#[test]
fn hardware_with_a_long_delay_is_not_used() {
    for (size, stays) in [((64, 48), false), ((2560, 1440), true)] {
        let caps = CAPS.replace("640,\"maxHeight\":480", "4096,\"maxHeight\":4096");
        let mut r = rig(Phone::with(Plan { holds: 2, ..Default::default() }), &caps);
        r.p.held_limit = Duration::from_millis(30);
        r.send(true, &key(size.0, size.1));
        for _ in 0..4 {
            r.send(false, &[0, 0, 1, 0x41, 1]);
        }
        assert!(r.hardware_told(), "not for a short time");
        std::thread::sleep(Duration::from_millis(35));
        // It was on time once: the time starts again.
        r.phone.s().plan.holds = 0;
        r.send(false, &[0, 0, 1, 0x41, 1]);
        r.phone.s().plan.holds = 2;
        for _ in 0..4 {
            r.send(false, &[0, 0, 1, 0x41, 1]);
        }
        assert!(r.hardware_told());
        std::thread::sleep(Duration::from_millis(35));
        r.send(false, &[0, 0, 1, 0x41, 1]);
        assert_eq!(r.hardware_told(), stays, "{size:?}");
    }
}

/// Two pictures are 67 ms at 30 frames a second and 33 ms at 60. Software plays 1080p30, thus
/// it does not take 1080p60 from hardware that is only a little late.
#[test]
fn late_hardware_stays_when_software_is_too_slow_for_the_stream() {
    let caps = CAPS.replace("640,\"maxHeight\":480", "4096,\"maxHeight\":4096");
    let big = key(1920, 1080);
    // The hardware kept pictures back for 3 seconds, in which this many packets came.
    for (fps, stays) in [(30, false), (50, true), (60, true)] {
        let mut r = rig(Phone::with(Plan { holds: 2, ..Default::default() }), &caps);
        r.p.packets = 1000;
        r.send(true, &big);
        for _ in 0..3 {
            r.send(false, &[0, 0, 1, 0x41, 1]);
        }
        let (since, _) = r.p.held.expect("two pictures wait");
        r.p.held = Some((since - HELD, r.p.packets - 3 * fps));
        r.send(false, &[0, 0, 1, 0x41, 1]);
        assert_eq!(r.hardware_told(), stays, "1080p{fps}");
        // The box goes down to 30: the time before that does not count.
        let Some((since, first)) = r.p.held.filter(|_| stays) else { continue };
        assert_eq!(first, r.p.packets, "a new measurement");
        r.p.held = Some((since - HELD, first - 90));
        r.send(false, &[0, 0, 1, 0x41, 1]);
        assert!(!r.hardware_told(), "1080p30 after 1080p{fps}");
    }
}

#[test]
fn what_software_can_play() {
    let s = Duration::from_secs(1);
    for (w, h, fps, plays) in [
        (1920, 1080, 30, true),
        (1920, 1080, 31, true), // the clock of the network
        (1920, 1080, 50, false),
        (1920, 1080, 60, false),
        (1280, 720, 60, true),
        (1280, 720, 100, false),
        (1920, 1200, 24, false),
        (3840, 2160, 1, false),
        (640, 480, 0, true),
    ] {
        assert_eq!(software_plays(w, h, fps, s), plays, "{w}×{h} at {fps}");
    }
    assert!(!software_plays(1920, 1080, 30, Duration::ZERO), "no time: no rate");
}

/// nvh264enc does not say that no picture is out of order. The hardware gets a keyframe that
/// says it (`h264::low_delay`), and the other packets as they came.
#[test]
fn the_hardware_gets_the_keyframe_with_the_order() {
    let caps = CAPS.replace("640,\"maxHeight\":480", "4096,\"maxHeight\":4096");
    let mut r = rig(Phone::with(Plan::default()), &caps);
    let unit = tapkvm_proto::samples::access_units(tapkvm_proto::samples::COLOURS[0].data)[0].to_vec();
    let better = h264::low_delay(&unit, Reader::Standard).into_owned();
    assert_ne!(better, unit);
    r.send(true, &unit);
    r.send(false, &unit);
    r.send(true, &better);
    // Out of the lock: a failure must not end the other tests.
    let bytes = r.phone.s().bytes.clone();
    assert!(bytes == [better.clone(), unit, better], "{bytes:02x?}");
}

/// A keyframe of 64×48 in one colour: y, u and v. Red is 250 with BT.709 and 236 with BT.601.
fn coloured(vui: openh264::encoder::VuiConfig) -> Vec<u8> {
    use openh264::encoder::{Encoder, EncoderConfig};
    let (w, h) = (64, 48);
    let yuv = [vec![120; w * h], vec![90; w * h / 4], vec![200; w * h / 4]].concat();
    let api = openh264::OpenH264API::from_source();
    let mut e = Encoder::with_api_config(api, EncoderConfig::new().vui(vui)).unwrap();
    e.encode(&YUVBuffer::from_vec(yuv, w, h)).unwrap().to_vec()
}

/// The box can change to an encoder with other colours. The hardware is open for the colours
/// of the first keyframe, so it opens again.
#[test]
fn other_colours_open_the_hardware_again() {
    use openh264::encoder::VuiConfig;
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    for (vui, opened) in [(VuiConfig::bt601(), 1), (VuiConfig::bt601(), 1), (VuiConfig::bt709(), 2), (VuiConfig::bt709(), 2)] {
        r.send(true, &coloured(vui));
        assert_eq!((r.phone.opened(), r.phone.open_now()), (opened, 1));
    }
    assert!(r.hardware_told() && r.stats().frames_decoded == 4);
}

/// The colours that the stream names come on the screen, in software too.
#[test]
fn software_draws_the_colours_of_the_stream() {
    use openh264::encoder::VuiConfig;
    // By hand from the matrices of the two standards.
    for (name, vui, want) in [("BT.709", VuiConfig::bt709(), [250, 91, 41]), ("BT.601", VuiConfig::bt601(), [236, 77, 44])] {
        let mut r = rig(Phone::with(Plan::default()), "");
        r.send(true, &coloured(vui));
        let got = r.phone.s().pixel;
        assert!(got.iter().zip(want).all(|(a, b): (&u8, u8)| a.abs_diff(b) <= 4), "{name}: {got:?}, not {want:?}");
    }
}

/// Android refuses a hardware decoder on a surface that software drew on: a new one is
/// asked for, and software shows the picture until it is there.
#[test]
fn a_change_from_software_to_hardware_needs_a_new_surface() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    r.send(true, &key(800, 600));
    assert_eq!(r.phone.drawn(), 1, "too large for this hardware");
    assert!(r.stats().decoder.starts_with("OpenH264 (software)"));
    r.send(true, &key(320, 240));
    assert_eq!((r.phone.asked(), r.phone.opened()), (1, 0));
    r.send(true, &key(320, 240));
    assert_eq!(r.phone.drawn(), 3, "software goes on");
    assert!(!r.asks_for_key());
    r.phone.fresh_surface();
    r.p.tick();
    assert!(r.asks_for_key(), "the hardware starts at a keyframe");
    r.p.tick();
    assert!(!r.asks_for_key(), "asked once");
    r.send(true, &key(320, 240));
    assert_eq!(r.phone.opened(), 1);
    assert_eq!(r.phone.drawn(), 3, "software did not touch the new surface");
    // And back to a size that only software plays.
    r.send(true, &key(800, 600));
    assert_eq!((r.phone.open_now(), r.phone.drawn()), (0, 4));
    assert!(r.hardware_told(), "the limits of the hardware did not change");
}

#[test]
fn the_choice_of_the_person_counts_in_an_open_stream() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    r.send(true, &key(64, 48));
    r.p.decoding.choose(Choice::Software);
    r.p.tick();
    assert!(r.asks_for_key(), "at once: it does not wait for the next keyframe of the box");
    r.p.tick();
    assert!(!r.asks_for_key(), "asked once");
    r.send(true, &key(64, 48));
    assert_eq!((r.phone.open_now(), r.phone.drawn()), (0, 1));
    assert!(!r.hardware_told());
    assert!(!r.stats().fell_back, "the person chose it: no message");
    r.p.decoding.choose(Choice::Automatic);
    r.p.tick();
    assert!(r.asks_for_key());
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.asked(), 1);
    assert!(r.hardware_told());
}

/// Another choice with the same decoder: each picture shows, also before the next keyframe.
#[test]
fn a_choice_that_keeps_the_decoder_loses_no_picture() {
    use Choice::*;
    for (automatic, changes, hardware) in [(false, [Automatic, Software, Automatic], false), (true, [Automatic, Hardware, Automatic], true)]
    {
        let mut r = rig(Phone::with(Plan::default()), CAPS);
        let d = Arc::new(Decoding::with(automatic));
        d.set_caps(CAPS);
        r.p.decoding = d;
        // A picture of the first stream again and again: it needs no other picture.
        r.send(true, &key(64, 48));
        for (n, c) in changes.into_iter().enumerate() {
            r.p.decoding.choose(c);
            r.p.tick();
            assert!(!r.asks_for_key(), "{automatic} {c:?}");
            r.send(false, &key(64, 48));
            assert_eq!(r.stats().frames_decoded, n as u64 + 2, "{automatic} {c:?}");
        }
        assert_eq!((r.phone.opened(), r.phone.drawn()), if hardware { (1, 0) } else { (0, 4) });
    }
    // Hardware failed, so software plays. Software as the choice changes nothing at once, and the
    // statistics forget the fault at the next keyframe.
    let mut r = rig(Phone::with(Plan { open: Some("error -1010".into()), ..Default::default() }), CAPS);
    r.send(true, &key(64, 48));
    r.p.decoding.choose(Software);
    r.p.tick();
    assert!(!r.asks_for_key());
    r.send(false, &key(64, 48));
    r.send(true, &key(64, 48));
    assert_eq!((r.phone.drawn(), r.stats().decoder), (3, "OpenH264 (software)".into()));
    // Hardware again: it is tried one more time.
    r.phone.s().plan = Plan::default();
    r.p.decoding.choose(Hardware);
    r.p.tick();
    assert!(r.asks_for_key() && r.hardware_told());
}

/// The screen turned, or the app was away: the decoder goes on with the new surface.
#[test]
fn a_lost_surface_is_no_failure() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    r.send(true, &key(64, 48));
    {
        let mut s = r.phone.s();
        s.surface += 1;
        s.place = None;
    }
    r.send(false, &[0, 0, 1, 0x41, 1]);
    assert!(r.asks_for_key() && r.hardware_told());
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.opened(), 1, "no surface yet");
    r.phone.fresh_surface();
    r.p.tick();
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.opened(), 2);
    assert!(r.stats().decoder.ends_with("(hardware)"));
}

/// The surface can also go away while the decoder opens, or while it gives a picture.
#[test]
fn a_surface_lost_at_a_bad_moment_is_no_failure() {
    for while_open in [true, false] {
        let mut r = rig(Phone::with(Plan { gone: while_open, holds: 1, ..Default::default() }), CAPS);
        r.send(true, &key(64, 48));
        if while_open {
            assert_eq!((r.phone.opened(), r.phone.drawn()), (0, 1), "software shows this keyframe");
            assert!(!r.asks_for_key(), "no surface yet");
        } else {
            // One picture is still in the hardware.
            assert_eq!((r.phone.opened(), r.stats().waiting), (1, 0));
        }
        r.phone.fresh_surface();
        r.p.tick();
        assert!(r.asks_for_key() && r.hardware_told() && !r.stats().fell_back, "{while_open}");
        r.send(true, &key(64, 48));
        assert_eq!((r.phone.opened(), r.phone.open_now()), (if while_open { 1 } else { 2 }, 1));
        assert!(r.stats().decoder.ends_with("(hardware)"), "{while_open}");
    }
}

/// Software plays while the hardware waits for a surface. The person then selects software: it
/// draws on the new surface too, and nobody waits for a keyframe.
#[test]
fn a_choice_of_software_ends_the_wait_for_a_surface() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    r.phone.s().place = Some(Place::Used);
    r.send(true, &key(64, 48));
    assert_eq!((r.phone.asked(), r.phone.drawn(), r.phone.s().kept), (1, 1, true));
    r.p.decoding.choose(Choice::Software);
    r.p.tick();
    assert!(!r.hardware_told());
    r.phone.fresh_surface();
    r.p.tick();
    assert!(!r.asks_for_key(), "no hardware waits for it");
    r.send(false, &key(64, 48));
    assert_eq!((r.phone.opened(), r.phone.drawn()), (0, 2), "the next picture is on the new surface");
}

#[test]
fn a_new_size_or_a_restart_opens_the_hardware_again() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    r.send(true, &key(64, 48));
    r.send(true, &key(128, 96));
    r.p.packet(&Packet { key: true, reset: true, data: key(128, 96) });
    r.p.tick();
    let sizes: Vec<_> = r.phone.s().opened.iter().map(|o| (o.1, o.2)).collect();
    assert_eq!(sizes, [(64, 48), (128, 96), (128, 96)]);
    assert_eq!(r.stats().size, (128, 96));
    r.p.packet(&Packet { key: false, reset: true, data: vec![0, 0, 1, 0x41] });
    assert_eq!(r.phone.open_now(), 0, "a restart without a keyframe: wait for one");
}

/// A keyframe without a readable SPS goes to the decoder that runs, else to software.
#[test]
fn a_keyframe_without_a_size() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    r.send(true, &[0, 0, 1, 0x65, 1, 2, 3]);
    assert!(r.phone.opened() == 0);
    assert_eq!(r.stats().decode_errors, 1);
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.opened(), 1, "software drew nothing on the surface yet");
    r.send(true, &[0, 0, 1, 0x65, 1, 2, 3]);
    assert_eq!((r.phone.opened(), r.phone.put()), (1, 2));
}

#[test]
fn the_box_hears_the_limits_of_the_decoder() {
    let d = Decoding::with(true);
    let info = |hardware, width, height, fps| Control::DecoderInfo {
        decoder: if hardware { "mediacodec" } else { "openh264" }.into(),
        hardware,
        width,
        height,
        fps,
    };
    assert_eq!(d.info(false), info(false, 1920, 1080, 30));
    d.set_caps(CAPS);
    assert_eq!(d.info(false), info(true, 640, 480, 60));
    assert_eq!(d.info(true), info(false, 1920, 1080, 30));
    d.choose(Choice::Software);
    assert_eq!(d.info(false), info(false, 1920, 1080, 30));
}

/// What a person selects, with each value of the constant for Android. The box gets the same.
#[test]
fn the_setting_with_hardware_in_automatic_and_without() {
    for (automatic, choice, hardware) in [
        (true, Choice::Automatic, true),
        (true, Choice::Hardware, true),
        (true, Choice::Software, false),
        (false, Choice::Automatic, false),
        (false, Choice::Hardware, true),
        (false, Choice::Software, false),
    ] {
        let mut r = rig(Phone::with(Plan::default()), CAPS);
        let d = Arc::new(Decoding::with(automatic));
        d.set_caps(CAPS);
        d.choose(choice);
        r.p.decoding = d;
        r.p.tick();
        r.send(true, &key(64, 48));
        assert_eq!((r.phone.opened(), r.phone.drawn()), if hardware { (1, 0) } else { (0, 1) }, "{automatic} {choice:?}");
        assert_eq!(r.hardware_told(), hardware, "{automatic} {choice:?}");
        assert!(!r.stats().fell_back, "a choice is no fault");
    }
    const { assert!(!AUTOMATIC_USES_HARDWARE, "Automatic is software on Android") };
    let d = Decoding::default();
    d.set_caps(CAPS);
    assert!(matches!(d.info(false), Control::DecoderInfo { hardware: false, width: 1920, height: 1080, fps: 30, .. }));
}

#[test]
fn a_choice_has_its_name() {
    for c in Choice::ALL {
        assert_eq!(Choice::named(c.name()), c);
    }
    assert_eq!((Choice::named("Quantum"), Choice::named("")), (Choice::Automatic, Choice::Automatic));
}

#[test]
fn only_sensible_limits_are_taken() {
    let caps = |modes: &str| {
        let text = format!(r#"{{"name":"c","minWidth":2,"minHeight":2,"maxWidth":8192,"maxHeight":8192,"modes":[{modes}]}}"#);
        Caps::parse(&text)
    };
    assert_eq!(caps(""), None);
    assert_eq!(caps(r#"{"width":1920,"height":1080,"fps":24}"#), None, "too slow for each size");
    let c = caps(r#"{"width":1920,"height":1080,"fps":9999},{"width":3840,"height":2160,"fps":29},{"width":7680,"height":4320,"fps":60}"#)
        .unwrap();
    assert_eq!((c.best, c.max), ((1920, 1080, 240), (4096, 4096)));
    assert_eq!(c.words(), "c, up to 1920×1080 at 240 fps");
    for bad in [
        r#"{"name":"a\u0000b","minWidth":2,"minHeight":2,"maxWidth":64,"maxHeight":64,"modes":[{"width":64,"height":64,"fps":30}]}"#,
        "[]",
        "x",
    ] {
        assert_eq!(Caps::parse(bad), None, "{bad}");
    }
}

/// OpenH264 loses pictures of the encoder of AMD graphics (High profile, picture order type 0),
/// unless the SPS says that nothing is to sort.
#[test]
fn software_shows_each_picture_of_an_amd_encoder() {
    use tapkvm_proto::samples;
    let mut r = rig(Phone::with(Plan::default()), "");
    let units = samples::access_units(samples::AMD_300);
    assert_eq!(units.len(), 300);
    for (i, au) in units.iter().enumerate() {
        r.send(i == 0, au);
        assert_eq!((r.stats().frames_decoded, r.stats().decode_errors), (i as u64 + 1, 0), "picture {i}, with no delay");
    }
    assert!(!r.asks_for_key());
}

/// The source pictures are known: software shows their colours, whatever the encoder says or
/// does not say. The desktop client has the same test for each of its decoders.
#[test]
fn software_shows_the_colours_of_the_source() {
    use tapkvm_proto::samples;
    let mut r = rig(Phone::with(Plan::default()), "");
    let mut shown = 0;
    for s in &samples::all_colours() {
        for (i, au) in samples::access_units(s.data).iter().enumerate() {
            r.send(i == 0, au);
            shown += 1;
            assert_eq!(r.stats().frames_decoded, shown, "{}, picture {i}", s.name);
            let f = r.p.frame.lock().unwrap().take().unwrap();
            assert_eq!((f.w, f.h), s.size, "{}", s.name);
            assert_eq!(s.wrong(&f.rgba), None, "{}, picture {i}", s.name);
        }
    }
}

/// OpenH264 writes no colours: the SPS ends after the crop.
#[test]
fn the_encoder_of_the_tests() {
    let s = h264::info(&key(66, 50)).expect("an SPS");
    assert_eq!((s.width, s.height, s.common, s.colours), (66, 50, true, Colours::default()), "with the crop");
}

/// The changed SPS is a correct one: OpenH264 decodes the same picture with it.
#[test]
fn a_changed_sps_gives_the_same_picture() {
    let picture = |data: &[u8]| {
        let mut out = vec![0; 66 * 50 * 4];
        openh264::decoder::Decoder::new().unwrap().decode(data).unwrap().expect("a picture").write_rgba8(&mut out);
        out
    };
    let data = key(66, 50);
    assert_eq!(h264::low_delay(&data, Reader::Standard), data, "OpenH264 says it");
    // The same without the optional part, as some encoders of boards send it: the SPS ends with
    // the first cut that still gives the size.
    let sps = h264::nals(&data).next().unwrap();
    let bits: Vec<u8> = data[sps.clone()].iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
    let cut = |n: usize| {
        // No optional part, then the stop bit.
        let bits = [&bits[..n], &[0, 1]].concat();
        let nal: Vec<u8> = bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, x)| b | x << (7 - i))).collect();
        [&data[..sps.start], &nal, &data[sps.end..]].concat()
    };
    let plain = |u: &Vec<u8>| h264::info(u).is_some_and(|i| (i.width, i.height, i.reorder) == (66, 50, None));
    let data = (0..bits.len()).map(cut).find(plain).expect("a place for the end");
    let changed = h264::low_delay(&data, Reader::Standard);
    assert_ne!(changed, data);
    assert!(picture(&changed) == picture(&data));
}

/// The converter of the apps and the one of the OpenH264 crate agree on BT.601. That one knows no
/// other colours.
#[test]
fn a_whole_picture_is_as_the_crate_makes_it() {
    let (w, h) = (66, 50);
    let mut theirs = vec![0; w * h * 4];
    let data = key(w, h);
    openh264::decoder::Decoder::new().unwrap().decode(&data).unwrap().expect("a picture").write_rgba8(&mut theirs);
    let mut r = rig(Phone::with(Plan::default()), "");
    r.send(true, &data);
    let ours = r.p.frame.lock().unwrap().take().unwrap().rgba;
    assert!(ours.len() == theirs.len() && ours.iter().zip(&theirs).all(|(a, b)| a.abs_diff(*b) <= 2));
}

/// A box moves a viewer between its main and its light stream at a keyframe, also many times. With
/// and without a restart (DISCONTINUITY), each picture shows, in its size and its colours.
#[test]
fn software_follows_each_change_of_the_size() {
    use tapkvm_proto::samples;
    let mut r = rig(Phone::with(Plan::default()), "");
    let mut shown = 0;
    for (n, i) in [3, 4, 0, 5, 3, 4, 5, 3, 6, 3, 1, 4].into_iter().enumerate() {
        let s = &samples::COLOURS[i];
        for (k, au) in samples::access_units(s.data).into_iter().enumerate().take(2) {
            r.p.packet(&Packet { key: k == 0, reset: k == 0 && n % 2 == 1, data: au.to_vec() });
            r.p.tick();
            shown += 1;
            assert_eq!((r.stats().frames_decoded, r.stats().size), (shown, s.size), "change {n}, picture {k}");
            let f = r.p.frame.lock().unwrap().take().unwrap();
            assert_eq!(samples::wrong_patch(&f.rgba, (f.w, f.h)), None, "change {n}, {}", s.name);
        }
    }
    assert!(!r.asks_for_key() && r.stats().decode_errors == 0);
}

#[test]
fn the_hardware_follows_each_change_of_the_size() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    let (large, small) = (key(640, 480), key(320, 240));
    for n in 0..100u32 {
        let (data, size) = if n % 2 == 0 { (&large, (640, 480)) } else { (&small, (320, 240)) };
        r.p.packet(&Packet { key: true, reset: n % 3 == 0, data: data.clone() });
        r.p.tick();
        r.send(false, &[0, 0, 1, 0x41, 1]);
        assert_eq!((r.stats().frames_decoded, r.stats().size), (2 * u64::from(n) + 2, size), "change {n}");
        assert_eq!((r.phone.opened(), r.phone.open_now()), (n as usize + 1, 1), "one decoder at a time");
    }
    assert!(r.hardware_told() && !r.asks_for_key() && !r.stats().fell_back);
    assert_eq!((r.phone.drawn(), r.phone.asked()), (0, 0), "the surface stays with the hardware");
}

/// Damaged data can leave OpenH264 in a state in which it refuses good data. A good keyframe
/// after it shows at once, without another request to the box.
#[test]
fn software_shows_a_good_keyframe_after_damaged_data() {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 8) as usize % n
    };
    use tapkvm_proto::samples;
    let mut r = rig(Phone::with(Plan::default()), "");
    for round in 0..140 {
        let s = &samples::COLOURS[3 + rnd(4)];
        let mut au = samples::access_units(s.data)[0].to_vec();
        for _ in 0..1 + rnd(4) {
            // Most of them in the parameter sets and the first slice header.
            let at = 5 + rnd(60);
            au[at] = rnd(256) as u8;
        }
        r.p.packet(&Packet { key: true, reset: false, data: au });
        let s = &samples::COLOURS[3 + rnd(4)];
        let before = r.stats().frames_decoded;
        r.p.packet(&Packet { key: true, reset: false, data: samples::access_units(s.data)[0].to_vec() });
        assert_eq!(r.stats().frames_decoded, before + 1, "round {round}, {}", s.name);
        let f = r.p.frame.lock().unwrap().take().unwrap();
        assert_eq!((samples::wrong_patch(&f.rgba, (f.w, f.h)), (f.w, f.h)), (None, s.size), "round {round}, {}", s.name);
    }
}

/// Many streams one after the other in one player: other sizes, restarts, damaged data and other
/// choices. Each good stream shows. With TAPKVM_TEST_SOAK_SECONDS it takes this long, and the memory
/// and the handles must not grow (docs/TESTING.md, "Decoders with real graphics chips").
#[test]
fn a_long_run_with_many_changes() {
    use tapkvm_proto::samples;
    #[cfg(target_os = "linux")]
    let holds = || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let memory = status.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().strip_suffix(" kB")?.parse::<u64>().ok());
        (memory.unwrap(), std::fs::read_dir("/proc/self/fd").unwrap().count())
    };
    let seconds = std::env::var("TAPKVM_TEST_SOAK_SECONDS").ok().map(|s| s.parse::<f64>().unwrap());
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 8) as usize % n
    };
    let mut r = rig(Phone::with(Plan::default()), &CAPS.replace("640", "1920").replace("480", "1088"));
    let (start, mut streams, mut hardware) = (Instant::now(), 0u32, 0u32);
    #[cfg(target_os = "linux")]
    let mut before = None;
    while seconds.map_or(streams < 40, |s| start.elapsed().as_secs_f64() < s) {
        streams += 1;
        let s = &samples::COLOURS[if seconds.is_none() { 3 + rnd(4) } else { rnd(samples::COLOURS.len()) }];
        let aus = samples::access_units(s.data);
        match rnd(6) {
            0 => r.p.decoding.choose(Choice::ALL[rnd(3)]),
            1 => {
                let mut au = aus[rnd(2)].to_vec();
                for _ in 0..1 + rnd(4) {
                    let at = 5 + rnd(au.len() - 5);
                    au[at] = rnd(256) as u8;
                }
                r.p.packet(&Packet { key: true, reset: rnd(2) == 0, data: au });
            }
            _ => {}
        }
        r.p.tick();
        let (before_it, reset) = (r.stats().frames_decoded, rnd(2) == 0);
        for (k, au) in aus.iter().enumerate().take(2) {
            r.p.packet(&Packet { key: k == 0, reset: k == 0 && reset, data: au.to_vec() });
            r.p.tick();
        }
        assert_eq!((r.stats().frames_decoded, r.stats().size), (before_it + 2, s.size), "stream {streams}, {}", s.name);
        assert!(r.phone.open_now() <= 1, "one decoder at a time");
        {
            // The screen gives the surface that the app asked for. The notes of the stand-in must not grow.
            let mut s = r.phone.s();
            (s.opened, s.put, s.bytes, s.drawn) = Default::default();
            if std::mem::take(&mut s.asked) > 0 {
                s.surface += 1;
                s.place = Some(Place::Ready);
            }
        }
        if matches!(r.p.active, Active::Hardware(_)) {
            hardware += 1;
        } else {
            let f = r.p.frame.lock().unwrap().take().unwrap();
            assert_eq!(samples::wrong_patch(&f.rgba, (f.w, f.h)), None, "stream {streams}, {}", s.name);
        }
        #[cfg(target_os = "linux")]
        if seconds.is_some_and(|s| before.is_none() && start.elapsed().as_secs_f64() > s / 5.0) {
            before = Some(holds());
        }
    }
    assert!(hardware > 0 && hardware < streams, "{hardware} of {streams}");
    #[cfg(target_os = "linux")]
    if let Some(b) = before {
        let now = holds();
        println!("{} pictures, {hardware} of {streams} streams in the hardware, (kB, handles) {b:?} → {now:?}", streams * 2);
        assert!(now.0 < b.0 + 30_000 && now.1 <= b.1 + 8, "{b:?} → {now:?}");
    }
}

#[test]
fn automatic_uses_the_hardware_of_ios() {
    assert!(automatic_uses_hardware("iOS"));
    assert_eq!(automatic_uses_hardware("Android"), AUTOMATIC_USES_HARDWARE);
    assert!(looks_at_colours("Android") && !looks_at_colours("iOS"), "no second decoder for nothing");
}

/// What the screen shows, in small: the right colours of `key(64, 48)`, or the green of the fault.
fn small(green: bool) -> Vec<i32> {
    let (w, h) = crate::memory::CELLS;
    let cell = |n: usize| {
        let (x, y) = (n % w * 64 / w, n / w * 48 / h);
        if green { 0x00FF_8700u32 as i32 & 0xFF00 } else { i32::from_be_bytes([255, ((y * 64 + x) % 251) as u8, 90, 200]) }
    };
    (0..w * h).map(cell).collect()
}

#[test]
fn wrong_colours_on_the_screen_change_the_way_and_then_the_decoder() {
    let mut r = rig(Phone::with(Plan::default()), CAPS);
    let ways_of = |r: &Rig| r.phone.0.lock().unwrap().ways.clone();
    r.send(true, &key(64, 48));
    assert_eq!(ways_of(&r), [Way::Surface], "on the surface first");
    // Right colours change nothing.
    assert_eq!(r.p.decoding.look(&small(false)), "");
    r.p.tick();
    assert!(!r.asks_for_key());
    for (answer, ways) in [
        ("memory", vec![Way::Surface, Way::Images]),
        ("memory", vec![Way::Surface, Way::Images, Way::Buffers]),
        ("software", vec![Way::Surface, Way::Images, Way::Buffers]),
    ] {
        assert_eq!(r.p.decoding.look(&small(true)), "");
        r.p.tick();
        assert!(r.asks_for_key(), "a second picture to compare with");
        r.send(true, &key(64, 48));
        assert_eq!(r.p.decoding.look(&small(true)), answer);
        r.p.tick();
        assert!(r.asks_for_key());
        r.send(true, &key(64, 48));
        assert_eq!(ways_of(&r), ways, "{answer}");
    }
    assert!(r.hardware_told(), "the app says Software itself, and the setting shows it");
}

#[test]
fn a_device_that_had_wrong_colours_starts_in_memory() {
    for (caps, way) in [
        (CAPS.replace("\"lowLatency\"", "\"memory\":true,\"lowLatency\""), Way::Images),
        (CAPS.replace("c2.maker.avc.decoder", "c2.mojo-legacy.avc.decoder"), Way::Images),
        (CAPS.to_string(), Way::Surface),
    ] {
        let mut r = rig(Phone::with(Plan::default()), &caps);
        r.send(true, &key(64, 48));
        assert_eq!(r.phone.0.lock().unwrap().ways, [way], "{caps}");
    }
}

/// All ways together have one limit (D263): slow ones do not add up to seven seconds without a picture.
#[test]
fn software_comes_soon_when_every_way_is_slow() {
    let mojo = CAPS.replace("c2.maker.avc.decoder", "c2.mojo-legacy.avc.decoder");
    let mut r = rig(Phone::with(Plan { silent: true, slow: Duration::from_millis(50), ..Default::default() }), &mojo);
    r.p.patience = Duration::from_millis(100);
    r.send(true, &key(64, 48));
    std::thread::sleep(Duration::from_millis(250)); // the first way had its time
    r.p.tick();
    assert!(r.asks_for_key() && !r.stats().fell_back);
    std::thread::sleep(Duration::from_millis(60)); // the box sends the keyframe
    r.send(true, &key(64, 48));
    std::thread::sleep(Duration::from_millis(120));
    r.p.tick();
    assert!(r.stats().fell_back, "the second way has the rest of the time, not twice as much again");
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.s().drawn, [(64, 48)]);
}

/// FydeOS (D249): its decoder gave no picture in memory. Each way gets its turn, then software.
#[test]
fn a_way_without_pictures_gives_the_turn_to_the_other_one() {
    let mojo = CAPS.replace("c2.maker.avc.decoder", "c2.mojo-legacy.avc.decoder");
    let wait = |r: &mut Rig| {
        std::thread::sleep(Duration::from_millis(100));
        r.p.tick();
        assert!(r.asks_for_key());
        r.send(true, &key(64, 48));
    };
    // The pictures come as images: nothing else is tried.
    let mut r = rig(Phone::with(Plan { silent_in: Some(Way::Buffers), ..Default::default() }), &mojo);
    r.send(true, &key(64, 48));
    assert_eq!((r.phone.s().ways.clone(), r.stats().frames_decoded), (vec![Way::Images], 1));
    // They come only in memory.
    let mut r = rig(Phone::with(Plan { silent_in: Some(Way::Images), ..Default::default() }), &mojo);
    r.send(true, &key(64, 48));
    std::thread::sleep(Duration::from_millis(60));
    r.p.tick();
    assert!(!r.asks_for_key(), "the first picture through memory has more time");
    wait(&mut r);
    assert_eq!((r.phone.s().ways.clone(), r.stats().frames_decoded), (vec![Way::Images, Way::Buffers], 1));
    assert!(r.hardware_told() && !r.stats().fell_back, "the person needs no message");
    // They never come.
    let mut r = rig(Phone::with(Plan { silent: true, ..Default::default() }), &mojo);
    r.send(true, &key(64, 48));
    wait(&mut r);
    assert!(!r.stats().fell_back);
    wait(&mut r);
    assert!(r.stats().fell_back && !r.hardware_told());
    assert_eq!(r.phone.s().ways, [Way::Images, Way::Buffers]);
    assert_eq!(r.stats().decoder, "OpenH264 (software). The hardware failed: as images: no picture came, in memory: no picture came");
    // Hardware, selected again, begins again.
    r.phone.s().plan = Plan::default();
    r.phone.fresh_surface();
    for c in [Choice::Software, Choice::Hardware] {
        r.p.decoding.choose(c);
        r.p.tick();
    }
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.s().ways[2..], [Way::Images]);
}

#[test]
fn a_way_that_does_not_open_loses_no_picture() {
    let mojo = CAPS.replace("c2.maker.avc.decoder", "c2.mojo-legacy.avc.decoder");
    let mut r = rig(Phone::with(Plan { open: Some("error -1010".into()), ..Default::default() }), &mojo);
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.s().drawn, [(64, 48)], "software shows the same keyframe");
    assert!(r.stats().decoder.contains("as images: error -1010, in memory: error -1010"), "{}", r.stats().decoder);
}

/// Three decoders of one device. The second one is too small for 320×240.
fn three() -> String {
    let one = |name: &str, max: u32| CAPS.replace("c2.maker.avc.decoder", name).replace("\"maxWidth\":640", &format!("\"maxWidth\":{max}"));
    let first = one("first", 640);
    format!("{},\"others\":[{},{}]}}", &first[..first.len() - 1], one("small", 100), one("last", 640))
}

/// D265: a device with more than one video hardware. Each gets its turn, and no picture is lost.
#[test]
fn the_next_hardware_of_the_device_plays_when_the_first_one_fails() {
    let mut r = rig(Phone::with(Plan { only: Some(&["last"]), ..Default::default() }), &three());
    r.send(true, &key(320, 240));
    let names = || r.phone.s().opened.iter().map(|o| o.0.clone()).collect::<Vec<_>>();
    assert_eq!((names(), r.phone.put(), r.phone.drawn()), (vec!["last".to_string()], 1, 0));
    assert_eq!(r.stats().decoder, "last (hardware)");
    assert!(!r.stats().fell_back);
    r.p.tick();
    assert!(r.hardware_told());
    // The next stream begins with the one that works.
    assert_eq!(r.p.decoding.caps().unwrap().name, "last");
}

#[test]
fn software_plays_when_each_hardware_of_the_device_fails() {
    let mut r = rig(Phone::with(Plan { only: Some(&[]), ..Default::default() }), &three());
    r.send(true, &key(320, 240));
    assert_eq!((r.phone.opened(), r.phone.drawn()), (0, 1), "the picture shows at once");
    let d = r.stats().decoder;
    assert!(d.contains("software") && d.contains("first, configure") && d.contains("last, configure"), "{d}");
    assert!(r.stats().fell_back);
    assert_eq!(r.p.decoding.caps().unwrap().name, "first", "the next stream tries all again");
}

/// One that fails later, in the middle of the stream, gives its turn to the next one too.
#[test]
fn a_hardware_that_fails_while_it_plays_gives_the_turn_to_the_next_one() {
    let mut r = rig(Phone::with(Plan::default()), &three());
    r.send(true, &key(320, 240));
    r.p.tick();
    r.phone.s().plan.put = Some("broken".into());
    r.send(false, &key(320, 240));
    assert!(r.asks_for_key());
    r.phone.s().plan.put = None;
    r.send(true, &key(320, 240));
    assert_eq!(r.phone.s().opened.iter().map(|o| o.0.clone()).collect::<Vec<_>>(), ["first", "last"]);
    assert!(!r.stats().fell_back);
}

/// A first decoder without a usable size does not hide the others.
#[test]
fn a_decoder_without_a_usable_size_does_not_hide_the_others() {
    let d = Decoding::default();
    d.set_caps(&format!("{{\"name\":\"odd\",\"modes\":[],\"others\":[{CAPS}]}}"));
    assert_eq!(d.caps().unwrap().name, "c2.maker.avc.decoder");
    d.set_caps("");
    assert!(d.caps().is_none());
}
