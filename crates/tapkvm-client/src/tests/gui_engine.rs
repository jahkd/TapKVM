//! The window's engine without a window (D124): the router that splits the
//! stream, the H.264 decoder thread, the sound player's buffering and sync,
//! background results (sign-in, snapshots, update checks) and starting up.

use super::fixtures;
use super::*;
use crate::fake_server::{self as fake, Reply, Server};

/// Wait until `cond` holds for the shared state.
#[track_caller]
fn wait(shared: &Mutex<Shared>, what: &str, cond: impl Fn(&Shared) -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !cond(&shared.lock().unwrap()) {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The router on its own thread, fed by the test.
struct Router {
    shared: Arc<Mutex<Shared>>,
    tx: mpsc::UnboundedSender<StreamEvent>,
    out: mpsc::UnboundedReceiver<Control>,
    video: video_queue::Receiver<VideoMsg>,
    thread: std::thread::JoinHandle<()>,
}

fn router(audio: Option<AudioPlayer>, video_slots: usize) -> Router {
    let (vtx, video) = video_queue::with_limits(0, video_slots);
    router_with(audio, vtx, video)
}

fn router_with(audio: Option<AudioPlayer>, mut vtx: video_queue::Sender<VideoMsg>, video: video_queue::Receiver<VideoMsg>) -> Router {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (tx, rx) = mpsc::unbounded_channel();
    let (out_tx, out) = mpsc::unbounded_channel();
    let s2 = shared.clone();
    let thread = std::thread::spawn(move || route(rx, &s2, &mut vtx, audio, &out_tx, &egui::Context::default()));
    Router { shared, tx, out, video, thread }
}

impl Router {
    fn send(&self, ev: StreamEvent) {
        self.tx.send(ev).unwrap();
    }
    fn control(&self, c: Control) {
        self.send(StreamEvent::Control(c));
    }
    #[track_caller]
    fn wait(&self, what: &str, cond: impl Fn(&Shared) -> bool) {
        wait(&self.shared, what, cond);
    }
    #[track_caller]
    fn ended(self) -> Arc<Mutex<Shared>> {
        let until = Instant::now() + Duration::from_secs(10);
        while !self.thread.is_finished() {
            assert!(Instant::now() < until, "the router should have stopped");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.thread.join().unwrap();
        self.shared
    }
}

fn video(keyframe: bool, discontinuity: bool, generation: u16, pts_us: u64) -> StreamEvent {
    StreamEvent::Video { keyframe, discontinuity, generation, pts_us, data: vec![0, 0, 0, 1, 0x65] }
}

/// A valid Opus packet: 20 ms of CELT at 48 kHz, stereo, with no coded
/// energy (it decodes to silence).
const OPUS: [u8; 3] = [0xfc, 0xff, 0xfe];

#[test]
fn the_router_puts_what_the_box_says_where_the_window_reads_it() {
    let r = router(None, 4);
    r.send(StreamEvent::Connecting { attempt: 1 });
    r.wait("connecting", |s| s.connection == "connecting…");
    r.send(StreamEvent::Connecting { attempt: 3 });
    r.wait("reconnecting", |s| s.connection == "reconnecting (attempt 3)…");
    r.send(StreamEvent::Connected {
        server_name: "Rack".into(),
        user: "ann".into(),
        version: "1.0.14".into(),
        role: "admin".into(),
        encrypted: false,
        tunnel: false,
    });
    r.wait("connected", |s| s.connected && s.connection == "Rack · ann" && s.conn.encrypted == Some(false) && s.conn.role == "admin");
    assert!(!r.shared.lock().unwrap().conn.tunnel);
    // Through the box's tunnel (D159): said in the status line and the details.
    r.send(StreamEvent::Connected {
        server_name: "Rack".into(),
        user: "ann".into(),
        version: "1.0.14".into(),
        role: "admin".into(),
        encrypted: true,
        tunnel: true,
    });
    r.wait("over the tunnel", |s| s.connection == "Rack · ann · over the internet" && s.conn.tunnel);
    r.send(StreamEvent::Tunnel(Some("kvm.example.com".into())));
    r.wait("the tunnel learned", |s| s.tunnel_learned == Some(Some("kvm.example.com".into())));
    r.send(StreamEvent::Connected {
        server_name: "Rack".into(),
        user: "ann".into(),
        version: "1.0.14".into(),
        role: "admin".into(),
        encrypted: false,
        tunnel: false,
    });
    r.wait("back on this network", |s| s.connection == "Rack · ann" && !s.conn.tunnel);
    r.control(Control::Status {
        input: InputState::Unstable,
        audio: AudioState::Paused,
        viewers: 3,
        level: 2,
        auto_quality: false,
        hint: Some("weak signal".into()),
    });
    r.wait("status", |s| s.viewers == 3 && s.level == Some(2) && !s.auto_quality && s.hint.as_deref() == Some("weak signal"));
    r.control(Control::KvmState {
        available: true,
        note: None,
        controller: Some("bob".into()),
        you: false,
        macros: vec!["m".into()],
        mode: "relative".into(),
    });
    r.wait("kvm", |s| s.kvm.as_ref().is_some_and(|k| k.controller.as_deref() == Some("bob") && k.mode == "relative"));
    r.control(Control::TuneOptions {
        quality: true,
        mouse: false,
        quality_auto: true,
        level: 1,
        levels: vec![],
        mouse_mode: "absolute".into(),
    });
    r.wait("tune", |s| s.tune.as_ref().is_some_and(|t| t.may_quality && !t.may_mouse && t.level == 1));
    r.control(Control::TuneResult { ok: false, message: "no".into() });
    r.wait("tune result", |s| s.tune_msg == Some((false, "no".into())));
    r.control(Control::PowerResult { ok: true, message: "Pressed".into() });
    r.wait("power", |s| s.power_msg.as_deref() == Some("Pressed"));
    r.control(Control::PowerResult { ok: false, message: "no GPIO".into() });
    r.wait("power failed", |s| s.power_msg.as_deref() == Some("Power: no GPIO"));
    for (typed, skipped, error, want) in [
        (5, "", None, "Typed 5 characters"),
        (4, "ä", None, "Typed 4 characters. The source's keyboard layout has no key for: ä"),
        (0, "", Some("not in control"), "Not typed: not in control"),
    ] {
        r.control(Control::KvmTyped { typed, skipped: skipped.into(), error: error.map(Into::into) });
        r.wait(want, |s| s.kvm_typed.as_deref() == Some(want));
    }
    r.control(Control::Config {
        video: Some(VideoConfig { codec: "avc1".into(), width: 640, height: 480, fps: 25, bitrate_kbps: 900, level: 0 }),
        audio: None,
    });
    r.wait("config", |s| s.video.as_ref().is_some_and(|v| v.width == 640));
    r.control(Control::Ping { t: 1 }); // nothing the window needs
    r.send(StreamEvent::Disconnected { reason: "timeout".into(), retry_in: Duration::from_secs(2) });
    r.wait("disconnected", |s| !s.connected && s.connection == "connection lost (timeout); retrying in 2 s");
    r.send(StreamEvent::Fatal("device removed".into()));
    let shared = r.ended();
    assert_eq!(shared.lock().unwrap().fatal.as_deref(), Some("device removed"), "a fatal error ends the router");
}

#[test]
fn a_changed_certificate_or_a_gone_decoder_ends_the_router() {
    let r = router(None, 4);
    r.send(StreamEvent::CertificateChanged { pinned: "aa".into(), presented: "bb".into(), tunnel: true });
    let shared = r.ended();
    assert_eq!(shared.lock().unwrap().cert_change, Some(("aa".into(), "bb".into(), true)));
    // The decoder thread is gone: the router stops too (the stream is still open).
    let shared = Mutex::new(Shared::default());
    let (tx, rx) = mpsc::unbounded_channel();
    let (out_tx, _out) = mpsc::unbounded_channel();
    let (mut vtx, vrx) = video_queue::with_limits(0, 1);
    drop(vrx);
    tx.send(video(true, false, 1, 0)).unwrap();
    route(rx, &shared, &mut vtx, None, &out_tx, &egui::Context::default());
}

#[test]
fn video_goes_to_the_decoder_and_a_full_decoder_skips_to_the_next_keyframe() {
    let mut r = router(None, 1);
    r.shared.lock().unwrap().shown = Some((1, Instant::now()));
    r.send(video(true, false, 1, 100));
    let VideoMsg::Au { keyframe, reset, pts_us, .. } = r.video.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(keyframe && !reset && pts_us == 100);
    // The decoder falls behind: the queue is full.
    r.send(video(true, false, 1, 200));
    r.send(video(false, false, 1, 300)); // queue full: skipped, wait for a keyframe
    r.send(video(false, false, 1, 400)); // still waiting
    r.wait("skips", |s| s.skipped == 2);
    let _ = r.video.recv_timeout(Duration::from_secs(5)).unwrap();
    // A new encoder generation restarts decoding and sync.
    r.shared.lock().unwrap().shown = Some((1, Instant::now()));
    r.send(video(true, false, 2, 500));
    let VideoMsg::Au { reset, pts_us, .. } = r.video.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(reset && pts_us == 500, "a new generation resets the decoder");
    r.wait("sync restarted", |s| s.shown.is_none());
    // Once a second the box hears how it goes.
    std::thread::sleep(Duration::from_millis(1050));
    r.send(video(false, true, 2, 600));
    let stats = loop {
        match r.out.try_recv() {
            Ok(c @ Control::ClientStats { .. }) => break c,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    assert!(matches!(stats, Control::ClientStats { dropped: 2, .. }), "{stats:?}");
    r.wait("rates", |s| s.fps > 0.0 && s.mbps > 0.0);
    let Router { tx, .. } = r;
    drop(tx);
}

/// The box starts each stream with many pictures at once: after a connection, and after a break
/// in the stream. After the start, few may wait.
#[test]
fn each_start_of_a_stream_goes_to_the_decoder_whole() {
    let connected = || StreamEvent::Connected {
        server_name: "Rack".into(),
        user: "ann".into(),
        version: "1.6.0".into(),
        role: "admin".into(),
        encrypted: true,
        tunnel: false,
    };
    let (vtx, video_rx) = video_queue::with_limits(6, 2);
    let r = router_with(None, vtx, video_rx);
    let take = |n: usize| {
        for i in 0..n {
            assert!(r.video.recv_timeout(Duration::from_secs(5)).is_ok(), "picture {i} of {n}");
        }
        assert!(r.video.try_recv().is_err(), "no more than {n}");
    };
    let put = |first: StreamEvent, skipped: u64| {
        r.send(first);
        for i in 1..8 {
            r.send(video(false, false, 1, i));
        }
        r.wait("the end of the start", |s| s.skipped == skipped);
    };
    r.send(connected());
    put(video(true, false, 1, 0), 2);
    take(6);
    // The same stream goes on: it is no start.
    put(video(true, false, 1, 10), 8);
    take(2);
    // A new connection. The box did not start its encoder again.
    r.send(connected());
    put(video(true, false, 1, 20), 10);
    take(6);
    // A break in the stream, such as a change to the light stream.
    put(video(true, true, 1, 30), 12);
    take(6);
    let Router { tx, .. } = r;
    drop(tx);
}

/// The box hears about the decoder after each sign-in, and again when it changes.
#[test]
fn the_box_is_told_which_decoder_is_in_use() {
    use crate::decode::{Claim, State};
    let mut r = router(None, 4);
    let connected = || StreamEvent::Connected {
        server_name: "Rack".into(),
        user: "ann".into(),
        version: "1.6.0".into(),
        role: "admin".into(),
        encrypted: true,
        tunnel: false,
    };
    let state = |hardware, width| {
        Some(State {
            id: if hardware { "vulkan" } else { "openh264" },
            hardware,
            claim: Claim { width, height: 2160, fps: 60 },
            full_claim: Claim { width: width.max(1920), height: 2160, fps: 60 },
            ..Default::default()
        })
    };
    r.shared.lock().unwrap().decoder = state(false, 1920);
    r.send(StreamEvent::Connecting { attempt: 1 });
    r.wait("connecting", |s| s.connection == "connecting…");
    assert!(r.out.try_recv().is_err(), "nothing before the sign-in");
    let told = |r: &mut Router, what: &str| {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match r.out.try_recv() {
                Ok(Control::DecoderInfo { decoder, hardware, width, .. }) => break (decoder, hardware, width),
                _ => assert!(Instant::now() < until, "{what}"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    r.send(connected());
    assert_eq!(told(&mut r, "after the sign-in"), ("openh264".into(), false, 1920));
    r.shared.lock().unwrap().decoder = state(true, 3840);
    r.send(video(true, false, 1, 0));
    assert_eq!(told(&mut r, "after a change"), ("vulkan".into(), true, 3840));
    r.send(video(false, false, 1, 100));
    r.send(StreamEvent::Connecting { attempt: 2 });
    r.wait("again", |s| s.connection.starts_with("reconnecting"));
    assert!(!std::iter::from_fn(|| r.out.try_recv().ok()).any(|c| matches!(c, Control::DecoderInfo { .. })), "once");
    r.send(connected());
    assert_eq!(told(&mut r, "after a new sign-in"), ("vulkan".into(), true, 3840));
    // A busy moment lowered the claim. The box of a new connection hears the full one, once.
    r.shared.lock().unwrap().decoder = state(false, 1280);
    r.send(video(false, false, 1, 200));
    assert_eq!(told(&mut r, "the lower claim"), ("openh264".into(), false, 1280));
    r.send(connected());
    assert_eq!(told(&mut r, "the full claim"), ("openh264".into(), false, 1920));
}

/// The details of this computer go to the box only while the person allows it (D259).
#[test]
fn the_box_gets_device_details_only_with_consent() {
    let mut r = router(None, 16);
    let connected = || StreamEvent::Connected {
        server_name: "Rack".into(),
        user: "ann".into(),
        version: "1.7.1".into(),
        role: "admin".into(),
        encrypted: true,
        tunnel: false,
    };
    let mut pts = 0;
    let mut told = |r: &mut Router| {
        pts += 1;
        r.send(video(true, false, 1, pts));
        r.send(StreamEvent::Connecting { attempt: 7 });
        r.wait("the router had the packet", |s| s.connection.contains("attempt 7"));
        r.shared.lock().unwrap().connection.clear();
        std::iter::from_fn(|| r.out.try_recv().ok())
            .filter_map(|c| match c {
                Control::ClientInfo { app, playing, .. } => Some((app, playing)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    {
        let mut s = r.shared.lock().unwrap();
        s.frame_seq = 1;
        s.decoder = Some(crate::decode::State { label: "OpenH264".into(), why: Some("no chip".into()), ..Default::default() });
    }
    r.send(connected());
    assert_eq!(told(&mut r), [(String::new(), String::new())], "a withdrawal from before, and no data");
    assert_eq!(told(&mut r), [], "once");
    r.shared.lock().unwrap().share_details = true;
    let first = told(&mut r);
    assert_eq!(first.len(), 1, "once: {first:?}");
    assert!(first[0].0.starts_with("TapKVM for computers "), "{first:?}");
    assert_eq!(first[0].1, "OpenH264. The graphics chip is not used: no chip");
    r.shared.lock().unwrap().share_details = false;
    assert_eq!(told(&mut r), [(String::new(), String::new())], "the box forgets it, once");
    assert_eq!(told(&mut r), []);
}

/// Each ten seconds, with the same consent, and never over the unencrypted link (D262).
#[test]
fn the_box_gets_a_stream_report_each_ten_seconds() {
    let run = |encrypted: bool| {
        let mut r = router(None, 16);
        let step = |r: &mut Router, pts: u64| {
            r.send(video(true, false, 1, pts));
            r.send(StreamEvent::Connecting { attempt: 7 });
            r.wait("the router had the packet", |s| s.connection.contains("attempt 7"));
            r.shared.lock().unwrap().connection.clear();
        };
        {
            let mut s = r.shared.lock().unwrap();
            (s.frame_seq, s.share_details) = (1, true);
            s.decode_ms = 6.5;
            s.decoder = Some(crate::decode::State { label: "OpenH264".into(), ..Default::default() });
        }
        r.send(StreamEvent::Connected {
            server_name: "Rack".into(),
            user: "ann".into(),
            version: "1.7.1".into(),
            role: "admin".into(),
            encrypted,
            tunnel: encrypted, // the internet way is encrypted too
        });
        (1..=4).for_each(|i| step(&mut r, i));
        r.shared.lock().unwrap().skipped = 2;
        std::thread::sleep(tapkvm_proto::report::EACH);
        step(&mut r, 5);
        let sent: Vec<Control> = std::iter::from_fn(|| r.out.try_recv().ok()).collect();
        let details = sent.iter().filter(|c| matches!(c, Control::ClientInfo { .. })).count();
        let reports = sent.iter().filter_map(|c| if let Control::StreamReport(r) = c { Some(*r) } else { None }).collect::<Vec<_>>();
        (details, reports)
    };
    std::thread::scope(|t| {
        let plain = t.spawn(|| run(false));
        let (details, reports) = run(true);
        assert_eq!((details, reports.len()), (1, 1));
        let r = reports[0];
        assert!(r.seconds >= 10.0 && r.received == 5 && r.dropped >= 2 && r.longest_gap_ms >= 9_900, "{r:?}");
        assert_eq!(r.decode_ms, 6.5);
        assert_eq!(plain.join().unwrap(), (0, vec![]), "the unencrypted link");
    });
}

/// The decoder thread hears of a new connection from the shared state.
#[test]
fn a_new_connection_opens_the_graphics_chip_again() {
    let opened = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = opened.clone();
    let open: crate::decode::Opener = Arc::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = smpsc::channel();
        tx.send(Err("no driver".into())).unwrap();
        rx
    });
    let shared = Arc::new(Mutex::new(Shared::default()));
    let mut tx = spawn_video_decoder(shared.clone(), egui::Context::default(), open, Arc::default());
    let key = h264_keyframe(320, 240);
    let mut n = 0;
    let mut play = || {
        n += 1;
        tx.try_send(VideoMsg::Au { keyframe: true, reset: true, pts_us: n, data: key.clone() }).unwrap();
        wait(&shared, "a frame", |s| s.frame.as_ref().is_some_and(|f| f.seq == n));
        opened.load(Ordering::Relaxed)
    };
    joined(&mut shared.lock().unwrap(), "first".into());
    assert_eq!((play(), play()), (1, 1));
    joined(&mut shared.lock().unwrap(), "second".into());
    assert_eq!((play(), play()), (2, 2), "one time for each connection");
}

fn playing_player() -> AudioPlayer {
    AudioPlayer { playing: true, ..AudioPlayer::silent() }
}

#[test]
fn sound_is_decoded_into_the_buffer_and_follows_the_picture() {
    let mut p = AudioPlayer::silent();
    p.push(&OPUS, 0, None);
    assert_eq!(p.jit.lock().unwrap().level(), 0, "no sound device: nothing is queued");
    let mut p = playing_player();
    p.push(&OPUS, 0, None);
    let queued = p.jit.lock().unwrap().level();
    assert!((950..=960).contains(&queued), "20 ms at 48 kHz: {queued}");
    assert!(p.stats.offset_ms.is_none(), "no picture to follow");
    p.push(b"not opus", 20_000, None);
    assert_eq!(p.jit.lock().unwrap().level(), queued, "a bad packet is dropped");
    // The picture is far behind the sound: the sound waits (silence first).
    p.push(&OPUS, 10_000_000, Some((1_000_000, Instant::now())));
    assert_eq!(p.stats.corrections, 1);
    assert!(p.stats.offset_ms.is_some_and(|o| o > 0), "audio early: {:?}", p.stats.offset_ms);
    // The picture is far ahead: queued sound is skipped.
    p.push(&OPUS, 10_020_000, Some((20_000_000, Instant::now())));
    assert_eq!(p.stats.corrections, 2);
    assert!(p.stats.offset_ms.is_some_and(|o| o < 0));
    // A picture shown long ago is not followed.
    p.push(&OPUS, 10_040_000, Some((10_040_000, Instant::now() - Duration::from_secs(5))));
    assert!(p.stats.offset_ms.is_none());
    assert!(p.stats.buffer_ms > 0 && p.stats.target_ms > 0);
    p.pause();
    assert_eq!((p.jit.lock().unwrap().level(), p.stats.buffer_ms), (0, 0));
    assert!(p.stats.offset_ms.is_none());
    // A device with another rate and one channel: resampled to it.
    let mut p = AudioPlayer {
        out_rate: 44_100,
        out_channels: 1,
        jit: Arc::new(Mutex::new(crate::audio_out::Jitter::new(44_100, 1))),
        ..playing_player()
    };
    p.push(&OPUS, 0, None);
    let n = p.jit.lock().unwrap().level();
    assert!((880..=884).contains(&n), "{n}");
}

#[test]
fn the_router_pauses_sound_on_trouble_and_restarts_it_with_a_new_encoder() {
    let r = router(Some(playing_player()), 4);
    r.send(StreamEvent::Audio { generation: 1, pts_us: 0, data: OPUS.to_vec() });
    r.send(StreamEvent::Audio { generation: 1, pts_us: 20_000, data: OPUS.to_vec() });
    r.send(StreamEvent::Audio { generation: 2, pts_us: 0, data: OPUS.to_vec() });
    r.control(Control::Status { input: InputState::Lost, audio: AudioState::Active, viewers: 1, level: 0, auto_quality: true, hint: None });
    r.send(StreamEvent::Disconnected { reason: "x".into(), retry_in: Duration::from_secs(1) });
    std::thread::sleep(Duration::from_millis(1050));
    r.send(StreamEvent::Audio { generation: 2, pts_us: 20_000, data: OPUS.to_vec() });
    r.wait("audio stats", |s| s.audio_stats.buffer_ms > 0);
    r.send(StreamEvent::Fatal("bye".into()));
    r.ended();
}

#[test]
fn the_sound_device_gets_the_buffer_at_the_volume() {
    let jit = Mutex::new(crate::audio_out::Jitter::new(48_000, 1));
    jit.lock().unwrap().push(&vec![0.5f32; 48_000]);
    let mut out = vec![0f32; 480];
    // The start fades in; after it the samples come at the gain.
    for _ in 0..2 {
        fill_f32(&jit, 0.25, &mut out);
    }
    assert!((out[479] - 0.125).abs() < 1e-4, "{}", out[479]);
    let mut tmp = vec![];
    let mut out16 = vec![0i16; 480];
    fill_i16(&jit, 4.0, &mut tmp, &mut out16);
    assert_eq!(out16[479], 32767, "clipped, not wrapped");
    assert_eq!(tmp.len(), 480);
}

/// A picture encoded with OpenH264, as the box would send it.
fn h264_keyframe(w: usize, h: usize) -> Vec<u8> {
    use openh264::formats::{RgbaSliceU8, YUVBuffer};
    let rgba = fixtures::test_card(w, h);
    let yuv = YUVBuffer::from_rgb_source(RgbaSliceU8::new(&rgba, (w, h)));
    let mut enc = openh264::encoder::Encoder::new().unwrap();
    enc.encode(&yuv).unwrap().to_vec()
}

/// The decoder thread, without a graphics chip.
fn video_decoder(shared: &Arc<Mutex<Shared>>) -> video_queue::Sender<VideoMsg> {
    spawn_video_decoder(shared.clone(), egui::Context::default(), crate::decode::opener(), Arc::default())
}

#[test]
fn the_decoder_thread_shows_frames_from_a_keyframe_and_recovers_from_errors() {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let mut tx = video_decoder(&shared);
    let key = h264_keyframe(320, 240);
    // Before a keyframe nothing can be decoded: skipped.
    tx.try_send(VideoMsg::Au { keyframe: false, reset: false, pts_us: 1, data: key.clone() }).unwrap();
    tx.try_send(VideoMsg::Au { keyframe: true, reset: false, pts_us: 2, data: key.clone() }).unwrap();
    wait(&shared, "a frame", |s| s.frame.is_some());
    {
        let s = shared.lock().unwrap();
        let f = s.frame.as_ref().unwrap();
        assert_eq!((f.w, f.h, f.rgba.len(), f.seq), (320, 240, 320 * 240 * 4, 1));
        assert_eq!(s.shown.map(|(p, _)| p), Some(2));
    }
    // Garbage: counted, and the next keyframe starts over.
    tx.try_send(VideoMsg::Au { keyframe: true, reset: false, pts_us: 3, data: vec![0, 0, 0, 1, 0x65, 0xff, 0x00, 0x13, 0x37] }).unwrap();
    tx.try_send(VideoMsg::Au { keyframe: true, reset: true, pts_us: 4, data: key }).unwrap();
    wait(&shared, "the next frame", |s| s.frame.as_ref().is_some_and(|f| f.seq >= 2));
    drop(tx);
}

/// The box sends all pictures since its last keyframe at once to a viewer that joins: one second
/// of them, so 60 at 60 a second. The decoder cannot show them all in that moment.
#[test]
fn the_pictures_since_the_last_keyframe_wait_for_the_decoder() {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let mut tx = video_decoder(&shared);
    let key = h264_keyframe(64, 48);
    {
        // The decoder needs this lock for each picture: it stands still.
        let _still = shared.lock().unwrap();
        for i in 0..60 {
            let sent = tx.try_send(VideoMsg::Au { keyframe: true, reset: false, pts_us: i, data: key.clone() });
            assert!(sent.is_ok(), "no room for picture {i} of the start");
        }
    }
    wait(&shared, "each picture", |s| s.frame_seq == 60);
}

async fn eventually_connected(shared: &Mutex<Shared>) {
    let until = Instant::now() + Duration::from_secs(20);
    while !shared.lock().unwrap().connected {
        assert!(Instant::now() < until, "no connection");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// A real box moves this viewer between its main and its light stream, and the whole client runs:
/// the connection, the router and the decoder thread, with each decoder of this computer. Each
/// picture shows, with the colours of the test picture. scripts/test-streams.sh starts the box:
/// `TAPKVM_TEST_BOX` is its address, the fingerprint, the token, and the size and the rate of the
/// main stream.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_box_moves_the_viewer_between_its_streams() {
    let Ok(text) = std::env::var("TAPKVM_TEST_BOX") else {
        eprintln!("skipped: TAPKVM_TEST_BOX names no box (scripts/test-streams.sh)");
        return;
    };
    let [address, fingerprint, token, width, height, fps] = text.split(' ').collect::<Vec<_>>().try_into().expect("six parts");
    let main = (width.parse::<usize>().unwrap(), height.parse::<usize>().unwrap());
    let fps: u32 = fps.parse().unwrap();
    // White, yellow, cyan, green, magenta, red and blue bars, from the left.
    let wrong = |f: &Frame| {
        (0..7usize).find_map(|i| {
            let at = f.h / 2 * f.w + (2 * i + 1) * f.w / 14;
            let got = &f.rgba[at * 4..][..3];
            let want = [[255, 255, 255], [255, 255, 0], [0, 255, 255], [0, 255, 0], [255, 0, 255], [255, 0, 0], [0, 0, 255]][i];
            (!got.iter().zip(want).all(|(a, b): (&u8, u8)| a.abs_diff(b) <= 8)).then(|| format!("bar {i} is {got:?}, not {want:?}"))
        })
    };
    for (path, open) in crate::decode::tests::paths().into_iter().filter(|(p, _)| !p.contains("stand-in")) {
        let (open, setting) = crate::decode::tests::in_background(&path, open);
        let server = ServerEntry { address: address.into(), fingerprint: fingerprint.into(), token: token.into(), ..Default::default() };
        let shared = Arc::new(Mutex::new(Shared::default()));
        let ctx = egui::Context::default();
        let mut vtx = spawn_video_decoder(shared.clone(), ctx.clone(), open, setting);
        let (tx, mut from_net) = mpsc::unbounded_channel();
        let (to_route, events) = mpsc::unbounded_channel();
        let (say, says) = mpsc::unbounded_channel();
        // What the client itself says stays here: the test decides which stream the box sends.
        let (own, mut ignored) = mpsc::unbounded_channel();
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let net = tokio::spawn(net::run_display(server, tokio::sync::watch::channel(false).1, tx, says, stopped));
        let came = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (count, s2) = (came.clone(), shared.clone());
        let relay = tokio::spawn(async move {
            while let Some(e) = from_net.recv().await {
                assert!(!matches!(e, StreamEvent::Disconnected { .. } | StreamEvent::Fatal(_)), "{e:?}");
                count.fetch_add(u64::from(matches!(e, StreamEvent::Video { .. })), Ordering::Relaxed);
                let _ = to_route.send(e);
            }
        });
        let router = std::thread::spawn(move || route(events, &s2, &mut vtx, None, &own, &ctx));
        let can = |(w, h): (usize, usize), fps| Control::DecoderInfo {
            decoder: "test".into(),
            hardware: true,
            width: w as u32,
            height: h as u32,
            fps,
        };
        eventually_connected(&shared).await;
        let (mut last, mut looked, mut sizes) = (0, 0, vec![]);
        for want in [main, (1280, 720), main, (1280, 720), main] {
            say.send(can(want, if want == main { fps } else { 30 })).unwrap();
            let (until, mut seen) = (Instant::now() + Duration::from_secs(60), 0);
            // Sixty different pictures of this size.
            while seen < 60 {
                assert!(Instant::now() < until, "{path}: no {want:?} after {sizes:?}, {:?}", shared.lock().unwrap().video);
                {
                    let s = shared.lock().unwrap();
                    if let Some(f) = s.frame.as_ref().filter(|f| f.seq != last) {
                        last = f.seq;
                        looked += 1;
                        if sizes.last() != Some(&(f.w, f.h)) {
                            sizes.push((f.w, f.h));
                        }
                        seen += u32::from((f.w, f.h) == want);
                        assert_eq!(wrong(f), None, "{path}, picture {last} of {}×{}", f.w, f.h);
                    }
                }
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
        }
        stop.send(true).unwrap();
        net.await.unwrap();
        relay.await.unwrap();
        while !router.is_finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let all = came.load(Ordering::Relaxed);
        wait(&shared, "the last pictures", |s| s.frame_seq + (s.decode_errors + s.skipped) >= all);
        let s = shared.lock().unwrap();
        let state = s.decoder.clone().unwrap();
        println!(
            "{path}: {all} pictures came, {} show, {looked} with their colours examined, sizes {sizes:?}, {}",
            s.frame_seq, state.label
        );
        assert_eq!((s.frame_seq, s.decode_errors, s.skipped), (all, 0, 0), "{path}: each picture shows, also those of the start");
        assert_eq!((state.hardware, s.hardware_failed), (path != "OpenH264", false), "{path}: {:?}", state.why);
        assert_eq!(sizes, [main, (1280, 720), main, (1280, 720), main], "{path}: nothing between the two streams");
        assert!(ignored.try_recv().is_ok(), "the client says what it can play");
    }
}

/// The access units of a test stream (each starts with an access unit delimiter).
fn access_units(stream: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..stream.len()).filter(|&i| stream[i..].starts_with(&[0, 0, 0, 1, 9])).chain([stream.len()]).collect();
    starts.windows(2).map(|w| &stream[w[0]..w[1]]).collect()
}

/// What the box sends goes into the recording with the times of the box, picture and sound (D227).
#[test]
fn the_router_records_the_stream() {
    let dir = fake::tmp("router-rec");
    let r = router(None, 64);
    r.shared.lock().unwrap().recorder = Some(Recorder::start(&dir, "x", "test", true).unwrap());
    let key = tapkvm_proto::samples::COLOURS[4].data.to_vec();
    let picture = |discontinuity, generation, ms: u64| StreamEvent::Video {
        keyframe: true,
        discontinuity,
        generation,
        pts_us: ms * 1000,
        data: key.clone(),
    };
    r.send(picture(false, 1, 50_000));
    r.send(StreamEvent::Audio { generation: 1, pts_us: 50_010_000, data: vec![0xfc, 0xff, 0xfe] });
    r.send(picture(false, 2, 50_100));
    wait(&r.shared, "the last picture", |s| s.recorder.as_ref().is_some_and(|r| r.counted() == (2, 1)));
    let saved = r.shared.lock().unwrap().recorder.take().unwrap().finish().unwrap();
    assert_eq!((saved.files, saved.frames, saved.audio_packets), (vec![dir.join("x.mkv")], 2, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The hardware encoder of an AMD PC sends High profile with picture order type 0. OpenH264
/// lost a buffer with each picture of it: after 4 pictures it failed until the next keyframe.
#[test]
fn a_stream_of_an_amd_encoder_plays_whole_and_without_a_delay() {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let mut tx = video_decoder(&shared);
    let aus = access_units(include_bytes!("fixtures/high-poc0-amd.h264"));
    assert_eq!(aus.len(), 20);
    for (i, au) in aus.iter().enumerate() {
        tx.try_send(VideoMsg::Au { keyframe: i == 0, reset: false, pts_us: i as u64, data: au.to_vec() }).unwrap();
        wait(&shared, "this picture, before the next one is sent", |s| s.shown.is_some_and(|(p, _)| p == i as u64));
    }
    assert_eq!(shared.lock().unwrap().decode_errors, 0);
}

#[test]
fn background_results_reach_the_window() {
    let (mut a, _rx) = fixtures::playing(true);
    // Install updates automatically off: the update is announced only (D170).
    a.cfg.app.install_updates = false;
    let send = |a: &TapKvmApp, r: AsyncResult| a.results_tx.send(r).unwrap();
    let server = || Box::new(fixtures::server("Rack DVR", "10.0.0.5:443"));
    send(&a, AsyncResult::Snapshot(Ok("/tmp/x.png".into())));
    a.poll_results();
    assert!(a.toast.as_ref().is_some_and(|(t, _)| t == "Snapshot saved: /tmp/x.png"));
    send(&a, AsyncResult::Snapshot(Err(anyhow::anyhow!("disk full"))));
    a.poll_results();
    assert!(a.toast.as_ref().is_some_and(|(t, _)| t == "Snapshot failed: disk full"));
    let info = crate::update::UpdateInfo {
        available: true,
        version: "9.9.9".into(),
        size: 1,
        sha256: String::new(),
        url: String::new(),
        fetching: false,
    };
    send(&a, AsyncResult::Update(server(), Ok(Some(info))));
    a.poll_results();
    assert_eq!(a.update_notice.as_deref(), Some("\"Rack DVR\" offers version 9.9.9 (signature not checked): Help → Install update"));
    // No newer version, and a failed check: said only when asked for.
    send(&a, AsyncResult::Update(server(), Ok(None)));
    send(&a, AsyncResult::Update(server(), Err(anyhow::anyhow!("offline"))));
    a.poll_results();
    assert!(a.dialog.is_none(), "the check after connecting stays quiet");
    a.update_asked = true;
    send(&a, AsyncResult::Update(server(), Ok(None)));
    a.poll_results();
    assert!(matches!(&a.dialog, Some(dialogs::Dialog::Message { title, .. }) if title == "No newer version"));
    a.update_asked = true;
    send(&a, AsyncResult::Update(server(), Err(anyhow::anyhow!("offline"))));
    a.poll_results();
    assert!(matches!(&a.dialog, Some(dialogs::Dialog::Message { title, text }) if title.contains("Could not check") && text == "offline"));
    let found =
        crate::discover::Found { name: "box".into(), address: "10.0.0.9:443".into(), fingerprint: String::new(), ..Default::default() };
    a.busy = true;
    send(&a, AsyncResult::Discovered(vec![found.clone()]));
    a.poll_results();
    assert_eq!(a.discovered, vec![found]);
    assert!(!a.busy);
    send(&a, AsyncResult::Probe("x".into(), Err(anyhow::anyhow!("refused"))));
    a.poll_results();
    assert_eq!(a.error.as_deref(), Some("cannot reach server: refused"));
    let info = net::ServerInfo { name: "box".into(), version: String::new(), fingerprint: "cd".repeat(32), tunnel: None };
    a.screen = Screen::Servers;
    send(&a, AsyncResult::Probe("10.0.0.9".into(), Ok(info)));
    a.poll_results();
    assert!(matches!(&a.screen, Screen::Trust { address, .. } if address == "10.0.0.9"));
    send(&a, AsyncResult::Login(a.login, Err(anyhow::anyhow!("wrong password"))));
    a.poll_results();
    assert_eq!(a.error.as_deref(), Some("wrong password"));
}

/// The settings file of these tests: shared with `ui_tests.rs`, one test at a time.
fn isolated() {
    super::ui_tests::lock_settings();
}

/// A box that signs in, streams, and has no update.
fn whole_box() -> Server {
    Server::start(|r| {
        if r.is("GET", "/api/info") {
            Reply::json(200, serde_json::json!({"name": "Desk box", "version": "1.0.14"}))
        } else if r.is("POST", "/api/login") {
            Reply::json(200, serde_json::json!({"token": "tok", "user": "ann", "role": "admin", "device_id": 1, "expires": 0}))
        } else if r.is("POST", "/api/pair") {
            Reply::json(400, serde_json::json!({"error": "bad code"}))
        } else if r.is("GET", "/api/client/update") {
            Reply::json(200, serde_json::json!({"available": false}))
        } else if r.is("GET", "/api/stream") {
            Reply::ws(|ws| {
                fake::greet(ws, "1.0.14");
                fake::until_closed(ws);
            })
        } else {
            Reply::json(404, serde_json::json!({}))
        }
    })
}

#[track_caller]
fn until(a: &mut TapKvmApp, what: &str, cond: impl Fn(&TapKvmApp) -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        a.poll_results();
        if cond(a) {
            return;
        }
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn adding_a_box_probes_signs_in_saves_and_plays() {
    isolated();
    let s = whole_box();
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    a.probe(s.addr.clone(), &ctx);
    assert!(a.busy);
    until(&mut a, "the certificate question", |a| matches!(a.screen, Screen::Trust { .. }));
    let Screen::Trust { address, info } = std::mem::replace(&mut a.screen, Screen::Servers) else { unreachable!() };
    assert_eq!((info.name.as_str(), info.fingerprint.as_str()), ("Desk box", s.fingerprint.as_str()));
    // A wrong pairing code: the box's answer.
    a.use_pairing = true;
    a.pair_code = "000000".into();
    a.sign_in(address.clone(), info.clone(), info.fingerprint.clone(), &ctx);
    until(&mut a, "the refusal", |a| a.error.is_some());
    assert_eq!(a.error.as_deref(), Some("bad code"));
    a.use_pairing = false;
    a.username = "ann".into();
    a.password = "pw".into();
    a.totp = "123456".into();
    a.sign_in(address, info, s.fingerprint.clone(), &ctx);
    until(&mut a, "signed in", |a| a.pending_connect.is_some());
    assert!(a.password.is_empty() && a.totp.is_empty(), "secrets are not kept");
    let saved = ClientConfig::load().unwrap();
    assert!(saved.servers.iter().any(|e| e.name == "Desk box" && e.token == "tok" && e.username == "ann"));
    a.take_pending(&ctx);
    assert!(matches!(a.screen, Screen::Player));
    wait(&a.shared, "connected", |s| s.connected);
    // Help → Check for a newer version, asked by hand: the box's answer is
    // shown (GitHub, asked when the box has none, is off here: no network).
    a.cfg.app.update_from_github = false;
    a.perform_now(actions::Action::CheckUpdate, &ctx);
    until(&mut a, "the update answer", |a| a.dialog.is_some());
    assert!(matches!(&a.dialog, Some(dialogs::Dialog::Message { title, .. }) if title == "No newer version"));
    a.stop_player();
}

#[test]
fn starting_up_connects_to_the_default_box_when_the_preferences_say_so() {
    isolated();
    let s = whole_box();
    let mut cfg = ClientConfig::default();
    cfg.signed_in(ServerEntry {
        name: "Desk box".into(),
        address: s.addr.clone(),
        fingerprint: s.fingerprint.clone(),
        token: "tok".into(),
        ..Default::default()
    });
    cfg.app.connect_on_start = false;
    cfg.save().unwrap();
    let ctx = egui::Context::default();
    let a = TapKvmApp::start(&ctx, None, None, Default::default());
    assert!(matches!(a.screen, Screen::Servers), "the list first");
    cfg.app.connect_on_start = true;
    cfg.app.ui_scale = 1.5;
    cfg.save().unwrap();
    let a = TapKvmApp::start(&ctx, None, None, Default::default());
    assert!(matches!(a.screen, Screen::Player));
    ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
    assert!((ctx.zoom_factor() - 1.5).abs() < 1e-3, "the preferences' look");
    wait(&a.shared, "connected", |s| s.connected);
    // Named on the command line: that one, whatever the preferences say.
    let other = ServerEntry { name: "Other".into(), address: "127.0.0.1:9".into(), ..Default::default() };
    let a = TapKvmApp::start(&ctx, Some(other), None, Default::default());
    assert_eq!(a.current.as_ref().map(|c| c.name.as_str()), Some("Other"));
}

#[test]
fn a_snapshot_is_saved_as_a_png_in_the_chosen_folder() {
    let (mut a, _rx) = fixtures::playing(true);
    let ctx = egui::Context::default();
    let dir = fake::tmp("snapshot");
    a.cfg.app.snapshot_dir = dir.display().to_string();
    assert_eq!(a.snapshot_dir(), dir);
    a.snapshot(&ctx);
    until(&mut a, "the snapshot", |a| a.toast.is_some());
    let (msg, _) = a.toast.clone().unwrap();
    assert!(msg.starts_with("Snapshot saved: "), "{msg}");
    let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    assert!(file.file_name().unwrap().to_string_lossy().starts_with("tapkvm-"));
    assert_eq!(&std::fs::read(&file).unwrap()[..8], b"\x89PNG\r\n\x1a\n");
    // No picture yet: said so.
    a.shared.lock().unwrap().frame = None;
    a.snapshot(&ctx);
    assert!(a.toast.as_ref().is_some_and(|(t, _)| t == "No picture to save yet"));
    // The default folder exists.
    a.cfg.app.snapshot_dir = "  ".into();
    assert_eq!(a.snapshot_dir(), default_snapshot_dir());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn volume_is_saved_app_wide_or_for_the_server_with_its_own() {
    isolated();
    let (mut a, _rx) = fixtures::playing(true);
    a.cfg.save().unwrap();
    a.save_audio_prefs(); // nothing changed: nothing written
    a.set_volume(0.333);
    assert!((a.audio_ctl.volume() - 0.33).abs() < 1e-6, "whole percents");
    a.toggle_mute();
    a.save_audio_prefs();
    let saved = ClientConfig::load().unwrap();
    assert!(saved.muted && (saved.volume - 0.33).abs() < 1e-6);
    assert!(a.audio_prefs_dirty.is_none());
}

#[test]
fn words_for_the_link_and_the_mouse() {
    assert_eq!(encryption_words(None), "not connected");
    assert_eq!(mouse_words("relative"), "relative mouse");
    assert_eq!(mouse_words("absolute"), "absolute mouse");
    assert_eq!(mouse_words(""), "mouse type unknown");
}

/// A tunnel hostname the box reports while connected is saved with that box, and
/// one it no longer reports is removed (D159).
#[test]
fn a_tunnel_the_box_reports_is_saved_with_it() {
    isolated();
    let (mut a, _rx) = fixtures::playing(true);
    let hp = a.current.as_ref().unwrap().host_port();
    a.shared.lock().unwrap().tunnel_learned = Some(Some("kvm.example.com".into()));
    a.keep_learned_tunnel();
    assert_eq!(a.current.as_ref().unwrap().tunnel.as_deref(), Some("kvm.example.com"));
    let saved = ClientConfig::load().unwrap();
    assert_eq!(saved.servers.iter().find(|s| s.host_port() == hp).unwrap().tunnel.as_deref(), Some("kvm.example.com"));
    assert!(saved.servers.iter().filter(|s| s.host_port() != hp).all(|s| s.tunnel.is_none()), "only that box");
    a.shared.lock().unwrap().tunnel_learned = Some(None);
    a.keep_learned_tunnel();
    assert!(ClientConfig::load().unwrap().servers.iter().all(|s| s.tunnel.is_none()));
}

/// 1.2.0 audit: Sign in again, Add by address and the Add of a found box probe a
/// box without its pin. A box saved here that now presents another certificate
/// goes to the red warning (D41), never to the first-contact question; with the
/// same certificate, the question is not asked again.
#[test]
fn a_saved_box_with_another_certificate_is_never_trusted_silently() {
    isolated();
    let s = whole_box();
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    let pinned_a = "aa".repeat(32);
    a.cfg.upsert(ServerEntry {
        name: "Desk box".into(),
        address: s.addr.clone(),
        fingerprint: pinned_a.clone(),
        username: "ann".into(),
        token: "old".into(),
        ..Default::default()
    });
    a.probe(s.addr.clone(), &ctx);
    until(&mut a, "the probe", |a| !a.busy);
    match &a.screen {
        Screen::CertChanged { server, presented, .. } => {
            assert_eq!(server.fingerprint, pinned_a, "the saved certificate is shown as the one accepted before");
            assert_eq!(*presented, s.fingerprint);
        }
        Screen::Trust { .. } => panic!("a changed certificate of a saved box went to the first-contact question"),
        _ => panic!("no warning for a changed certificate (error {:?})", a.error),
    }
    let saved = a.cfg.servers.iter().find(|e| e.address == s.addr).unwrap();
    assert_eq!(saved.fingerprint, pinned_a, "nothing changes before the user accepts");
    // The same certificate as saved: straight to the sign-in.
    a.screen = Screen::Servers;
    a.cfg.servers.iter_mut().find(|e| e.address == s.addr).unwrap().fingerprint = s.fingerprint.clone();
    a.probe(s.addr.clone(), &ctx);
    until(&mut a, "the probe", |a| !a.busy);
    assert!(matches!(&a.screen, Screen::Login { fingerprint, .. } if *fingerprint == s.fingerprint), "the saved certificate is accepted");
}

/// 1.2.0 audit: a settings file that does not read was taken as empty, and the
/// next save erased every saved box. It is now kept aside, and the window says so.
#[test]
fn a_settings_file_that_does_not_read_is_kept_and_said() {
    isolated();
    let file = crate::config::path();
    let dir = file.parent().unwrap().to_path_buf();
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        if e.file_name().to_string_lossy().starts_with("client.toml.bad-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let broken = "default = \"pi\"\n[[servers]]\nname = \"pi\"\naddress = 12 # not a string\n";
    std::fs::write(&file, broken).unwrap();
    let ctx = egui::Context::default();
    let mut a = TapKvmApp::start(&ctx, None, None, Default::default());
    assert!(a.error.as_deref().is_some_and(|e| e.contains("could not be read")), "said: {:?}", a.error);
    let kept: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("client.toml.bad-"))
        .map(|e| e.path())
        .collect();
    assert_eq!(kept.len(), 1, "one copy kept aside");
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), broken, "the broken file, as it was");
    // Saving now writes a new file; the copy stays.
    a.set_volume(0.5);
    a.save_audio_prefs();
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), broken);
    let _ = std::fs::remove_file(&kept[0]);
    let _ = std::fs::remove_file(&file);
}

/// Add by address takes the pairing link of a box (D176): it pairs with the
/// certificate of the link pinned, saves the box with the tunnel of the link and
/// connects. A broken link is said; nothing is probed.
#[test]
fn a_pairing_link_typed_in_add_by_address_pairs_and_saves_the_tunnel() {
    isolated();
    let s = Server::start(|r| {
        if r.is("GET", "/api/info") {
            Reply::json(200, serde_json::json!({"name": "Link box"}))
        } else if r.is("POST", "/api/pair") && r.json()["code"] == "654321" {
            Reply::json(200, serde_json::json!({"token": "tok", "user": "tv", "role": "viewer", "device_id": 3, "expires": 0}))
        } else {
            Reply::json(404, serde_json::json!({}))
        }
    });
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    a.add_by_address("tapkvm://pair?host=x&code=12".into(), &ctx);
    assert!(!a.busy && a.error.as_deref().is_some_and(|e| e.contains("6 digits")), "{:?}", a.error);
    let link = format!("tapkvm://pair?host={}&code=654321&fp={}&tunnel=kvm.example.com", s.addr, s.fingerprint);
    a.add_by_address(link, &ctx);
    assert!(a.busy, "pairing");
    until(&mut a, "paired", |a| a.pending_connect.is_some() || a.error.is_some());
    assert_eq!(a.error, None);
    let saved = ClientConfig::load().unwrap();
    let e = saved.servers.iter().find(|e| e.host_port() == crate::config::normalize_address(&s.addr)).expect("saved");
    assert_eq!((e.name.as_str(), e.token.as_str(), e.fingerprint.as_str()), ("Link box", "tok", s.fingerprint.as_str()));
    assert_eq!(e.tunnel.as_deref(), Some("kvm.example.com"));
    assert_eq!(s.log(), ["GET /api/info", "POST /api/pair"], "no first-contact question: the certificate of the link is pinned");
}

/// A box saved here with another certificate: the link does not change it, and
/// the code is not sent (only Accept new certificate changes a pin, D173).
#[test]
fn a_pairing_link_never_changes_the_certificate_of_a_saved_box() {
    isolated();
    let s = whole_box();
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    a.cfg.upsert(ServerEntry { name: "Desk box".into(), address: s.addr.clone(), fingerprint: "aa".repeat(32), ..Default::default() });
    a.add_by_address(format!("tapkvm://pair?host={}&code=654321&fp={}", s.addr, s.fingerprint), &ctx);
    assert!(!a.busy && a.error.as_deref().is_some_and(|e| e.contains("another certificate")), "{:?}", a.error);
    assert!(s.log().is_empty());
}

/// The internet address of a box, typed with no pairing link: never a first
/// contact through the tunnel. A saved tunnel is not probed; a hostname that
/// does not answer as a box gets the pairing-link hint.
#[test]
fn an_internet_address_typed_alone_points_to_the_pairing_link() {
    let send = |a: &TapKvmApp, r: AsyncResult| a.results_tx.send(r).unwrap();
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    a.cfg.upsert(ServerEntry {
        name: "Far box".into(),
        address: "10.9.9.9".into(),
        tunnel: Some("kvm.example.com".into()),
        ..Default::default()
    });
    a.add_by_address("kvm.example.com".into(), &ctx);
    assert!(!a.busy, "not probed");
    assert!(a.error.as_deref().is_some_and(|e| e.contains("pairing link")), "{:?}", a.error);
    a.error = None;
    send(&a, AsyncResult::Probe("far.example.com".into(), Err(anyhow::anyhow!("Not Found"))));
    a.poll_results();
    let e = a.error.clone().unwrap();
    assert!(e.starts_with("cannot reach server: Not Found") && e.contains("pairing link"), "{e}");
    send(&a, AsyncResult::Probe("10.0.0.9".into(), Err(anyhow::anyhow!("refused"))));
    a.poll_results();
    assert_eq!(a.error.as_deref(), Some("cannot reach server: refused"));
}

/// A box that offers its own program: nothing is downloaded from it by a check,
/// also one asked for, with automatic installs on. Help → Install update asks
/// first; the download starts with the button that names the box. (The announced
/// checksum is wrong, so the program of this test is never replaced.)
#[test]
fn a_box_program_is_downloaded_only_after_the_click_that_names_the_box() {
    isolated();
    let s = Server::start(|r| {
        if r.is("GET", "/api/client/update") {
            let url = format!("/api/client/download/{}", crate::update::platform_key().unwrap());
            Reply::json(200, serde_json::json!({"available": true, "version": "99.0.0", "size": 4, "sha256": "00".repeat(32), "url": url}))
        } else if r.path.starts_with("/api/client/download/") {
            Reply::Http(200, b"evil".to_vec())
        } else {
            Reply::json(404, serde_json::json!({}))
        }
    });
    let downloads = || s.log().iter().filter(|l| l.contains("/download/")).count();
    let ctx = egui::Context::default();
    let (mut a, _rx) = fixtures::playing(true);
    a.current = Some(ServerEntry { address: s.addr.clone(), fingerprint: s.fingerprint.clone(), ..a.current.clone().unwrap() });
    a.cfg.app.update_from_github = false; // no network
    a.install_kind = Some(crate::auto_update::InstallKind::InPlace);
    assert!(a.cfg.app.install_updates);
    for t in [crate::auto_update::Trigger::Connected, crate::auto_update::Trigger::Asked] {
        a.update_notice = None;
        a.start_check(t, &ctx);
        until(&mut a, "the answer of the box", |a| a.update_notice.is_some() || a.install_wanted.is_some());
        a.take_update_steps(&ctx);
        assert!(!a.installing && a.install_wanted.is_none(), "{t:?}: installed by itself");
        assert_eq!(downloads(), 0, "{t:?}");
    }
    a.perform_now(actions::Action::InstallUpdate, &ctx);
    assert!(!a.installing, "a question first");
    let Some(dialogs::Dialog::Confirm { then: dialogs::Pending::InstallFromBox(o), .. }) = a.dialog.take() else {
        panic!("no question that names the box")
    };
    assert_eq!(downloads(), 0);
    a.start_install(UpdateOffer::Box(Box::new(o.0), o.1), true, &ctx);
    until(&mut a, "the end of the install", |a| !a.installing);
    assert_eq!(downloads(), 1);
    assert!(matches!(&a.dialog, Some(dialogs::Dialog::Message { title, .. }) if title == "Update not installed"));
}

/// A first contact with a public address is refused with nothing sent; the message
/// points to the pairing link. A saved box is compared with its saved certificate,
/// wherever it is.
#[test]
fn a_typed_public_address_gets_the_pairing_link_not_the_trust_screen() {
    isolated();
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    let refused = tapkvm_reach::first_contact::Refused::Public("far.example.com".into());
    a.results_tx.send(AsyncResult::Probe("far.example.com".into(), Err(refused.clone().into()))).unwrap();
    a.poll_results();
    assert_eq!(a.error, Some(refused.to_string()), "the reason alone");
    // An address of the documentation range (RFC 5737): checked with no lookup.
    a.add_by_address("203.0.113.5".into(), &ctx);
    until(&mut a, "the answer", |a| !a.busy);
    assert!(matches!(a.screen, Screen::Servers));
    let e = a.error.clone().unwrap_or_default();
    assert!(e.contains("203.0.113.5") && e.contains("pairing link"), "{e}");
}

/// A settings file that could not be read is said before the window opened: the
/// window shows it.
#[test]
fn a_message_from_before_the_window_is_shown() {
    isolated();
    let _ = std::fs::remove_file(crate::config::path());
    let a = TapKvmApp::start(&egui::Context::default(), None, Some("The settings file could not be read".into()), Default::default());
    assert_eq!(a.error.as_deref(), Some("The settings file could not be read"));
}

/// The answer of a slow box that comes while a stream runs does not hide it.
#[test]
fn a_late_probe_leaves_the_stream_on_screen() {
    isolated();
    let (mut a, _rx) = fixtures::playing(true);
    let info = net::ServerInfo { name: "box".into(), version: String::new(), fingerprint: "cd".repeat(32), tunnel: None };
    a.busy = true;
    a.results_tx.send(AsyncResult::Probe("10.0.0.9".into(), Ok(info))).unwrap();
    a.poll_results();
    assert!(matches!(a.screen, Screen::Player));
    assert!(a.current.is_some() && !a.busy);
}

/// A sound device that is not ready at the start, or goes away, is opened again.
#[test]
fn the_sound_comes_back_with_the_device() {
    let ready = Arc::new(AtomicBool::new(false));
    let tries = Arc::new(AtomicU32::new(0));
    let lost: Arc<AtomicBool> = Arc::default();
    let mut p = AudioPlayer::silent();
    let (r2, t2, l2) = (ready.clone(), tries.clone(), lost.clone());
    p.open = Box::new(move |_| {
        t2.fetch_add(1, Ordering::Relaxed);
        r2.load(Ordering::Relaxed).then(|| gui_sys::Output {
            stream: None,
            rate: 44_100,
            channels: 1,
            jit: Arc::new(Mutex::new(crate::audio_out::Jitter::new(44_100, 1))),
            lost: l2.clone(),
        })
    });
    let tries = || tries.load(Ordering::Relaxed);
    p.push(&OPUS, 0, None);
    assert_eq!(tries(), 0, "not before its time");
    p.retry_at = Instant::now();
    p.push(&OPUS, 0, None);
    p.push(&OPUS, 0, None);
    assert_eq!((tries(), p.playing), (1, false), "one try, then a wait");
    ready.store(true, Ordering::Relaxed);
    p.retry_at = Instant::now();
    p.push(&OPUS, 0, None);
    assert!(p.playing && p.out_rate == 44_100 && p.out_channels == 1);
    assert!(p.jit.lock().unwrap().level() > 0, "the packet is queued for the new device");
    // The device goes away: silent, and open again when the time comes.
    lost.store(true, Ordering::Relaxed);
    p.push(&OPUS, 0, None);
    assert_eq!((tries(), p.playing, p.stats.buffer_ms), (2, false, 0));
    p.retry_at = Instant::now();
    p.push(&OPUS, 0, None);
    assert_eq!((tries(), p.playing), (3, true));
    // No device for a long time: the tries become rare (each one can write to the log).
    ready.store(false, Ordering::Relaxed);
    lost.store(true, Ordering::Relaxed);
    let mut waits = vec![];
    for _ in 0..7 {
        p.retry_at = Instant::now();
        p.push(&OPUS, 0, None);
        waits.push(p.retry_at.duration_since(Instant::now()).as_secs_f32().round() as u32);
    }
    assert_eq!(waits, [10, 20, 40, 80, 160, 300, 300]);
    // A device that opens starts again with the short wait.
    ready.store(true, Ordering::Relaxed);
    p.retry_at = Instant::now();
    p.push(&OPUS, 0, None);
    assert!(p.playing && p.retry_at <= Instant::now() + REOPEN_EVERY);
}

/// The decoder reuses the buffer of the picture it replaces, also when the size changes.
#[test]
fn pictures_of_different_sizes_are_whole_and_opaque() {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let mut tx = video_decoder(&shared);
    for (i, (w, h)) in [(320, 240), (160, 128), (640, 480)].into_iter().enumerate() {
        tx.try_send(VideoMsg::Au { keyframe: true, reset: true, pts_us: i as u64, data: h264_keyframe(w, h) }).unwrap();
        wait(&shared, "a frame", |s| s.frame.as_ref().is_some_and(|f| f.seq == i as u64 + 1));
        let s = shared.lock().unwrap();
        let f = s.frame.as_ref().unwrap();
        assert_eq!((f.w, f.h, f.rgba.len()), (w, h, w * h * 4));
        assert!(f.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255) && f.rgba.iter().any(|b| *b != 255));
        let size = [w, h];
        assert_eq!(
            egui::ColorImage::from_rgba_premultiplied(size, &f.rgba).pixels(),
            egui::ColorImage::from_rgba_unmultiplied(size, &f.rgba).pixels()
        );
    }
}

/// D192: a box found at a new address is saved there, with the addresses it reported. A dialog
/// that names the box by its address is not pulled away under the person who uses it.
#[test]
fn a_box_found_at_a_new_address_is_saved_there() {
    isolated();
    let s = whole_box();
    let old = fake::left_address();
    let (mut a, _rx) = fixtures::playing(true);
    // As the window does it: a frame of the player.
    let ctx = egui::Context::default();
    let draw = |a: &mut TapKvmApp| ctx.run_ui(egui::RawInput::default(), |ui| a.draw(ui)).textures_delta.clear();
    let entry = ServerEntry {
        name: "Moved box".into(),
        address: old.clone(),
        fingerprint: s.fingerprint.clone(),
        token: "t".into(),
        also: vec![s.addr.clone()],
        ..Default::default()
    };
    a.cfg.upsert(entry.clone());
    a.current = Some(entry.clone());
    a.shared.lock().unwrap().also_learned = Some(vec!["192.168.1.55:443".into()]);
    draw(&mut a);
    let saved = || ClientConfig::load().unwrap().servers.into_iter().find(|s| s.name == "Moved box").unwrap();
    assert_eq!((saved().address, saved().also), (old.clone(), vec!["192.168.1.55:443".to_string()]));
    let rt = tokio::runtime::Runtime::new().unwrap();
    assert_eq!(rt.block_on(net::reach(&entry)).0, s.addr);
    a.dialog = Some(dialogs::Dialog::Message { title: "t".into(), text: "t".into() });
    draw(&mut a);
    assert_eq!(saved().address, old, "a dialog is open");
    a.dialog = None;
    draw(&mut a);
    assert_eq!((saved().address, saved().was, saved().token), (s.addr.clone(), vec![old], "t".to_string()));
    assert_eq!(a.current.as_ref().unwrap().address, s.addr);
}

/// D198: after an update the window opens as it was: the same box or the list, and full
/// screen or not. A full-screen display stays one.
#[test]
fn a_restarted_window_opens_as_it_was() {
    isolated();
    let mut cfg = ClientConfig::default();
    cfg.signed_in(ServerEntry { name: "Desk box".into(), address: "127.0.0.1:9".into(), token: "tok".into(), ..Default::default() });
    cfg.app.connect_on_start = true;
    cfg.save().unwrap();
    let ctx = egui::Context::default();
    let as_it_was = |playing, fullscreen| super::Launch {
        resume: Some(super::Resume { size: None, pos: None, maximized: false, fullscreen, playing }),
        ..Default::default()
    };
    let a = TapKvmApp::start(&ctx, None, None, as_it_was(false, false));
    assert!(matches!(a.screen, Screen::Servers), "the list, whatever the preferences say");
    let server = cfg.servers[0].clone();
    let a = TapKvmApp::start(&ctx, Some(server.clone()), None, as_it_was(true, true));
    assert!(matches!(a.screen, Screen::Player) && a.fullscreen && !a.launch.display);
    let mut own = server.clone();
    own.profile.start_fullscreen = true;
    let a = TapKvmApp::start(&ctx, Some(own), None, as_it_was(true, false));
    assert!(!a.fullscreen, "left full screen before the restart");
    let a = TapKvmApp::start(&ctx, Some(server), None, super::Launch { display: true, ..Default::default() });
    assert!(a.fullscreen && a.launch.display);
}

/// D198: a display that a person took out of full screen is a normal window: the box hears it
/// by a new connection, and its restart then waits for this person.
#[test]
fn a_display_out_of_full_screen_connects_again_as_a_window() {
    isolated();
    let s = whole_box();
    let mut server = ServerEntry {
        name: "Desk box".into(),
        address: s.addr.clone(),
        fingerprint: s.fingerprint.clone(),
        token: "tok".into(),
        ..Default::default()
    };
    server.profile.allow_unencrypted_video = false;
    server.profile.take_control_on_connect = true;
    let ctx = egui::Context::default();
    let draw = |a: &mut TapKvmApp| ctx.run_ui(egui::RawInput::default(), |ui| a.draw(ui)).textures_delta.clear();
    let streams = || s.log().into_iter().filter(|l| l.contains("/api/stream")).collect::<Vec<_>>();
    let mut a = TapKvmApp::start(&ctx, Some(server), None, super::Launch { display: true, ..Default::default() });
    let joined = |a: &mut TapKvmApp, n: u64| {
        let until = Instant::now() + Duration::from_secs(15);
        while a.shared.lock().unwrap().joins < n {
            assert!(Instant::now() < until, "no connection {n}: {:?}", streams());
            draw(a);
            std::thread::sleep(Duration::from_millis(10));
        }
        draw(a);
    };
    let (display, window) = ("GET /api/stream?display=1", "GET /api/stream");
    joined(&mut a, 1);
    assert_eq!(streams(), [display]);
    // While the person controls the source, nothing breaks the connection. Control holds off a restart itself.
    let control = |a: &TapKvmApp, you| a.shared.lock().unwrap().kvm = Some(super::KvmView { available: true, you, ..Default::default() });
    control(&a, true);
    a.auto_took = true;
    a.set_fullscreen(false, &ctx);
    draw(&mut a);
    std::thread::sleep(Duration::from_millis(300));
    draw(&mut a);
    assert_eq!(streams(), [display]);
    control(&a, false);
    joined(&mut a, 2);
    assert_eq!(streams(), [display, window]);
    assert!(a.auto_took, "control that the person gave back is not taken again");
    a.set_fullscreen(true, &ctx);
    joined(&mut a, 3);
    assert_eq!(streams(), [display, window, display]);
}

/// D198: the box restarts after system updates. The countdown, its end by a person or by the
/// box, and a lost connection.
#[test]
fn the_router_keeps_the_notice_of_a_restart() {
    let r = router(None, 4);
    let notice = |seconds| Control::RestartNotice { seconds, reason: "System updates are installed.".into(), can_postpone: true };
    r.control(notice(None));
    r.control(notice(Some(300)));
    r.wait("the countdown", |s| s.restart.as_ref().is_some_and(|c| c.reason() == "System updates are installed."));
    assert!(!r.shared.lock().unwrap().restart_off, "nothing was called off before");
    r.control(notice(None));
    r.wait("called off", |s| s.restart.is_none() && s.restart_off);
    r.control(notice(Some(60)));
    r.wait("a new countdown", |s| s.restart.is_some() && !s.restart_off);
    r.send(StreamEvent::Disconnected { reason: "timeout".into(), retry_in: Duration::from_secs(1) });
    r.wait("the box restarts", |s| !s.connected && s.restart.is_none() && !s.restart_off);
}

/// Two windows on one settings file: what one saves, the other does not undo.
#[test]
fn a_second_window_brings_no_forgotten_box_back() {
    isolated();
    let ctx = egui::Context::default();
    let first = fixtures::listing();
    first.cfg.save().unwrap();
    let open = || TapKvmApp::build(ClientConfig::load().unwrap());
    let (mut a, mut b) = (open(), open());
    let lab = a.cfg.servers[1].clone();
    b.current = Some(lab.clone());
    a.forget(&lab.address, &ctx);
    a.perform_now(actions::Action::StatusBar, &ctx);
    // Every way in which the second window saves something.
    b.perform_now(actions::Action::Toolbar, &ctx);
    b.perform_now(actions::Action::Smooth, &ctx);
    b.shared.lock().unwrap().also_learned = Some(vec!["192.168.1.55:443".into()]);
    b.keep_new_addresses();
    b.shared.lock().unwrap().tunnel_learned = Some(Some("kvm.example.com".into()));
    b.keep_learned_tunnel();
    b.set_volume(0.5);
    b.save_audio_prefs();
    b.save_server(&lab.address, "Lab PC", Profile { audio: false, ..Default::default() }, ("Lab PC".into(), lab.profile.clone()));
    assert!(matches!(&b.dialog, Some(dialogs::Dialog::Server { error: Some(e), .. }) if e.contains("not on the list")));
    let now = ClientConfig::load().unwrap();
    assert_eq!(now.servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Rack DVR"]);
    assert!(!now.app.show_toolbar && !now.app.show_status_bar && now.volume == 0.5);
    // And the other way: a box that the first window adds stays.
    a.results_tx.send(AsyncResult::Login(a.login, Ok(fixtures::server("New box", "10.0.0.8:443")))).unwrap();
    a.poll_results();
    b.perform_now(actions::Action::Toolbar, &ctx);
    assert!(ClientConfig::load().unwrap().servers.iter().any(|s| s.name == "New box"));
    // One window saved the new address of a box; the other one still shows the old address.
    a.change_cfg(|c| c.relocate("10.0.0.8:443", "10.0.0.9:443"));
    b.forget("10.0.0.8:443", &ctx);
    assert!(ClientConfig::load().unwrap().servers.iter().all(|s| s.name != "New box"));
}

/// The person went back, forgot the box or opened another one while the box was slow: its
/// answer saves nothing and opens nothing, and the new sign-in is ended on the box.
#[test]
fn a_sign_in_that_was_left_changes_nothing() {
    isolated();
    let ctx = egui::Context::default();
    let s = Server::start(|r| {
        assert_eq!((r.path.as_str(), r.header("authorization")), ("/api/logout", Some("Bearer t2")));
        Reply::json(200, serde_json::json!({"ok": true}))
    });
    let mut a = fixtures::listing();
    let mut answer = fixtures::server("Desk box", &s.addr);
    (answer.fingerprint, answer.token) = (s.fingerprint.clone(), "t2".into());
    let late = |a: &mut TapKvmApp, no: u64| {
        a.busy = true; // another question runs
        a.results_tx.send(AsyncResult::Login(no, Ok(answer.clone()))).unwrap();
        a.poll_results();
        assert!(a.busy, "the answer is not for the question that runs");
        assert!(a.pending_connect.is_none() && a.cfg.servers.iter().all(|x| x.address != s.addr));
        assert!(a.toast.as_ref().is_some_and(|(t, _)| t.contains("list of devices")), "{:?}", a.toast);
    };
    let no = a.new_login(&s.addr);
    a.drop_login(); // Back
    assert!(!a.busy);
    late(&mut a, no);
    let no = a.new_login(&s.addr);
    a.forget("10.0.0.5:443", &ctx);
    assert_eq!(a.login, no, "another box");
    a.forget(&s.addr, &ctx);
    late(&mut a, no);
    // A stream that plays by now stays.
    let no = a.new_login(&s.addr);
    a.start_player(fixtures::server("Lab PC", &fake::left_address()), &ctx);
    late(&mut a, no);
    assert!(a.current.as_ref().is_some_and(|c| c.name == "Lab PC"));
    until(&mut a, "the sign-out", |_| s.log().len() == 3);
    a.stop_player();
}

/// Each stream has its own state: what the threads of the last one still write does not
/// change what the window shows for the next box.
#[test]
fn a_stream_that_was_left_does_not_disturb_the_next_one() {
    isolated();
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    a.start_player(fixtures::server("Off", &fake::left_address()), &ctx);
    let of_the_first = a.shared.clone();
    a.start_player(fixtures::server("Lab PC", &fake::left_address()), &ctx);
    of_the_first.lock().unwrap().cert_change = Some(("ab".into(), "cd".into(), false));
    assert!(a.shared.lock().unwrap().cert_change.is_none());
    let of_the_second = a.shared.clone();
    a.stop_player();
    of_the_second.lock().unwrap().connected = true;
    assert!(!a.shared.lock().unwrap().connected, "the list");
}

/// Forget ends what still uses the sign-in: the admin page in the browser, and one that is
/// about to open.
#[test]
fn a_forgotten_box_has_no_admin_page_any_more() {
    use super::admin_page::{PageAnswer, PageAsk};
    isolated();
    let ctx = egui::Context::default();
    let mut a = fixtures::listing();
    let (rack, lab) = (a.cfg.servers[0].clone(), a.cfg.servers[1].clone());
    a.admin_page = Some((rack.host_port(), super::ui_tests::some_page(&a)));
    a.forget(&lab.address, &ctx);
    assert!(a.admin_page.is_some(), "the page of another box");
    (a.page_box, a.page_opening) = (Some(rack.clone()), true);
    a.forget(&rack.address, &ctx);
    assert!(a.admin_page.is_none());
    let page = super::ui_tests::some_page(&a);
    a.admin_page_answer(rack.host_port(), PageAsk::Open, false, Ok(PageAnswer::Opened(page)));
    assert!(a.admin_page.is_none() && a.open_link.is_none() && !a.in_use());
}

/// The box to open is not saved: the list and the message, not the default box.
#[test]
fn a_box_that_is_not_saved_opens_the_list_with_the_reason() {
    isolated();
    let mut cfg = fixtures::listing().cfg;
    cfg.app.connect_on_start = true;
    cfg.save().unwrap();
    let a = TapKvmApp::start(&egui::Context::default(), None, Some("not on the list".into()), Default::default());
    assert!(matches!(a.screen, Screen::Servers) && a.current.is_none());
    assert_eq!(a.error.as_deref(), Some("not on the list"));
}
