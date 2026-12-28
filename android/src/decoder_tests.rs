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
    put: Option<String>,
    /// It has no room, or it shows nothing.
    full: bool,
    silent: bool,
    /// It keeps this many packets back.
    holds: usize,
    size: Option<(u32, u32)>,
}

#[derive(Default)]
struct State {
    place: Option<Place>,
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
        if s.plan.silent || self.waiting.len() <= s.plan.holds {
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
    fn open(&self, name: &str, s: &Sps) -> Result<Box<dyn Hardware>, HwError> {
        let mut st = self.0.lock().unwrap();
        assert_eq!(st.place, Some(Place::Ready), "never on a surface that software used");
        if let Some(e) = &st.plan.open {
            return Err(HwError::Failed(e.clone()));
        }
        st.opened.push((name.to_string(), s.w, s.h));
        st.open_now += 1;
        assert_eq!(st.open_now, 1, "one decoder at a time");
        Ok(Box::new(Fake { phone: self.clone(), surface: st.surface, size: (s.w, s.h), waiting: VecDeque::new() }))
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
    let decoding = Arc::new(Decoding::default());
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
        r.p.decoding.set_software(software);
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
        r.p.decoding.set_software(software);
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
/// says it (sps.rs), and the other packets as they came.
#[test]
fn the_hardware_gets_the_keyframe_with_the_order() {
    let caps = CAPS.replace("640,\"maxHeight\":480", "4096,\"maxHeight\":4096");
    let mut r = rig(Phone::with(Plan::default()), &caps);
    let unit = crate::sps::tests::unit(&hex::decode(crate::sps::SEEDS[0]).unwrap());
    let better = sps::in_order(&unit).expect("a changed keyframe");
    assert_ne!(better, unit);
    r.send(true, &unit);
    r.send(false, &unit);
    r.send(true, &better);
    // Out of the lock: a failure must not end the other tests.
    let bytes = r.phone.s().bytes.clone();
    assert!(bytes == [better.clone(), unit, better], "{bytes:02x?}");
}

/// The colours that the stream names come on the screen, in software too.
#[test]
fn software_draws_the_colours_of_the_stream() {
    use openh264::encoder::{Encoder, EncoderConfig, VuiConfig};
    // One colour: y, u and v. Red is 250 with BT.709 and 236 with BT.601.
    let (w, h) = (64, 48);
    let yuv = [vec![120; w * h], vec![90; w * h / 4], vec![200; w * h / 4]].concat();
    let picture = |vui: VuiConfig| {
        let api = openh264::OpenH264API::from_source();
        let mut e = Encoder::with_api_config(api, EncoderConfig::new().vui(vui)).unwrap();
        e.encode(&YUVBuffer::from_vec(yuv.clone(), w, h)).unwrap().to_vec()
    };
    // By hand from the matrices of the two standards.
    for (name, vui, want) in [("BT.709", VuiConfig::bt709(), [250, 91, 41]), ("BT.601", VuiConfig::bt601(), [236, 77, 44])] {
        let mut r = rig(Phone::with(Plan::default()), "");
        r.send(true, &picture(vui));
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
    r.p.decoding.set_software(true);
    r.p.tick();
    assert!(r.asks_for_key(), "at once: it does not wait for the next keyframe of the box");
    r.p.tick();
    assert!(!r.asks_for_key(), "asked once");
    r.send(true, &key(64, 48));
    assert_eq!((r.phone.open_now(), r.phone.drawn()), (0, 1));
    assert!(!r.hardware_told());
    assert!(!r.stats().fell_back, "the person chose it: no message");
    r.p.decoding.set_software(false);
    r.p.tick();
    assert!(r.asks_for_key());
    r.send(true, &key(64, 48));
    assert_eq!(r.phone.asked(), 1);
    assert!(r.hardware_told());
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
    let d = Decoding::default();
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
    d.set_software(true);
    assert_eq!(d.info(false), info(false, 1920, 1080, 30));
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
