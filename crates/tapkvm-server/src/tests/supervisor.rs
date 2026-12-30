//! Input supervisor (`input.rs`) against a scripted fake `gst-launch-1.0`.
//!
//! The fake reads a `mode` file before every access unit:
//! * `stream`: emits H.264 access units (~30 fps) built below,
//! * `silent`: stays alive but sends nothing (a stalled capture),
//! * `die`: exits with status 3 (a crashed pipeline),
//! * `once`: the same, but the next start works.
//!
//! A pipeline with two streams writes the same pictures to the second one. The file `light`
//! changes that: `broken` (its encoder fails), `silent` (it sends nothing), `slow` (both
//! streams get too few pictures) or `ends` (it ends after 30 pictures).
//!
//! This exercises the real watchdog (unstable → lost), the recovery ladder,
//! quality-triggered restarts and admin-pinned levels: without GStreamer.

use super::*;
use crate::app::SupervisorCmd;
use std::path::{Path, PathBuf};
use tapkvm_proto::InputState;

fn nal(t: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, 0x60 | t];
    v.extend_from_slice(body);
    v
}

/// Write the fake gst-launch/gst-inspect and 30 access units into `dir`.
fn fake_gst(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir.join("au")).unwrap();
    for i in 0..30 {
        let mut au = nal(9, &[0xf0]); // AUD
        if i == 0 {
            au.extend(nal(7, &[0x64, 0x00, 0x28, 0xac])); // SPS: High, level 4.0
            au.extend(nal(8, &[0xee, 0x3c, 0x80])); // PPS
            au.extend(nal(5, &[0x88, 0x84, 0x00])); // IDR slice, first_mb = 0
        } else {
            au.extend(nal(1, &[0x9a, 0x01, i as u8])); // P slice, first_mb = 0
        }
        std::fs::write(dir.join("au").join(format!("{i:02}.bin")), au).unwrap();
    }
    std::fs::write(dir.join("mode"), "stream").unwrap();
    std::fs::write(dir.join("light"), "ok").unwrap();
    let launch = dir.join("gst-launch-1.0");
    std::fs::write(
        &launch,
        format!(
            "#!/bin/sh\n# fake gst-launch-1.0 for supervisor tests\nD='{}'\nW=0.033\ncase \"$*\" in\n  *name=light*) L=$(cat \"$D/light\") ;;\n  *framerate=60*) W=0.012 ;;\nesac\nif [ \"$L\" = broken ]; then\n  echo 'ERROR: from element /GstPipeline:pipeline0/GstX264Enc:light: Can not initialize the encoder.' >&2\n  exit 1\nfi\n[ -n \"$L\" ] && [ \"$L\" != slow ] && W=0.012\nwhile true; do\n  for f in \"$D\"/au/*.bin; do\n    case \"$L\" in ok|slow|ends) cat \"$f\" >&0 ;; esac\n    case \"$(cat \"$D/mode\")\" in\n      die) exit 3 ;;\n      once) echo stream > \"$D/mode\"; exit 3 ;;\n      silent) sleep 0.2; continue ;;\n    esac\n    cat \"$f\"\n    sleep $W\n  done\n  [ \"$L\" = ends ] && L=over && exec 0>&-\ndone\n",
            dir.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("gst-inspect-1.0"), "#!/bin/sh\nexit 1\n").unwrap();
    for f in ["gst-launch-1.0", "gst-inspect-1.0"] {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(f), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    launch
}

fn set_mode(dir: &Path, m: &str) {
    std::fs::write(dir.join("mode"), m).unwrap();
}

async fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out after {secs}s waiting for: {what}");
}

fn setup(name: &str, sim: crate::app::Simulation) -> (Arc<App>, tokio::sync::mpsc::Receiver<SupervisorCmd>, PathBuf) {
    let dir = crate::testtmp::dir(&format!("sup-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let launch = fake_gst(&dir);
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.video.backend = "test".into();
    cfg.video.encoder = "x264".into();
    cfg.video.gst_launch = launch.to_string_lossy().into_owned();
    cfg.server.data_dir = dir.join("data");
    let (mut app, rx) = test_app_with(cfg);
    Arc::get_mut(&mut app).unwrap().sim = sim;
    (app, rx, dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locks_detects_stall_recovers_and_resets_failures() {
    let (app, rx, dir) = setup("stall", Default::default());
    tokio::spawn(crate::input::run(app.clone(), rx));

    wait_for("input locked", 10, || app.hub.status().input == InputState::Locked).await;
    let vc = app.hub.video_config().expect("config published from SPS");
    assert_eq!(vc.codec, "avc1.640028");
    assert_eq!((vc.width, vc.height, vc.fps), (1920, 1080, 30));

    // Capture stalls: unstable after 0.7 s, then a recorded failure after 3 s.
    set_mode(&dir, "silent");
    wait_for("input unstable", 3, || app.hub.status().input == InputState::Unstable).await;
    wait_for("failure recorded", 6, || app.input.lock().unwrap().failures >= 1).await;
    assert_eq!(app.hub.status().input, InputState::Lost);
    let err = app.input.lock().unwrap().last_error.clone().unwrap_or_default();
    assert!(err.contains("stalled"), "{err}");

    // Capture comes back: locked again, failure counter reset, new generation.
    set_mode(&dir, "stream");
    wait_for("recovered", 15, || app.hub.status().input == InputState::Locked).await;
    wait_for("failures reset", 3, || app.input.lock().unwrap().failures == 0).await;
    let i = app.input.lock().unwrap().clone();
    assert!(i.generation >= 2 && i.restarts >= 2, "{i:?}");
    assert!(i.lost_since.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crashed_pipeline_is_restarted_with_its_error_recorded() {
    let (app, rx, dir) = setup("crash", Default::default());
    set_mode(&dir, "die");
    tokio::spawn(crate::input::run(app.clone(), rx));
    wait_for("failure recorded", 5, || app.input.lock().unwrap().failures >= 1).await;
    let err = app.input.lock().unwrap().last_error.clone().unwrap_or_default();
    assert!(err.contains("exited"), "{err}");
    set_mode(&dir, "stream");
    wait_for("recovered after crash", 15, || app.hub.status().input == InputState::Locked).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn viewers_joining_lower_quality_and_admin_pin_applies() {
    let (app, rx, dir) = setup("quality", Default::default());
    let sup = app.sup_tx.clone();
    tokio::spawn(crate::input::run(app.clone(), rx));
    wait_for("input locked", 10, || app.hub.status().input == InputState::Locked).await;
    assert_eq!(app.hub.status().level, 0);

    // 3 viewers × 6 Mbit/s > 16 Mbit/s × 0.85 budget -> immediate drop to level 1.
    let _v: Vec<_> = (0..3).map(|i| app.hub.register(format!("v{i}"), None, "d".into(), "linux".into(), "1.1.1.1".into())).collect();
    wait_for("quality level 1", 5, || app.hub.status().level == 1).await;
    wait_for("pipeline restarted at 4 Mbit/s", 10, || app.input.lock().unwrap().output.map(|o| o.3) == Some(4000)).await;

    // Admin pins level 3 (720p30, 2 Mbit/s).
    app.db.set_setting("quality.auto", "0").unwrap();
    app.db.set_setting("quality.pinned_level", "3").unwrap();
    sup.send(SupervisorCmd::ApplyQuality).await.unwrap();
    wait_for("pinned level 3", 10, || app.hub.status().level == 3 && !app.hub.status().auto_quality).await;
    wait_for("720p output", 10, || app.input.lock().unwrap().output.map(|o| (o.0, o.1)) == Some((1280, 720))).await;
    wait_for("config says 720p", 10, || app.hub.video_config().is_some_and(|v| v.height == 720)).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn simulated_signal_loss_marks_lost_then_recovers_without_failures() {
    let sim = crate::app::Simulation {
        input_drop: Some((Duration::from_secs(5), Duration::from_secs(2))),
        started: Some(Instant::now()),
        ..Default::default()
    };
    let (app, rx, dir) = setup("drop", sim);
    tokio::spawn(crate::input::run(app.clone(), rx));
    wait_for("locked", 10, || app.hub.status().input == InputState::Locked).await;
    wait_for("lost during simulated drop", 8, || app.hub.status().input == InputState::Lost).await;
    assert_eq!(app.input.lock().unwrap().failures, 0, "no signal is not a pipeline failure");
    wait_for("locked again", 10, || app.hub.status().input == InputState::Locked).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_no_picture_failures_produce_a_hint_that_clears_on_recovery() {
    let (app, rx, dir) = setup("hint", Default::default());
    let mut ctl = app.hub.subscribe_control();
    tokio::spawn(crate::input::run(app.clone(), rx));
    wait_for("locked", 10, || app.hub.status().input == InputState::Locked).await;
    assert!(app.hub.status().hint.is_none());
    set_mode(&dir, "silent");
    wait_for("hint after repeated no-picture failures", 25, || app.hub.status().hint.is_some()).await;
    let h = app.input.lock().unwrap().hint.clone().unwrap();
    assert!(h.contains("no frames"), "{h}");
    // Clients receive it in Status.hint.
    let mut seen = false;
    while let Ok(m) = ctl.try_recv() {
        if let tapkvm_proto::Control::Status { hint: Some(_), .. } = m {
            seen = true;
        }
    }
    assert!(seen, "status with hint broadcast to clients");
    set_mode(&dir, "stream");
    wait_for("recovered", 15, || app.hub.status().input == InputState::Locked).await;
    assert!(app.hub.status().hint.is_none(), "hint cleared once frames flow");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A PC with a fast encoder and a source of 1080p60.
fn setup_two(name: &str) -> (Arc<App>, tokio::sync::mpsc::Receiver<SupervisorCmd>, PathBuf) {
    let (app, rx, dir) = setup(name, Default::default());
    let mut cfg = app.cfg.clone();
    cfg.video.fps = 60;
    let (app, rx2) = test_app_with(cfg);
    drop(rx);
    app.encoders.pretend_speed(900);
    (app, rx2, dir)
}

/// A viewer that says at once what it can play.
fn watch(app: &App, name: &str, fps: u32) -> u64 {
    let wait = Some(Duration::from_secs(60));
    let h = app.hub.register_as(name.into(), None, name.into(), "test".into(), "10.0.0.1".into(), wait);
    app.hub.note_decoder(h.id, &crate::quality::Decoder::new("test", true, 1920, 1080, fps));
    h.id
}

fn main_fps(app: &App) -> Option<u32> {
    app.hub.video_config().map(|v| v.fps)
}

/// The light encoder starts when a viewer needs it. The main stream stays as it is. When
/// nobody follows the main stream any more, it becomes smaller instead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_light_stream_starts_when_somebody_needs_it() {
    let (app, rx, dir) = setup_two("two");
    // Room for one viewer of 1080p60 and two of the light stream. With the default budget, the
    // three get a smaller picture for the short time that they are there together.
    app.db.set_setting("quality.budget_kbps", "20000").unwrap();
    let light = app.hub.watch_light();
    let good = watch(&app, "pc", 60);
    tokio::spawn(crate::input::run(app.clone(), rx));
    wait_for("1080p60", 15, || app.hub.status().input == InputState::Locked && main_fps(&app) == Some(60)).await;
    let i = app.input.lock().unwrap().clone();
    assert!(!i.pipeline.contains("name=light") && i.light.is_none() && i.second_ready, "{i:?}");
    watch(&app, "tablet", 30);
    wait_for("the light stream", 5, || *light.borrow()).await;
    let i = app.input.lock().unwrap().clone();
    assert_eq!((i.restarts, i.light), (2, Some((1280, 720, 30, 2000))), "one restart");
    assert_eq!((main_fps(&app), app.quality.lock().unwrap().level()), (Some(60), 0));
    let (gop, _) = app.hub.subscribe_to(crate::viewer_stream::StreamId::Light);
    let c = gop.first().and_then(|m| m.config.clone()).expect("a keyframe with its configuration");
    assert_eq!((c.width, c.height, c.fps, c.codec.as_str()), (1280, 720, 30, "avc1.640028"));
    // It stays without a new start for the next one.
    watch(&app, "old", 30);
    // Longer than the supervisor waits between two looks at the viewers.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!((app.input.lock().unwrap().restarts, app.quality.lock().unwrap().level(), *light.borrow()), (2, 0, true));
    app.hub.unregister(good);
    wait_for("the old rule for those who are left", 20, || main_fps(&app) == Some(30)).await;
    assert!(!*light.borrow() && app.input.lock().unwrap().light.is_none());
    assert_eq!((app.input.lock().unwrap().restarts, app.quality.lock().unwrap().level()), (3, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A recording starts while nobody watches, so the box makes 1080p30. The first file begins
/// with the best level. There is no short file of the smaller picture before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_that_ends_the_rest_has_one_file() {
    let (app, rx, dir) = setup_two("rest-recording");
    app.quality.lock().unwrap().cfg.idle_after = Duration::from_secs(1);
    tokio::spawn(crate::input::run(app.clone(), rx));
    wait_for("the rest", 20, || app.hub.status().input == InputState::Locked && main_fps(&app) == Some(30)).await;
    // Like a test of the encoders: on a busy computer, the fake one is not "too slow" then.
    let _busy = app.encoders.try_start().unwrap();
    // In memory: a recording on a system disk that wears needs the consent of an admin.
    let files = crate::app::runtime_dir().join(format!("rest-recording-{}", std::process::id()));
    std::fs::create_dir_all(&files).unwrap();
    crate::recording::start(&app, files.clone(), None, 30).unwrap();
    let status = || app.recorder.status.lock().unwrap().clone();
    wait_for("the best level in a file", 20, || main_fps(&app) == Some(60) && status().bytes > 2000).await;
    let frames = || app.hub.frames.load(std::sync::atomic::Ordering::Relaxed);
    let from = frames();
    wait_for("some more pictures", 10, || frames() > from + 60).await;
    assert_eq!(status().files, 1, "{:?}", status());
    app.recorder.stop();
    wait_for("the end of the recording", 10, || !status().active).await;
    assert_eq!((crate::recording::list(&files).len(), status().last_error), (1, None));
    let _ = std::fs::remove_dir_all(&files);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The light stream ends when nobody watches any more, and when an admin sets it to Off.
/// The main stream stays, with one restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_light_stream_ends_when_it_is_of_no_use() {
    let (app, rx, dir) = setup_two("two-no-use");
    let light = app.hub.watch_light();
    let viewers = [watch(&app, "pc", 60), watch(&app, "tablet", 30)];
    tokio::spawn(crate::input::run(app.clone(), rx));
    let restarts = || app.input.lock().unwrap().restarts;
    let both = || *light.borrow() && main_fps(&app) == Some(60);
    let alone = || !*light.borrow() && app.input.lock().unwrap().light.is_none() && app.hub.status().input == InputState::Locked;
    wait_for("both streams", 15, both).await;
    // Like a test of the encoders: on a busy computer, the fake one is not "too slow" then.
    let _busy = app.encoders.try_start().unwrap();
    let n = restarts();
    for id in viewers {
        app.hub.unregister(id);
    }
    wait_for("the end of the light stream", 20, alone).await;
    assert_eq!((restarts(), main_fps(&app)), (n + 1, Some(60)));
    watch(&app, "pc", 60);
    let weak = watch(&app, "tablet", 30);
    wait_for("both again", 15, both).await;
    // Nobody is left who needs it, so the level for all is no reason for a new start.
    app.hub.unregister(weak);
    let n = restarts();
    app.db.set_setting("video.second_stream", "off").unwrap();
    app.sup_tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
    wait_for("off", 10, alone).await;
    assert_eq!((restarts(), main_fps(&app)), (n + 1, Some(60)), "the main stream stays");
    assert!(!app.input.lock().unwrap().pipeline.contains("name=light"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The whole program ends after both streams ran for some time. That says nothing about the
/// light stream, so both start again. The second time in a row, the light one waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_streams_come_back_after_one_crash() {
    let (app, rx, dir) = setup_two("two-crash");
    let light = app.hub.watch_light();
    watch(&app, "pc", 60);
    watch(&app, "tablet", 30);
    tokio::spawn(crate::input::run(app.clone(), rx));
    let restarts = || app.input.lock().unwrap().restarts;
    let pictures = || app.hub.light_frames.load(std::sync::atomic::Ordering::Relaxed);
    wait_for("both streams", 15, || *light.borrow() && main_fps(&app) == Some(60)).await;
    // Like a test of the encoders: on a busy computer, the fake one is not "too slow" then.
    let _busy = app.encoders.try_start().unwrap();
    let from = Instant::now();
    wait_for("a good time", 30, || from.elapsed() > Duration::from_secs(11) && pictures() > 100).await;
    let (n, p) = (restarts(), pictures());
    set_mode(&dir, "once");
    wait_for("the next start", 10, || restarts() == n + 1 && pictures() > p + 5).await;
    let i = app.input.lock().unwrap().clone();
    assert!(i.light.is_some() && i.second_note.is_none() && main_fps(&app) == Some(60), "{i:?}");
    set_mode(&dir, "once");
    wait_for("the main stream alone", 10, || main_fps(&app) == Some(30)).await;
    assert!(app.input.lock().unwrap().second_note.as_ref().is_some_and(|w| w.contains("exited")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Off, or an encoder with no room: one weak viewer decides for all, as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_second_stream_one_weak_viewer_decides() {
    for (name, setting, fps, note) in [("two-off", "off", 900, None), ("two-room", "auto", 100, Some("reserve"))] {
        let (app, rx, dir) = setup_two(name);
        app.encoders.pretend_speed(fps);
        app.db.set_setting("video.second_stream", setting).unwrap();
        watch(&app, "pc", 60);
        tokio::spawn(crate::input::run(app.clone(), rx));
        wait_for("1080p60", 15, || app.hub.status().input == InputState::Locked && main_fps(&app) == Some(60)).await;
        assert_eq!(app.input.lock().unwrap().second_note.as_deref().map(|n| note.is_some_and(|w| n.contains(w))), note.map(|_| true));
        watch(&app, "tablet", 30);
        wait_for("1080p30 for all", 5, || main_fps(&app) == Some(30)).await;
        assert!(!app.input.lock().unwrap().pipeline.contains("name=light"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The light encoder fails, sends nothing, or takes too much from the main stream: the main
/// stream goes on alone, with no failure of the input, and the page says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_light_stream_that_fails_does_not_stop_the_main_one() {
    let mut all = vec![];
    for (what, why) in
        [("broken", "Can not initialize the encoder"), ("silent", "no picture"), ("slow", "too slow for two"), ("ends", "no picture")]
    {
        all.push(async move {
            let (app, rx, dir) = setup_two(&format!("two-{what}"));
            std::fs::write(dir.join("light"), what).unwrap();
            watch(&app, "pc", 60);
            tokio::spawn(crate::input::run(app.clone(), rx));
            wait_for("1080p60", 15, || app.hub.status().input == InputState::Locked && main_fps(&app) == Some(60)).await;
            watch(&app, "tablet", 30);
            wait_for(what, 25, || app.input.lock().unwrap().second_note.as_ref().is_some_and(|n| n.contains(why))).await;
            // Alone again, with the old rule for the weak viewer.
            wait_for("the picture is back", 10, || app.hub.status().input == InputState::Locked && main_fps(&app) == Some(30)).await;
            let i = app.input.lock().unwrap().clone();
            assert!(i.failures == 0 && i.last_error.is_none() && i.light.is_none(), "{i:?}");
            assert!(!*app.hub.watch_light().borrow());
            // Not again at once.
            let n = i.restarts;
            app.sup_tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
            wait_for("a second of video", 5, || app.input.lock().unwrap().delivered_fps > 0.0).await;
            assert_eq!(app.input.lock().unwrap().restarts, n);
            let _ = std::fs::remove_dir_all(&dir);
        });
    }
    futures_util::future::join_all(all).await;
}
