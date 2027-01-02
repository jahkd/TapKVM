//! Tests of `decode.rs`: the choice between hardware and software, and the other process
//! with a stand-in for the graphics chip. No real graphics chip.

use super::rows::packed;
use super::worker::{Chip, Link, MOST_CHIPS, Pipes, WAYS, open_with, pipes_of, serve};
use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const AMD: &[u8] = include_bytes!("fixtures/high-poc0-amd.h264");
pub const SIZE: Size = (320, 240);

pub fn aus() -> Vec<&'static [u8]> {
    let starts: Vec<usize> = (0..AMD.len()).filter(|&i| AMD[i..].starts_with(&[0, 0, 0, 1, 9])).chain([AMD.len()]).collect();
    starts.windows(2).map(|w| &AMD[w[0]..w[1]]).collect()
}

/// What the stand-in does instead of a picture.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    None,
    Error,
    Nothing,
    WrongSize,
    Hang,
    Dies,
    WrongPicture,
}

/// The picture of an access unit as NV12, from OpenH264.
pub fn nv12_of(dec: &mut openh264::decoder::Decoder, au: &[u8]) -> Result<(Size, Vec<u8>), String> {
    use openh264::formats::YUVSource;
    let yuv = dec.decode(au).map_err(|e| e.to_string())?.ok_or("no picture")?;
    let (w, h) = yuv.dimensions();
    let (sy, su, _) = yuv.strides();
    let mut out: Vec<u8> = yuv.y().chunks(sy).take(h).flat_map(|r| r[..w].to_vec()).collect();
    for y in 0..h / 2 {
        out.extend((0..w / 2).flat_map(|x| [yuv.u()[y * su + x], yuv.v()[y * su + x]]));
    }
    Ok(((w, h), out))
}

/// Decodes with OpenH264, until the fault starts with access unit `at` (the test pictures count too).
struct StandIn {
    api: &'static str,
    dec: openh264::decoder::Decoder,
    fault: Fault,
    at: usize,
    seen: usize,
}

impl Chip for StandIn {
    fn api(&self) -> &'static str {
        self.api
    }
    fn name(&self) -> String {
        "Stand-in\nchip".into()
    }
    fn largest(&self) -> (u32, u32) {
        (4096, 4096)
    }
    fn decode(&mut self, au: &[u8]) -> Result<Option<(Size, Vec<u8>)>, String> {
        self.seen += 1;
        let fault = if self.seen > self.at { self.fault } else { Fault::None };
        match fault {
            Fault::Error => return Err("lost the device".into()),
            Fault::Nothing => return Ok(None),
            Fault::Hang => std::thread::sleep(Duration::from_secs(3)),
            Fault::Dies => panic!("the driver crashed (a part of the test)"),
            _ => {}
        }
        let ((w, h), out) = nv12_of(&mut self.dec, &h264::low_delay(au, h264::Reader::OpenH264))?;
        match fault {
            Fault::WrongSize => Ok(Some(((w, h / 2), out[..w * h * 3 / 4].to_vec()))),
            Fault::WrongPicture => Ok(Some(((w, h), vec![0; out.len()]))),
            _ => Ok(Some(((w, h), out))),
        }
    }
    fn reset(&mut self) -> Result<(), String> {
        self.dec = openh264::decoder::Decoder::new().map_err(|e| e.to_string())?;
        Ok(())
    }
}

type AnyChip = Box<dyn FnOnce() -> Box<dyn Chip> + Send>;

fn stand_in_chip(api: &'static str, fault: Fault, at: usize) -> AnyChip {
    Box::new(move || Box::new(StandIn { api, dec: openh264::decoder::Decoder::new().unwrap(), fault, at, seen: 0 }))
}

/// The other process as a thread.
fn serves(chip: Option<Result<AnyChip, String>>) -> std::io::Result<Pipes> {
    let (their_in, to) = std::io::pipe()?;
    let (from, their_out) = std::io::pipe()?;
    std::thread::spawn(move || {
        let _ = serve(chip.map(|c| c.map(|make| make())), their_in, their_out);
    });
    Ok(Pipes { to: Box::new(to), from: Box::new(from), end: Box::new(|| {}), reap: Box::new(|| {}) })
}

fn stand_in(chip: Option<Result<(Fault, usize), String>>) -> std::io::Result<Pipes> {
    serves(chip.map(|c| c.map(|(fault, at)| stand_in_chip("vulkan", fault, at))))
}

/// The test pictures are 6, then 6 again for the time.
const TESTED: usize = 12;

fn opens_with(fault: Fault, at: usize) -> Result<Box<dyn Decoder>, String> {
    open_with(&|n| stand_in((n == 0).then_some(Ok((fault, at)))), (320, 240))
}

/// A decoder with a claim that the test selects: the real one depends on the computer.
struct Claims(Box<dyn Decoder>, Claim);

impl Decoder for Claims {
    fn id(&self) -> &'static str {
        self.0.id()
    }
    fn label(&self) -> String {
        self.0.label()
    }
    fn claim(&self) -> Claim {
        self.1
    }
    fn decode(&mut self, au: &[u8], rgba: &mut Vec<u8>) -> Result<Option<Size>, String> {
        self.0.decode(au, rgba)
    }
    fn reset(&mut self) -> Result<(), String> {
        self.0.reset()
    }
}

/// 2160p at this many pictures a second.
fn uhd(fps: u32) -> Claim {
    Claim { width: 3840, height: 2160, fps }
}

/// The decoding with a stand-in that is ready at once. Both claim the same.
fn decoding(fault: Fault, good: usize) -> (Decoding, Arc<Setting>, Arc<AtomicUsize>) {
    decoding_with(fault, good, uhd(60), uhd(60))
}

fn decoding_with(fault: Fault, good: usize, chip: Claim, software: Claim) -> (Decoding, Arc<Setting>, Arc<AtomicUsize>) {
    let (setting, opened) = (Arc::new(Setting::default()), Arc::new(AtomicUsize::new(0)));
    let count = opened.clone();
    let open: Opener = Arc::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        tx.send(opens_with(fault, TESTED + good).map(|d| Box::new(Claims(d, chip)) as Box<dyn Decoder>)).unwrap();
        rx
    });
    let mut d = Decoding::new(open, setting.clone()).unwrap();
    d.software.claim = software;
    (d, setting, opened)
}

/// Some pictures from a keyframe on. Is the graphics chip in use after them?
fn plays(d: &mut Decoding) -> bool {
    let mut rgba = vec![];
    for (i, au) in aus().iter().enumerate().take(4) {
        assert_eq!(d.feed(au, i == 0, false, &mut rgba), Step::Picture(SIZE), "picture {i}");
    }
    d.state().hardware
}

/// What OpenH264 makes of the stream.
fn reference() -> Vec<Vec<u8>> {
    let mut sw = Software::new().unwrap();
    aus()
        .iter()
        .map(|au| {
            let mut rgba = vec![];
            assert_eq!(sw.decode(au, &mut rgba), Ok(Some(SIZE)));
            rgba
        })
        .collect()
}

#[test]
fn the_graphics_chip_takes_over_at_a_keyframe_with_the_same_pictures() {
    let (mut d, _, _) = decoding(Fault::None, 0);
    let mut rgba = vec![];
    assert_eq!(d.feed(aus()[1], false, false, &mut rgba), Step::Nothing, "nothing before a keyframe");
    assert!(!d.state().hardware);
    for (i, (au, right)) in aus().iter().zip(reference()).enumerate() {
        assert_eq!(d.feed(au, i == 0, false, &mut rgba), Step::Picture(SIZE), "picture {i}, with no delay");
        assert!(rgba.iter().zip(&right).all(|(a, b)| a.abs_diff(*b) <= 1), "the colours of picture {i}");
    }
    let s = d.state();
    assert_eq!((s.label.as_str(), s.hardware, s.why, s.failed), ("Vulkan Video (Stand-in chip)", true, None, false));
    assert!(s.claim.width >= 1280 && s.claim.fps >= 1);
}

#[test]
fn each_fault_of_the_hardware_leads_to_software() {
    for (fault, why) in [
        (Fault::Error, "lost the device"),
        (Fault::Nothing, "it holds pictures back"),
        (Fault::WrongSize, "a picture of 320×120 in place of 320×240"),
        (Fault::Hang, "the graphics driver does not answer"),
        (Fault::Dies, "the graphics driver stopped"),
    ] {
        let (mut d, _, opened) = decoding(fault, 3);
        let mut rgba = vec![];
        let aus = aus();
        for (i, au) in aus.iter().enumerate().take(3) {
            assert_eq!(d.feed(au, i == 0, false, &mut rgba), Step::Picture(SIZE), "{fault:?}");
        }
        let start = Instant::now();
        let mut steps = vec![];
        while d.state().hardware {
            steps.push(d.feed(aus[3 + steps.len()], false, false, &mut rgba));
            assert!(steps.len() <= 2, "{fault:?}: {steps:?}");
        }
        assert!(start.elapsed() < Duration::from_millis(2500), "{fault:?} took {:?}", start.elapsed());
        assert_eq!(steps.last(), Some(&Step::Error), "{fault:?}");
        let s = d.state();
        assert_eq!((s.label.as_str(), s.why.as_deref(), s.failed), ("OpenH264 (software)", Some(why), true));
        // Only the next keyframe can be decoded, then all of them.
        assert_eq!(d.feed(aus[6], false, false, &mut rgba), Step::Nothing);
        for (i, au) in aus.iter().enumerate() {
            assert_eq!(d.feed(au, i == 0, false, &mut rgba), Step::Picture(SIZE), "{fault:?}");
        }
        assert!(!d.state().hardware && opened.load(Ordering::Relaxed) == 1, "not tried again by itself");
    }
}

/// The graphics chip needs longer to open than to the next keyframe: software plays until a
/// keyframe finds it open.
#[test]
fn software_plays_while_the_graphics_chip_opens() {
    let (tx, rx) = mpsc::channel();
    let rx = Mutex::new(Some(rx));
    let open: Opener = Arc::new(move || rx.lock().unwrap().take().expect("opened once"));
    let mut d = Decoding::new(open, Arc::default()).unwrap();
    d.software.claim = Claim::default();
    assert!(!plays(&mut d) && !plays(&mut d));
    assert_eq!((d.state().why, d.state().failed), (None, false), "this is no fault");
    tx.send(opens_with(Fault::None, 0)).unwrap();
    assert_eq!(d.feed(aus()[4], false, false, &mut vec![]), Step::Picture(SIZE));
    assert!(!d.state().hardware, "not between two keyframes");
    assert!(plays(&mut d));
}

/// One picture kept back is no fault, and each keyframe starts the count again. After one
/// second without a picture, it is one.
#[test]
fn no_picture_for_one_second_is_a_fault() {
    let (mut d, _, _) = decoding(Fault::Nothing, 1);
    let mut rgba = vec![];
    let mut keyframe = |d: &mut Decoding| d.feed(aus()[0], true, false, &mut rgba);
    assert_eq!(keyframe(&mut d), Step::Picture(SIZE));
    for _ in 0..2 {
        assert_eq!(keyframe(&mut d), Step::Nothing);
        assert!(d.state().hardware);
    }
    d.waiting = d.waiting.map(|t| t - NO_PICTURE);
    assert_eq!(keyframe(&mut d), Step::Picture(SIZE), "software shows this keyframe");
    let s = d.state();
    assert_eq!((s.hardware, s.failed, s.why.as_deref()), (false, true, Some("no picture for 1 second")));
}

/// The picture of a keyframe is not lost with the hardware.
#[test]
fn a_fault_at_a_keyframe_costs_no_picture() {
    let (mut d, _, _) = decoding(Fault::Error, 0);
    let mut rgba = vec![];
    assert_eq!(d.feed(aus()[0], true, false, &mut rgba), Step::Picture(SIZE));
    assert!(d.state().failed && !d.state().hardware);
    assert_eq!(d.feed(aus()[1], false, false, &mut rgba), Step::Picture(SIZE));
}

#[test]
fn the_setting_works_while_a_stream_runs() {
    let (mut d, setting, opened) = decoding(Fault::None, 0);
    let mut rgba = vec![];
    let mut play = |d: &mut Decoding| {
        for (i, au) in aus().iter().enumerate().take(4) {
            assert_eq!(d.feed(au, i == 0, false, &mut rgba), Step::Picture(SIZE));
        }
        d.state().hardware
    };
    assert!(play(&mut d));
    setting.set(Want::Software);
    assert!(!play(&mut d));
    assert_eq!(d.state().why, None, "a choice is not a fault");
    setting.set(Want::Best);
    assert!(play(&mut d) && opened.load(Ordering::Relaxed) == 2);
    // From the start: the graphics chip is not touched.
    let open: Opener = Arc::new(|| panic!("not opened"));
    let setting = Setting::default();
    setting.set(Want::Software);
    let mut d = Decoding::new(open, Arc::new(setting)).unwrap();
    assert!(!play(&mut d));
}

/// A chip that fails its test, crashes or gives an error is passed over.
#[test]
fn the_first_graphics_chip_that_passes_the_test_is_used() {
    let tried = AtomicUsize::new(0);
    let spawn = |n: usize| {
        tried.fetch_add(1, Ordering::Relaxed);
        stand_in(match n {
            0 => Some(Err("no memory".into())),
            1 => Some(Ok((Fault::WrongPicture, 2))),
            2 => Some(Ok((Fault::Dies, 0))),
            _ => Some(Ok((Fault::None, 0))),
        })
    };
    assert!(open_with(&spawn, (320, 240)).is_ok_and(|d| d.label().contains("Stand-in")));
    assert_eq!(tried.load(Ordering::Relaxed), 4);
    let why = |r: Result<Box<dyn Decoder>, String>| r.err().unwrap();
    assert_eq!(why(opens_with(Fault::WrongPicture, 3)), "Stand-in chip: its test pictures are wrong");
    assert_eq!(why(opens_with(Fault::Nothing, 0)), "Stand-in chip: it gave no test picture");
    assert!(why(open_with(&|_| stand_in(None), (320, 240))).contains("no graphics chip"));
    assert!(why(open_with(&|_| Err(std::io::Error::other("no such file")), (320, 240))).contains("no such file"));
}

#[test]
fn the_second_way_is_tried_when_the_first_has_no_good_chip() {
    // macOS has one way only, VideoToolbox: nothing after it is asked.
    let second = WAYS.len() > 1;
    assert_eq!(second, !cfg!(target_os = "macos"));
    // A driver without the first way, one that fails there, and one with wrong pictures there.
    let first: [fn() -> std::io::Result<Pipes>; 3] =
        [|| stand_in(None), || stand_in(Some(Err("no library".into()))), || stand_in(Some(Ok((Fault::WrongPicture, 0))))];
    for way in first {
        let asked = std::sync::Mutex::new(vec![]);
        let spawn = |n: usize| {
            asked.lock().unwrap().push(n);
            match n {
                0 => way(),
                MOST_CHIPS => stand_in(Some(Ok((Fault::None, 0)))),
                _ => stand_in(None),
            }
        };
        assert_eq!(open_with(&spawn, (320, 240)).is_ok(), second);
        let asked = asked.lock().unwrap();
        if second {
            assert_eq!(asked.last(), Some(&MOST_CHIPS), "the first chip of the second way");
        } else {
            assert!(asked.iter().all(|n| *n < MOST_CHIPS), "{asked:?}");
        }
    }
    // The reasons of both ways are there.
    let e = open_with(
        &|n| {
            stand_in(match n {
                0 => Some(Err("one".into())),
                MOST_CHIPS => Some(Err("two".into())),
                _ => None,
            })
        },
        (320, 240),
    );
    let e = e.err().unwrap();
    assert!(e.contains("one") && e.contains("two") == second, "{e}");
}

#[test]
fn the_rows_of_a_picture_come_without_the_space_between_them() {
    // 4 x 2 visible at (2, 2) in rows of 10 bytes, 6 rows of brightness, then 3 rows of colour.
    let (pitch, rows) = (10, 6);
    let src: Vec<u8> = (0..pitch * (rows + rows / 2)).map(|i| i as u8).collect();
    let got = packed(&src, pitch, rows, (2, 2), (4, 2)).unwrap();
    assert_eq!(got, [22, 23, 24, 25, 32, 33, 34, 35, 72, 73, 74, 75]);
    // A driver that says a wrong size gives an error, never a read outside the picture.
    assert!(packed(&src, pitch, rows, (2, 2), (4, 6)).is_none());
    assert!(packed(&src, pitch, rows, (8, 0), (4, 2)).is_none());
    assert!(packed(&src[..50], pitch, rows, (0, 0), (4, 2)).is_none());
    assert!(packed(&src, pitch, rows, (0, 0), (0, 2)).is_none());
    assert!(packed(&src, pitch, usize::MAX, (0, 0), (4, 2)).is_none());
}

/// The statistics and the box name the way to the chip.
#[test]
fn the_way_to_the_chip_has_its_name() {
    for (api, label) in [("vulkan", "Vulkan Video (Stand-in chip)"), ("videotoolbox", "VideoToolbox (Stand-in chip)")] {
        let d = open_with(&|_| serves(Some(Ok(stand_in_chip(api, Fault::None, 0)))), (320, 240)).unwrap();
        assert_eq!((d.id(), d.label().as_str()), (api, label));
        let open: Opener = Arc::new(move || {
            let (tx, rx) = mpsc::channel();
            tx.send(open_with(&|_| serves(Some(Ok(stand_in_chip(api, Fault::None, 0)))), (320, 240))).unwrap();
            rx
        });
        let mut d = Decoding::new(open, Arc::default()).unwrap();
        // The claim of the stand-in is measured: software must not be better.
        d.software.claim = Claim::default();
        let said = |d: &Decoding| match d.state().message() {
            tapkvm_proto::Control::DecoderInfo { decoder, hardware, .. } => (decoder, hardware),
            m => panic!("{m:?}"),
        };
        assert_eq!(said(&d), ("openh264".into(), false));
        assert_eq!(d.feed(aus()[0], true, false, &mut vec![]), Step::Picture(SIZE));
        assert_eq!(said(&d), (api.into(), true));
    }
}

/// A driver can hang while it closes: its process then stays after the end of its input.
/// Ending it must work also while another thread waits for it.
#[cfg(unix)]
#[test]
fn a_process_that_does_not_end_is_ended_while_another_thread_waits_for_it() {
    use std::process::{Command, Stdio};
    let child = Command::new("sleep").arg("20").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let Pipes { to, from, mut end, reap } = pipes_of(child).unwrap();
    drop((to, from));
    let (reaping, reaps) = mpsc::channel();
    let (tell, done) = mpsc::channel();
    let told = tell.clone();
    std::thread::spawn(move || {
        reaping.send(()).unwrap();
        reap();
        let _ = told.send("reaped");
    });
    reaps.recv().unwrap();
    // Time for the other thread to wait for the process. Without it, the test finds less.
    assert_eq!(done.recv_timeout(Duration::from_millis(200)), Err(mpsc::RecvTimeoutError::Timeout), "it still runs");
    std::thread::spawn(move || {
        end();
        let _ = tell.send("ended");
    });
    let next = || done.recv_timeout(Duration::from_secs(5)).expect("the end of the process waits for the process");
    let mut both = [next(), next()];
    both.sort();
    assert_eq!(both, ["ended", "reaped"]);
}

/// The process is ended before its input closes: it gets no chance to hang while it closes.
#[test]
fn the_process_is_ended_before_its_input_closes() {
    struct Input(mpsc::Sender<()>);
    impl std::io::Write for Input {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Drop for Input {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let (close, closed) = mpsc::channel();
    let (tell, order) = mpsc::channel();
    let end = move || {
        let _ = tell.send(closed.recv_timeout(Duration::from_millis(200)).is_err());
    };
    let first: &[u8] = b"n\x00\x00\x00\x00";
    let p = Pipes { to: Box::new(Input(close)), from: Box::new(first), end: Box::new(end), reap: Box::new(|| {}) };
    drop(Link::new(p).unwrap());
    assert_eq!(order.try_recv(), Ok(true), "the input was open when the process was ended");
}

/// The app does not believe what comes through the pipe.
#[test]
fn answers_that_are_not_right_are_refused() {
    let says = |bytes: &'static [u8]| {
        let p = Pipes { to: Box::new(std::io::sink()), from: Box::new(bytes), end: Box::new(|| {}), reap: Box::new(|| {}) };
        open_with(
            &move |_| Ok(Pipes { from: Box::new(bytes), to: Box::new(std::io::sink()), end: Box::new(|| {}), reap: Box::new(|| {}) }),
            (320, 240),
        )
        .err()
        .map(|e| (drop(p), e).1)
        .unwrap()
    };
    assert_eq!(says(b""), "the graphics driver stopped");
    assert_eq!(says(b"libva info: a driver that prints"), "the graphics driver stopped", "a length of many megabytes");
    assert_eq!(says(b"q\x00\x00\x00\x00"), "an answer that is not right");
    assert_eq!(says(b"y\x0b\x00\x00\x00vulkan\nName"), "an answer that is not right", "no size");
    assert_eq!(says(b"y\x11\x00\x00\x00other\nN\n4096\n4096"), "an answer that is not right", "an unknown way");
    assert_eq!(
        says(b"y\x12\x00\x00\x00vulkan\nN\n4096\n4096p\x09\x00\x00\x00\xff\xff\xff\xff\xff\xff\xff\xff\x01"),
        "N: its test pictures are wrong"
    );
    assert_eq!(says(b"y\x12\x00\x00\x00vulkan\nN\n4096\n4096p\x01\x00\x00\x00\x00"), "N: an answer that is not right");
}

#[test]
fn a_claim_follows_the_measured_time() {
    let c = |ms, largest| {
        let c = Claim::measured(ms, 1.5, largest);
        (c.width, c.height, c.fps)
    };
    assert_eq!(c(0.6, (4096, 4096)), (4096, 2304, 117), "a graphics card");
    assert_eq!(c(0.6, (1920, 1088)), (1920, 1080, 240), "the limit of the chip");
    assert_eq!(c(2.2, (4096, 2304)), (4096, 2304, 32));
    assert_eq!(c(5.0, (4096, 2304)), (2560, 1440, 36));
    assert_eq!(c(100.0, (4096, 2304)), (1280, 720, 7), "a slow board says so");
    assert_eq!(c(0.0, (4096, 2304)).2, 240);
    let m = State { id: "openh264", hardware: false, claim: Claim { width: 1280, height: 720, fps: 60 }, ..Default::default() }.message();
    assert_eq!(m.to_json(), r#"{"type":"decoder_info","decoder":"openh264","hardware":false,"width":1280,"height":720,"fps":60}"#);
}

const S: fn(u64) -> Duration = Duration::from_secs;
const UHD: Size = (3840, 2160);

/// 3 seconds of 2160p in which the decoder was busy for so many percent of the time.
fn busy(d: &mut Decoding, percent: u32) {
    let claim = d.current().claim();
    d.load.window(S(3), S(3) * percent / 100, 72, UHD, claim);
}

/// So many seconds of low load.
fn calm(d: &mut Decoding, seconds: u64) {
    (0..seconds / 3).for_each(|_| busy(d, 40));
}

#[test]
fn a_decoder_that_does_not_keep_up_lowers_its_claim() {
    use super::load::overload;
    assert_eq!(overload(S(3), Duration::from_millis(2600), 90, UHD), None);
    assert_eq!(overload(S(3), Duration::from_millis(2900), 72, UHD), Some(uhd(19)));
    assert_eq!(overload(S(3), S(3), 0, UHD), Some(uhd(1)));
    let (mut d, _, _) = decoding(Fault::Error, 0);
    assert_eq!(d.state().claim, uhd(60));
    let ago = |ms| Instant::now().checked_sub(Duration::from_millis(ms)).unwrap();
    (d.load.since, d.load.busy) = (ago(3100), Duration::from_millis(3050));
    d.measured(SIZE, Instant::now());
    let c = d.state().claim;
    assert_eq!((c.width, c.height, c.fps), (320, 240, 1));
    // A gap in the stream counts for nothing.
    (d.load.since, d.load.busy) = (ago(60_000), Duration::from_millis(59_900));
    d.measured(SIZE, Instant::now());
    assert_eq!(d.state().claim, c);
}

/// Another program loads the computer for a moment: the claim comes back, and each time later.
#[test]
fn the_full_claim_comes_back_after_a_calm_time_and_later_each_time() {
    let (mut d, _, _) = decoding(Fault::None, 0);
    for rest in [30, 60, 120, 240, 480, 960, 960] {
        busy(&mut d, 100);
        assert_eq!((d.state().claim, d.state().full_claim), (uhd(19), uhd(60)));
        calm(&mut d, rest - 3);
        assert_eq!(d.state().claim, uhd(19), "not before {rest} s");
        calm(&mut d, 3);
        assert_eq!(d.state().claim, uhd(60), "after {rest} s");
    }
    // Ten good minutes: the next wait is short.
    calm(&mut d, 600);
    busy(&mut d, 100);
    calm(&mut d, 30);
    assert_eq!(d.state().claim, uhd(60));
}

#[test]
fn a_load_near_the_limit_does_not_raise_the_claim() {
    let (mut d, _, _) = decoding(Fault::None, 0);
    busy(&mut d, 100);
    calm(&mut d, 27);
    for percent in [85, 76, 95] {
        busy(&mut d, percent);
        calm(&mut d, 27);
        assert_eq!(d.state().claim, uhd(19), "{percent} % starts the calm time again");
    }
    calm(&mut d, 3);
    assert_eq!(d.state().claim, uhd(60));
}

#[test]
fn a_new_connection_starts_with_the_full_claim() {
    let (mut d, _, _) = decoding(Fault::None, 0);
    busy(&mut d, 100);
    let mut shown = d.state();
    assert_eq!(shown.claim, uhd(19));
    shown.new_connection();
    d.new_connection();
    assert_eq!((shown.claim, d.state()), (uhd(60), shown), "the router and the decoder agree");
}

/// The PC slept, or its driver was updated: the graphics chip works again after a new connection.
#[test]
fn a_new_connection_opens_a_graphics_chip_again_that_failed() {
    let (mut d, setting, opened) = decoding(Fault::None, 0);
    let opens = || opened.load(Ordering::Relaxed);
    assert!(plays(&mut d));
    d.give_up("lost the device".into());
    assert!(!plays(&mut d) && d.state().failed && opens() == 1, "not by itself");
    d.new_connection();
    assert!(plays(&mut d) && opens() == 2);
    assert_eq!((d.state().why, d.state().failed), (None, false), "the next fault is said again");
    // It fails again: not at once, but without another connection when the time is over.
    d.give_up("lost the device".into());
    d.new_connection();
    assert!(!plays(&mut d) && opens() == 2);
    d.retry.not_before = Instant::now();
    assert!(plays(&mut d) && opens() == 3);
    // The setting has the last word.
    d.give_up("lost the device".into());
    setting.set(Want::Software);
    d.new_connection();
    d.retry.not_before = Instant::now();
    assert!(!plays(&mut d) && opens() == 3);
}

/// A driver that always fails is not opened again and again on a bad network.
#[test]
fn a_broken_driver_is_opened_less_and_less() {
    let (mut d, _, opened) = decoding(Fault::Error, 0);
    let mut waits = vec![];
    for n in 1..=9 {
        assert!(!plays(&mut d) && d.state().failed);
        assert_eq!(opened.load(Ordering::Relaxed), n);
        waits.push(d.retry.not_before.saturating_duration_since(Instant::now()).as_secs_f32().round() as u32);
        d.new_connection();
        d.retry.not_before = Instant::now();
    }
    assert_eq!(waits, [0, 60, 120, 240, 480, 960, 1920, 3600, 3600]);
    // One that worked for ten minutes gets a short wait again.
    d.retry.used = Instant::now().checked_sub(S(600)).unwrap();
    d.give_up("lost the device".into());
    assert!(d.retry.not_before <= Instant::now());
}

/// The chip would lower what the box may send: software goes on, and the statistics say why.
#[test]
fn a_graphics_chip_that_is_slower_than_software_is_not_used() {
    let (mut d, _, opened) = decoding_with(Fault::None, 0, uhd(24), uhd(36));
    assert!(!plays(&mut d) && !plays(&mut d));
    let s = d.state();
    assert_eq!((s.claim, s.failed, s.id), (uhd(36), false, "openh264"));
    assert_eq!(s.why.as_deref(), Some("the graphics chip is slower than software on this computer"));
    assert_eq!(opened.load(Ordering::Relaxed), 1, "opened one time only");
    // Nearly the same: the chip leaves the processor free.
    let (mut d, _, _) = decoding_with(Fault::None, 0, uhd(29), uhd(36));
    assert!(plays(&mut d));
    // Software can not play this stream (320×240 at 30 is 2.3 million pixels a second).
    let slow = |fps| Claim { width: 320, height: 240, fps };
    let (mut d, _, _) = decoding_with(Fault::None, 0, slow(10), slow(29));
    assert!(plays(&mut d));
    let (mut d, _, _) = decoding_with(Fault::None, 0, slow(10), slow(30));
    assert!(!plays(&mut d));
}

/// What a person selects, on a system where Automatic uses the graphics chip and on one where it
/// does not. There is one constant for each.
#[test]
fn the_setting_means_the_same_on_each_system() {
    use VideoDecoding::*;
    for (setting, with, without) in
        [(Automatic, Want::Best, Want::Software), (Hardware, Want::Hardware, Want::Hardware), (Software, Want::Software, Want::Software)]
    {
        assert_eq!((Want::of(setting, true), Want::of(setting, false)), (with, without), "{setting:?}");
    }
    assert_eq!(AUTOMATIC_USES_HARDWARE, cfg!(not(windows)), "off on Windows, on for Linux and macOS");
    let s = Setting::default();
    for w in [Want::Software, Want::Best, Want::Hardware] {
        s.set(w);
        assert_eq!(s.get(), w);
    }
}

/// Automatic leaves out a chip that is slower than software. A person who selects Hardware gets it.
#[test]
fn hardware_uses_a_slower_graphics_chip_too() {
    let (mut d, setting, opened) = decoding_with(Fault::None, 0, uhd(24), uhd(36));
    let opens = || opened.load(Ordering::Relaxed);
    assert!(!plays(&mut d));
    setting.set(Want::Hardware);
    assert!(plays(&mut d) && plays(&mut d) && opens() == 2);
    assert_eq!((d.state().why, d.state().claim), (None, uhd(24)));
    setting.set(Want::Best);
    assert!(!plays(&mut d) && opens() == 2);
    // A chip that is good for both goes on without a break.
    let (mut d, setting, opened) = decoding(Fault::None, 0);
    assert!(plays(&mut d));
    setting.set(Want::Hardware);
    assert!(plays(&mut d) && opened.load(Ordering::Relaxed) == 1);
    // One that failed is tried again after a change.
    d.give_up("lost the device".into());
    assert!(!plays(&mut d));
    setting.set(Want::Best);
    assert!(plays(&mut d) && opened.load(Ordering::Relaxed) == 2);
}

/// The computer is busy: the slower chip helps until there is time again.
#[test]
fn a_slower_graphics_chip_helps_while_software_does_not_keep_up() {
    let (mut d, _, opened) = decoding_with(Fault::None, 0, uhd(24), uhd(36));
    assert!(!plays(&mut d));
    busy(&mut d, 100);
    assert_eq!(d.state().claim, uhd(19));
    assert!(plays(&mut d) && opened.load(Ordering::Relaxed) == 2);
    assert_eq!(d.state().claim, uhd(24));
    calm(&mut d, 27);
    assert!(plays(&mut d));
    calm(&mut d, 3);
    assert!(!plays(&mut d) && d.state().claim == uhd(36));
    // The next time it stays longer, but a new connection starts again.
    busy(&mut d, 100);
    assert!(plays(&mut d));
    calm(&mut d, 30);
    assert!(plays(&mut d));
    d.new_connection();
    assert!(!plays(&mut d));
    // A chip that is slower than busy software does not help.
    let (mut d, _, opened) = decoding_with(Fault::None, 0, uhd(12), uhd(36));
    assert!(!plays(&mut d));
    busy(&mut d, 100);
    assert!(!plays(&mut d) && opened.load(Ordering::Relaxed) == 1);
}

/// The encoder must leave no picture out, in the sizes that the app uses.
#[test]
fn each_test_picture_is_there() {
    for (w, h) in [(640, 360), (1920, 1080)] {
        let c = TestClip::new(w, h).unwrap();
        assert!(c.aus.iter().all(|a| !a.is_empty()), "{w}×{h}: {:?}", c.aus.iter().map(Vec::len).collect::<Vec<_>>());
        assert_eq!(c.right().map(|r| r.len()), Ok(6), "{w}×{h}");
    }
}

/// Another program that is busy during the test makes some pictures slow. The decoder is as
/// fast as its fastest picture.
#[test]
fn a_busy_computer_does_not_lower_the_claim() {
    struct Slow(usize);
    impl Decoder for Slow {
        fn id(&self) -> &'static str {
            ""
        }
        fn label(&self) -> String {
            String::new()
        }
        fn claim(&self) -> Claim {
            Claim::default()
        }
        fn decode(&mut self, _: &[u8], _: &mut Vec<u8>) -> Result<Option<Size>, String> {
            self.0 += 1;
            // The fourth picture has the computer for itself. The first two do not count.
            std::thread::sleep(Duration::from_millis(if self.0 == 4 || self.0 < 3 { 1 } else { 120 }));
            Ok(Some(SIZE))
        }
        fn reset(&mut self) -> Result<(), String> {
            Ok(())
        }
    }
    let ms = TestClip::new(SIZE.0, SIZE.1).unwrap().time(&mut Slow(0)).unwrap() * (SIZE.0 * SIZE.1) as f32 / 1e6;
    assert!((1.0..60.0).contains(&ms), "{ms} ms");
}

// ================================================================ each path, with real streams

use tapkvm_proto::samples;

pub type Open = Box<dyn Fn() -> Result<Box<dyn Decoder>, String> + Send>;

/// The program `tapkvm-client` whose graphics chips the tests below use too. Without it, they use
/// only software and stand-ins (docs/TESTING.md, "Decoders with real graphics chips").
fn real_client() -> Option<std::path::PathBuf> {
    std::env::var_os("TAPKVM_TEST_GPU_CLIENT").map(Into::into)
}

/// The graphics chip number `n` of this computer, through the process of its own.
fn real_chip(client: &std::path::Path, n: usize) -> std::io::Result<Pipes> {
    use std::process::{Command, Stdio};
    let mut c = Command::new(client);
    pipes_of(c.args(["video-decoder", &n.to_string()]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?)
}

/// Each way from an access unit to the picture on the screen.
pub fn paths() -> Vec<(String, Open)> {
    let first = |n: usize, p: fn() -> AnyChip| if n == 0 { serves(Some(Ok(p()))) } else { stand_in(None) };
    let mut all: Vec<(String, Open)> = vec![
        ("OpenH264".into(), Box::new(|| Ok(Box::new(Software::new()?)))),
        ("Vulkan (stand-in)".into(), Box::new(move || open_with(&|n| first(n, || stand_in_chip("vulkan", Fault::None, 0)), SIZE))),
        (
            "VideoToolbox (stand-in)".into(),
            Box::new(move || {
                let chip = || Box::new(|| Box::new(super::videotoolbox::tests::chip(Default::default())) as Box<dyn Chip>) as AnyChip;
                open_with(&|n| first(n, chip), SIZE)
            }),
        ),
    ];
    if let Some(client) = real_client() {
        // Both ways to the chips. The numbers of the second way start after those of the first.
        let mut n = 0;
        while n < 3 * super::worker::MOST_CHIPS {
            let client = client.clone();
            let open: Open = Box::new(move || open_with(&|k| if k == 0 { real_chip(&client, n) } else { stand_in(None) }, (1920, 1080)));
            match open() {
                Ok(d) => (all.push((d.label(), open)), n += 1).1,
                Err(e) if e.starts_with("no graphics chip") => n = (n / super::worker::MOST_CHIPS + 1) * super::worker::MOST_CHIPS,
                Err(e) => panic!("chip {n}: {e}"),
            }
        }
        assert!(all.len() > 3, "no graphics chip");
    }
    all
}

/// The source pictures are known: each decoder shows their colours, whatever the encoder says or
/// does not say. Before 1.6.0, the client showed 1080p of nvh264enc and x264enc in wrong colours.
#[test]
fn each_decoder_shows_the_colours_of_the_source() {
    let mut wrong = vec![];
    for (path, open) in paths() {
        let mut d = open().unwrap();
        for s in &samples::all_colours() {
            // Another stream starts, as after a change of the encoder.
            d.reset().unwrap();
            let mut rgba = vec![];
            for (i, au) in samples::access_units(s.data).iter().enumerate() {
                assert_eq!(d.decode(au, &mut rgba), Ok(Some(s.size)), "{path}, {}, picture {i}", s.name);
                wrong.extend(s.wrong(&rgba).map(|w| format!("{path}, {}, picture {i}: {w}", s.name)));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The way of `open` in the choice, as the app uses it. Software is selected for OpenH264.
fn in_use(path: &str, open: Open) -> Decoding {
    let setting = Setting::default();
    setting.set(if path == "OpenH264" { Want::Software } else { Want::Hardware });
    let open = Mutex::new(open);
    let open: Opener = Arc::new(move || {
        let (tx, rx) = mpsc::channel();
        tx.send((open.lock().unwrap())()).unwrap();
        rx
    });
    Decoding::new(open, Arc::new(setting)).unwrap()
}

/// The same for the thread of the window: the chip opens in the background, as in the app.
pub fn in_background(path: &str, open: Open) -> (Opener, Arc<Setting>) {
    let setting = Setting::default();
    setting.set(if path == "OpenH264" { Want::Software } else { Want::Hardware });
    let open = Arc::new(Mutex::new(open));
    let open: Opener = Arc::new(move || {
        let ((tx, rx), open) = (mpsc::channel(), open.clone());
        std::thread::spawn(move || tx.send((open.lock().unwrap())()));
        rx
    });
    (open, Arc::new(setting))
}

/// The pictures of a sample, all with the right size and colours, and none late.
fn shows(d: &mut Decoding, s: &samples::Sample, reset: bool, what: &str) {
    let mut rgba = vec![];
    for (k, au) in samples::access_units(s.data).iter().enumerate().take(2) {
        assert_eq!(d.feed(au, k == 0, k == 0 && reset, &mut rgba), Step::Picture(s.size), "{what}, {}, picture {k}", s.name);
        assert_eq!(samples::wrong_patch(&rgba, s.size), None, "{what}, {}, picture {k}", s.name);
    }
}

/// The box moves a viewer between its main and its light stream at a keyframe, also many times.
/// With and without a restart (DISCONTINUITY), the same decoder goes on and no picture is lost.
#[test]
fn each_decoder_follows_each_change_of_the_size() {
    for (path, open) in paths() {
        let mut d = in_use(&path, open);
        for (n, i) in [3, 4, 0, 5, 3, 4, 5, 3, 6, 3, 1, 4].into_iter().enumerate() {
            shows(&mut d, &samples::COLOURS[i], n % 2 == 1, &format!("{path}, change {n}"));
            assert_eq!((d.state().hardware, d.state().failed), (path != "OpenH264", false), "{path}, change {n}");
        }
        // After a restart in the middle of a stream, the first keyframe is the next picture.
        let aus = samples::access_units(samples::COLOURS[3].data);
        assert_eq!(d.feed(aus[1], false, true, &mut vec![]), Step::Nothing, "{path}");
        shows(&mut d, &samples::COLOURS[3], false, &path);
    }
}

/// 300 pictures of an AMD encoder after one keyframe.
#[test]
fn each_decoder_shows_each_picture_of_an_amd_encoder() {
    for (path, open) in paths() {
        let mut d = in_use(&path, open);
        let mut rgba = vec![];
        for (i, au) in samples::access_units(samples::AMD_300).iter().enumerate() {
            assert_eq!(d.feed(au, i == 0, false, &mut rgba), Step::Picture(SIZE), "{path}, picture {i}");
        }
        assert!((0.01..1000.0).contains(&d.took_ms()), "{path}: {} ms", d.took_ms());
    }
}

/// An app of 1.5.1 gives each access unit to OpenH264 as it comes. It plays what a server on a PC
/// with a VA encoder sends. `TAPKVM_TEST_VA` is a folder with more streams of such a server.
#[test]
fn an_app_of_1_5_1_plays_the_va_stream_of_a_pc() {
    let pictures = |data: &[u8]| {
        let mut dec = Software::open().unwrap();
        let units = samples::access_units(data);
        (units.iter().filter(|au| matches!(dec.decode(au), Ok(Some(_)))).count(), units.len())
    };
    let mut streams = vec![("the sample".to_string(), samples::VA_PC.to_vec())];
    if let Some(dir) = std::env::var_os("TAPKVM_TEST_VA") {
        streams.extend(
            std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).map(|p| (p.display().to_string(), std::fs::read(p).unwrap())),
        );
    }
    for (name, data) in streams {
        let (shown, sent) = pictures(&data);
        assert!(sent >= 90 && shown == sent, "{name}: {shown} of {sent} pictures");
    }
    // The test finds the fault: a High stream of the same chip.
    let (shown, sent) = pictures(samples::AMD_300);
    assert!(shown < sent / 2, "{shown} of {sent}");
}

/// The kB of memory and the open handles of this process and of each process that it started.
#[cfg(target_os = "linux")]
fn holds() -> Vec<(u64, usize)> {
    let of = |pid: &str| {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        let memory = status.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().strip_suffix(" kB")?.parse().ok());
        (memory.unwrap_or(0), std::fs::read_dir(format!("/proc/{pid}/fd")).map_or(0, |d| d.count()))
    };
    let tasks = std::fs::read_dir("/proc/self/task").unwrap().flatten();
    let children: String = tasks.filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok()).collect();
    std::iter::once("self").chain(children.split_whitespace()).map(of).collect()
}

/// Many streams one after the other. First only other sizes and restarts, in the same decoder. Then
/// also damaged data, other decoders and new connections. Each good stream shows.
/// With TAPKVM_TEST_SOAK_SECONDS, each half takes this long for each decoder, and the memory and the
/// handles must not grow (docs/TESTING.md, "Decoders with real graphics chips").
#[test]
fn a_long_run_with_many_changes() {
    let seconds = std::env::var("TAPKVM_TEST_SOAK_SECONDS").ok().map(|s| s.parse::<f64>().unwrap());
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 8) as usize % n
    };
    for (path, open) in paths() {
        let mut d = in_use(&path, open);
        for calm in [true, false] {
            let (start, mut streams, mut changes) = (Instant::now(), 0u32, 0u32);
            // The first fifth warms up: then the largest picture and each buffer were there.
            #[cfg(target_os = "linux")]
            let mut before = None;
            while seconds.map_or(streams < 20, |s| start.elapsed().as_secs_f64() < s) {
                streams += 1;
                let s = &samples::COLOURS[if seconds.is_none() { 3 + rnd(4) } else { rnd(samples::COLOURS.len()) }];
                match rnd(8) {
                    _ if calm => {}
                    // The next stream has another decoder.
                    0 => {
                        d.setting.set(if d.want == Want::Software { Want::Hardware } else { Want::Software });
                        changes += 1;
                    }
                    1 => d.new_connection(),
                    2 => {
                        let mut au = samples::access_units(s.data)[rnd(2)].to_vec();
                        for _ in 0..1 + rnd(4) {
                            let at = 5 + rnd(au.len() - 5);
                            au[at] = rnd(256) as u8;
                        }
                        let _ = d.feed(&au, true, rnd(2) == 0, &mut vec![]);
                    }
                    _ => {}
                }
                shows(&mut d, s, rnd(2) == 0, &format!("{path}, stream {streams}"));
                assert!(!calm || d.state().hardware == (path != "OpenH264"), "{path}: {:?}", d.state().why);
                #[cfg(target_os = "linux")]
                if seconds.is_some_and(|s| before.is_none() && start.elapsed().as_secs_f64() > s / 5.0) {
                    before = Some(holds());
                }
            }
            assert!(calm || changes > 0);
            #[cfg(target_os = "linux")]
            if let Some(b) = before {
                let now = holds();
                println!("{path}, calm {calm}: {} pictures, {changes} other decoders, (kB, handles) {b:?} → {now:?}", streams * 2);
                assert!(now.len() <= 2, "{path}: a process stays");
                // After a change, the second process is a new one: only this one compares.
                for (b, n) in b.iter().zip(&now).take(if calm { 2 } else { 1 }) {
                    assert!(n.0 < b.0 + 30_000 && n.1 <= b.1 + 8, "{path}: {b:?} → {n:?}");
                }
            }
        }
    }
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
    let mut d = in_use("OpenH264", Box::new(|| Err("none".into())));
    for round in 0..140 {
        let s = &samples::COLOURS[3 + rnd(4)];
        let mut au = samples::access_units(s.data)[0].to_vec();
        for _ in 0..1 + rnd(4) {
            // Most of them in the parameter sets and the first slice header.
            let at = 5 + rnd(60);
            au[at] = rnd(256) as u8;
        }
        let _ = d.feed(&au, true, false, &mut vec![]);
        shows(&mut d, &samples::COLOURS[3 + rnd(4)], false, &format!("round {round}"));
    }
}

// ================================================================ what VA-API must know

/// Writes the bits of a stream.
#[derive(Default)]
struct Pen(Vec<bool>);

impl Pen {
    fn u(mut self, n: u32, v: u32) -> Self {
        self.0.extend((0..n).rev().map(|i| v >> i & 1 == 1));
        self
    }
    fn ue(self, v: u32) -> Self {
        let n = 32 - (v + 1).leading_zeros();
        self.u(n - 1, 0).u(n, v + 1)
    }
    fn nal(self, head: u8) -> Vec<u8> {
        let mut bits = self.u(1, 1).0;
        bits.resize(bits.len().next_multiple_of(8), false);
        let bytes = bits.chunks(8).map(|c| c.iter().fold(0, |v, b| v << 1 | u8::from(*b)));
        [0, 0, 0, 1, head].into_iter().chain(bytes).collect()
    }
}

/// 64×48, Main, 4 bits of `frame_num`, the order of type 2, `refs` references. Then a PPS with CAVLC.
fn sets(refs: u32) -> Vec<u8> {
    let sps = Pen::default().u(8, 77).u(16, 30).ue(0).ue(0).ue(2).ue(refs).u(1, 0).ue(3).ue(2).u(1, 1).u(1, 1).u(2, 0);
    let pps = Pen::default().ue(0).ue(0).u(2, 0).ue(0).ue(refs - 1).ue(0).u(3, 0).ue(0).ue(0).ue(0).u(3, 0);
    [sps.nal(0x67), pps.nal(0x68)].concat()
}

/// A P slice. `moves` changes the order of the references, `marking` says what becomes of them.
fn p_slice(frame_num: u32, moves: &[(u32, u32)], marking: &[&[u32]]) -> Vec<u8> {
    let mut b = Pen::default().ue(0).ue(5).ue(0).u(4, frame_num).u(1, 0).u(1, u32::from(!moves.is_empty()));
    for (kind, by) in moves {
        b = b.ue(*kind).ue(*by);
    }
    if !moves.is_empty() {
        b = b.ue(3);
    }
    b = b.u(1, u32::from(!marking.is_empty()));
    for v in marking.iter().flat_map(|m| m.iter()) {
        b = b.ue(*v);
    }
    if !marking.is_empty() {
        b = b.ue(0);
    }
    b.ue(0).nal(0x61)
}

fn idr(long: u32) -> Vec<u8> {
    Pen::default().ue(0).ue(7).ue(0).u(4, 0).ue(0).u(1, 0).u(1, long).ue(0).nal(0x65)
}

/// The numbers of the references in the order in which the slice uses them.
fn order(s: &mut super::slices::Stream, au: &[u8]) -> Vec<u32> {
    s.picture(au).unwrap().unwrap().slices[0].refs.iter().map(|r| r.frame_num).collect()
}

/// The newest picture comes first, the oldest one goes, and `frame_num` starts again after 15.
#[test]
fn the_references_of_a_picture_are_the_newest_ones() {
    let mut s = super::slices::Stream::default();
    let first = s.picture(&[sets(3), idr(0)].concat()).unwrap().unwrap();
    assert_eq!((first.sps.visible, first.refs.len(), first.slices[0].intra, first.poc), ((64, 48), 0, true, [0, 0]));
    assert_eq!(order(&mut s, &p_slice(1, &[], &[])), [0]);
    assert_eq!(order(&mut s, &p_slice(2, &[], &[])), [1, 0]);
    for n in 3..40u32 {
        let p = s.picture(&p_slice(n % 16, &[], &[])).unwrap().unwrap();
        let refs: Vec<_> = p.slices[0].refs.iter().map(|r| r.frame_num).collect();
        assert_eq!(refs, [n - 1, n - 2, n - 3].map(|v| v % 16), "picture {n}");
        assert_eq!(p.poc, [n as i32 * 2; 2]);
        assert!(p.refs.iter().all(|r| r.surface != p.surface) && p.surface < 4, "picture {n}: a place that is in use");
    }
}

/// The commands of a stream: another order, a picture that goes, and one that stays for long.
#[test]
fn the_stream_can_change_the_references() {
    let start = |long| {
        let mut s = super::slices::Stream::default();
        s.picture(&[sets(3), idr(long)].concat()).unwrap();
        s
    };
    let mut s = start(0);
    s.picture(&p_slice(1, &[], &[])).unwrap();
    s.picture(&p_slice(2, &[], &[])).unwrap();
    // Three back is the keyframe. Then one forward from there.
    assert_eq!(order(&mut s, &p_slice(3, &[(0, 2), (1, 0)], &[])), [0, 1, 2]);
    // Command 1: the picture two before this one goes.
    assert_eq!(order(&mut s, &p_slice(4, &[], &[&[1, 1]])), [3, 2, 1]);
    assert_eq!(order(&mut s, &p_slice(5, &[], &[])), [4, 3, 1]);
    // A long-term picture is the last in the list, and newer ones do not push it out.
    let mut s = start(1);
    for n in 1..9 {
        s.picture(&p_slice(n, &[], &[])).unwrap();
    }
    assert_eq!(order(&mut s, &p_slice(9, &[], &[])), [8, 7, 0]);
    assert_eq!(order(&mut s, &p_slice(10, &[(2, 0)], &[])), [0, 9, 8]);
    // Command 5: all go, and the numbers start again.
    s.picture(&p_slice(11, &[], &[&[5]])).unwrap();
    assert_eq!(order(&mut s, &p_slice(1, &[], &[])), [0]);
}

/// The chip gets no picture that this file does not understand. No data can stop the process.
#[test]
fn a_stream_that_va_api_does_not_get_is_an_error() {
    let read = |au: &[u8]| super::slices::Stream::default().picture(au).map(|p| p.is_some());
    assert_eq!(read(&[sets(1), idr(0)].concat()), Ok(true));
    assert_eq!(read(&sets(1)), Ok(false), "no picture");
    assert!(read(&idr(0)).is_err(), "no parameter sets");
    assert!(read(&[sets(1), p_slice(1, &[], &[])].concat()).is_err(), "the earlier picture is not there");
    let outside = Pen::default().ue(12).ue(7).ue(0).u(4, 0).ue(0).u(2, 0).ue(0).nal(0x65);
    assert!(read(&[sets(1), outside].concat()).unwrap_err().contains("outside"));
    // Another size without a keyframe: the old pictures are not for it.
    let mut s = super::slices::Stream::default();
    s.picture(&[sets(1), idr(0)].concat()).unwrap();
    let wider = Pen::default().u(8, 77).u(16, 30).ue(0).ue(0).ue(2).ue(1).u(1, 0).ue(4).ue(2).u(1, 1).u(1, 1).u(2, 0).nal(0x67);
    assert!(s.picture(&[wider, p_slice(1, &[], &[])].concat()).unwrap_err().contains("not there"));
    let b_slice = Pen::default().ue(0).ue(6).ue(0).u(4, 0).nal(0x01);
    assert!(read(&[sets(1), b_slice].concat()).unwrap_err().contains("not I or P"));
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..20_000 {
        let mut s = super::slices::Stream::default();
        let mut au = [sets(3), idr(0)].concat();
        let _ = s.picture(&au);
        au.extend(p_slice(1, &[(0, 0)], &[&[1, 0]]));
        for _ in 0..3 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let at = (x >> 8) as usize % au.len();
            au[at] = (x >> 40) as u8;
        }
        for _ in 0..3 {
            if let Ok(Some(p)) = s.picture(&au) {
                assert!(p.surface <= 16 && p.refs.len() <= 16, "{p:?}");
            }
        }
    }
}

/// Each picture of the samples has its slices and its references.
#[test]
fn the_streams_of_our_encoders_are_understood() {
    for s in &samples::all_colours() {
        let mut stream = super::slices::Stream::default();
        for (i, au) in samples::access_units(s.data).iter().enumerate() {
            let p = stream.picture(au).unwrap_or_else(|e| panic!("{}, picture {i}: {e}", s.name)).unwrap();
            assert_eq!(p.sps.visible, s.size, "{}", s.name);
            assert!(p.slices.iter().all(|c| c.intra || !c.refs.is_empty()), "{}, picture {i}", s.name);
        }
    }
}

// ================================================================ the decoder of an ARM board (V4L2)

use super::v4l2::{Device, Filled, Ready, Stateful};
use std::collections::VecDeque;

/// What the stand-in for the kernel does wrong.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Trouble {
    None,
    /// A picture of the access unit before comes first.
    Late,
    Bad,
    Silent,
    /// It never gives an input buffer back.
    Full,
    ChangesAgain,
    NoFormat,
}

/// It has the rules of the kernel: two buffers for each side, and a picture only after the size is known.
struct Board {
    trouble: Trouble,
    dec: openh264::decoder::Decoder,
    input: [bool; 2],
    /// Access units that wait until the picture buffers are there.
    waiting: VecDeque<(usize, u32, Vec<u8>)>,
    output: Option<[bool; 2]>,
    pictures: std::collections::HashMap<usize, Vec<u8>>,
    told: bool,
    log: Arc<Mutex<Vec<String>>>,
}

impl Board {
    fn new(trouble: Trouble) -> (Self, Arc<Mutex<Vec<String>>>) {
        let log = Arc::new(Mutex::new(vec![]));
        let dec = openh264::decoder::Decoder::new().unwrap();
        let b = Self {
            trouble,
            dec,
            input: [false; 2],
            waiting: VecDeque::new(),
            output: None,
            pictures: Default::default(),
            told: false,
            log: log.clone(),
        };
        (b, log)
    }
    fn note(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }
}

impl Device for Board {
    fn name(&self) -> String {
        "board".into()
    }
    fn largest(&self) -> (u32, u32) {
        (1920, 1088)
    }
    fn start_input(&mut self, size: Size) -> Result<usize, String> {
        self.note(format!("start {}x{}", size.0, size.1));
        self.dec = openh264::decoder::Decoder::new().unwrap();
        Ok(2)
    }
    fn send(&mut self, slot: usize, au: &[u8], stamp: u32) -> Result<(), String> {
        assert!(!std::mem::replace(&mut self.input[slot], true), "buffer {slot} is in the device");
        self.waiting.push_back((slot, stamp, au.to_vec()));
        Ok(())
    }
    fn wait(&mut self, time: Duration) -> Result<Ready, String> {
        if !self.told && !self.waiting.is_empty() {
            self.told = true;
            return Ok(Ready { changed: true, ..Ready::default() });
        }
        if self.trouble == Trouble::ChangesAgain && self.output.is_some() {
            return Ok(Ready { changed: true, ..Ready::default() });
        }
        let Some((slot, stamp, au)) = self.waiting.pop_front().filter(|_| self.trouble != Trouble::Silent) else {
            std::thread::sleep(time.min(Duration::from_millis(20)));
            return Ok(Ready::default());
        };
        if self.trouble == Trouble::Late && stamp > 1 && !self.pictures.contains_key(&9) {
            self.pictures.insert(9, vec![]);
            self.waiting.push_front((slot, stamp, au));
            let out = self.output.as_mut().expect("the picture buffers");
            out[1] = false;
            return Ok(Ready { picture: Some(Filled { slot: 1, stamp: stamp - 1, bad: false }), ..Ready::default() });
        }
        let (_, nv12) = nv12_of(&mut self.dec, &au)?;
        let out = self.output.as_mut().expect("a picture before its buffers");
        let to = out.iter().position(|inside| *inside).expect("a picture buffer in the device");
        out[to] = false;
        self.pictures.insert(to, nv12);
        let free = if self.trouble == Trouble::Full { None } else { Some(slot) };
        if free.is_some() {
            self.input[slot] = false;
        }
        Ok(Ready { free, changed: false, picture: Some(Filled { slot: to, stamp, bad: self.trouble == Trouble::Bad }) })
    }
    fn start_output(&mut self, size: Size) -> Result<(), String> {
        self.note(format!("pictures {}x{}", size.0, size.1));
        if self.trouble == Trouble::NoFormat {
            return Err("the decoder gives no NV12".into());
        }
        self.output = Some([true; 2]);
        Ok(())
    }
    fn read(&self, slot: usize) -> Result<Vec<u8>, String> {
        assert!(!self.output.unwrap()[slot], "the device still writes into picture {slot}");
        Ok(self.pictures[&slot].clone())
    }
    fn give_back(&mut self, slot: usize) -> Result<(), String> {
        let out = self.output.as_mut().unwrap();
        assert!(!std::mem::replace(&mut out[slot], true), "picture {slot} is in the device");
        Ok(())
    }
    fn stop(&mut self) {
        self.note("stop".into());
        (self.input, self.output, self.told) = ([false; 2], None, false);
        self.waiting.clear();
    }
}

fn board_clip(w: usize, h: usize) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let c = super::TestClip::new(w, h).unwrap();
    let right = c.right().unwrap();
    (c.aus.iter().map(|au| h264::low_delay(au, h264::Reader::OpenH264).into_owned()).collect(), right)
}

#[test]
fn a_board_gives_each_picture_and_starts_again_for_another_size() {
    let (dev, log) = Board::new(Trouble::None);
    let mut chip = Stateful::new(dev);
    for (w, h) in [(320, 240), (640, 360)] {
        let (aus, right) = board_clip(w, h);
        assert!(aus.len() > 2, "more pictures than buffers");
        for (au, right) in aus.iter().zip(&right) {
            let (size, nv12) = chip.decode(au).unwrap().expect("a picture");
            assert_eq!(size, (w, h));
            assert!(nv12 == *right, "a wrong picture of {w}x{h}");
        }
    }
    chip.reset().unwrap();
    chip.reset().unwrap();
    drop(chip);
    let want = ["start 320x240", "pictures 320x240", "stop", "start 640x360", "pictures 640x360", "stop"];
    assert_eq!(*log.lock().unwrap(), want, "each start has one stop");
}

#[test]
fn a_board_shows_no_late_picture() {
    let mut chip = Stateful::new(Board::new(Trouble::Late).0);
    let (aus, right) = board_clip(320, 240);
    for (au, right) in aus.iter().zip(&right) {
        assert!(chip.decode(au).unwrap().expect("a picture").1 == *right);
    }
}

#[test]
fn a_board_with_trouble_stops_and_says_why() {
    let (aus, _) = board_clip(320, 240);
    for (trouble, why) in [
        (Trouble::Bad, "error in the picture"),
        (Trouble::ChangesAgain, "changed the size"),
        (Trouble::NoFormat, "no NV12"),
        (Trouble::Full, "takes no more data"),
    ] {
        let (dev, log) = Board::new(trouble);
        let mut chip = Stateful::new(dev);
        let e = aus.iter().find_map(|au| chip.decode(au).err()).unwrap_or_else(|| panic!("{trouble:?} gave no error"));
        assert!(e.contains(why), "{trouble:?}: {e}");
        assert_eq!(log.lock().unwrap().last().map(String::as_str), Some("stop"), "{trouble:?}");
    }
    let mut silent = Stateful::new(Board::new(Trouble::Silent).0);
    let start = std::time::Instant::now();
    assert!(silent.decode(&aus[0]).unwrap().is_none(), "no picture is no error");
    assert!(start.elapsed() < Duration::from_millis(900), "before the app stops to wait");
}

#[test]
fn a_board_waits_for_a_keyframe() {
    let (dev, log) = Board::new(Trouble::None);
    let mut chip = Stateful::new(dev);
    let (aus, _) = board_clip(320, 240);
    let later = aus.iter().find(|au| h264::info(au).is_none()).expect("a picture that is no keyframe");
    assert!(chip.decode(later).unwrap().is_none());
    assert!(log.lock().unwrap().is_empty(), "the device did not start");
}
