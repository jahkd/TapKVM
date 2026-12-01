//! Input supervisor (`input.rs`) against a scripted fake `gst-launch-1.0`.
//!
//! The fake reads a `mode` file before every access unit:
//! * `stream` — emits H.264 access units (~30 fps) built below,
//! * `silent` — stays alive but sends nothing (a stalled capture),
//! * `die`    — exits with status 3 (a crashed pipeline).
//!
//! This exercises the real watchdog (unstable → lost), the recovery ladder,
//! quality-triggered restarts and admin-pinned levels — without GStreamer.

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
    let launch = dir.join("gst-launch-1.0");
    std::fs::write(
        &launch,
        format!(
            "#!/bin/sh\n# fake gst-launch-1.0 for supervisor tests\nD='{}'\nwhile true; do\n  for f in \"$D\"/au/*.bin; do\n    case \"$(cat \"$D/mode\")\" in\n      die) exit 3 ;;\n      silent) sleep 0.2; continue ;;\n    esac\n    cat \"$f\"\n    sleep 0.033\n  done\ndone\n",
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
    let dir = std::env::temp_dir().join(format!("tapkvm-sup-{name}-{}", std::process::id()));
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
