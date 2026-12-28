//! `tapkvm-server pipeline` prints what the server runs: with its settings, its measured
//! speed and the mode of its capture card.

use super::*;
use crate::netd::nm::script::Script;
use crate::netd_tools::host;
use crate::show_pipelines::{calculated, running, saved_settings};

/// A rig with fake GStreamer programs that have each encoder.
fn rig(name: &str) -> (Config, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testtmp::dir(&format!("show-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("root/dev")).unwrap();
    let sys = dir.join("root/sys/class/video4linux/video0");
    std::fs::create_dir_all(&sys).unwrap();
    std::fs::write(sys.join("name"), "USB3.0 HD Video Capture\n").unwrap();
    std::fs::write(dir.join("root/dev/video0"), "").unwrap();
    for f in ["gst-launch-1.0", "gst-inspect-1.0"] {
        std::fs::write(dir.join(f), "#!/bin/sh\nexec true\n").unwrap();
        std::fs::set_permissions(dir.join(f), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.video.gst_launch = dir.join("gst-launch-1.0").to_string_lossy().into_owned();
    (cfg.video.backend, cfg.video.encoder) = ("test".into(), "nvenc".into());
    cfg.server.data_dir = dir.join("data");
    (cfg, dir)
}

/// The command of this level in the text.
fn command<'a>(text: &'a str, level: &str) -> &'a str {
    let mut l = text.lines().skip_while(|l| !l.starts_with(&format!("# level {level}:")));
    l.next().and_then(|_| l.next()).unwrap_or_else(|| panic!("no level {level}: {text}"))
}

/// The supervisor starts exactly the command that the text has for its level.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_printed_commands_are_the_ones_that_run() {
    let list = "[0]: 'MJPG' (Motion-JPEG, compressed)\n\tSize: Discrete 1920x1080\n\t\tInterval: Discrete 0.017s (60.000 fps)\n\t\tInterval: Discrete 0.033s (30.000 fps)\n\tSize: Discrete 1280x720\n\t\tInterval: Discrete 0.017s (60.000 fps)\n";
    let hd60 = "1920x1080@60 12000";
    for (name, backend, settings, speed, header, level) in [
        ("config", "test", &[][..], 500, "nvenc", "1920x1080@30 6000"),
        ("card", "uvc", &[], 500, "nvenc", hd60),
        ("unknown", "uvc", &[], 0, "nvenc", "1920x1080@30 6000"),
        ("max", "uvc", &[("video.max_mode", "1080p30")], 500, "nvenc", "1920x1080@30 6000"),
        ("chosen", "uvc", &[("video.card_mode", "1280x720@60")], 500, "nvenc", "1280x720@60 "),
        ("budget", "uvc", &[("quality.budget_kbps", "8000")], 500, "nvenc", "1920x1080@30 6000"),
        ("pinned", "uvc", &[("quality.auto", "0"), ("quality.pinned_level", "1")], 500, "nvenc", ""),
    ] {
        let (mut cfg, dir) = rig(&format!("same-{name}"));
        (cfg.video.backend, cfg.video.device) = (backend.into(), "/dev/video0".into());
        let (app, rx) = test_app_with(cfg.clone());
        app.encoders.pretend_speed(speed);
        for (k, v) in settings {
            app.db.set_setting(k, v).unwrap();
        }
        let fake = || host::Fake { root: dir.join("root"), runner: Script::new(&[("v4l2-ctl", Ok(list))]), pm: "", os: "" };
        let text = host::with(fake(), calculated(&cfg, &app.db, &app.encoders, false)).await;
        assert!(text.starts_with(&format!("# backend {backend}, encoder {header}\n")), "{name}: {text}");
        let index = if name == "pinned" { "1" } else { "0" };
        assert!(text.contains(&format!("# level {index}: {level}")), "{name}: {text}");
        assert_eq!(text.contains("# the settings always use level 1"), name == "pinned", "{text}");
        if name == "pinned" {
            // The server starts with level 0 and changes to this one while the video runs.
            continue;
        }
        let task = tokio::spawn(host::with(fake(), crate::input::run(app.clone(), rx)));
        eventually("a start", 20, || !app.input.lock().unwrap().pipeline.is_empty()).await;
        let real = app.input.lock().unwrap().pipeline.clone();
        assert_eq!(command(&text, index), real, "{name}");
        task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `video.encoder_mode` wins over the config file, and the light stream follows its setting.
#[tokio::test]
async fn the_text_follows_the_encoder_and_the_second_stream() {
    let (cfg, dir) = rig("light");
    let (app, _rx) = test_app_with(cfg.clone());
    let text = async |light| {
        app.encoders.load(&app.db);
        calculated(&cfg, &app.db, &app.encoders, light).await
    };
    app.db.set_setting("video.encoder_mode", "software").unwrap();
    let t = text(false).await;
    // The fake sends no picture, so this encoder does not work here.
    assert!(t.contains("\n# Software only is selected, but it does not work now."), "{t}");
    app.db.set_setting("video.encoder_mode", "auto").unwrap();
    app.encoders.select(crate::pipeline::Encoder::Nvenc.into());
    app.encoders.pretend_speed(500);
    app.db.delete_setting("video.encoder_mode").unwrap();
    let t = text(false).await;
    assert!(t.contains("\n# light stream: 1280x720@30 "), "{t}");
    assert!(t.contains("next to level 0") && !t.contains("fd=3"), "{t}");
    let both = text(true).await;
    assert!(command(&both, "0").contains("tee name=") && !command(&t, "0").contains("tee name="), "{both}");
    app.db.set_setting("video.second_stream", "off").unwrap();
    let t = text(false).await;
    assert!(t.contains("\n# light stream: no, it is off in the settings"), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The answer of a server that runs: its own command, not a new calculation.
#[tokio::test]
async fn a_server_that_runs_gives_its_own_command() {
    let (cfg, dir) = rig("live");
    let (app, _rx) = test_app_with(cfg);
    let ask = async || crate::control::execute(&app.db, Some(&app), crate::control::Ctl::Status).await.unwrap();
    assert_eq!(running(&ask().await), None, "it has not started the video yet");
    {
        let mut i = app.input.lock().unwrap();
        (i.backend, i.encoder, i.pipeline) = ("uvc".into(), "va".into(), "gst-launch-1.0 -q x".into());
        (i.output, i.light) = (Some((1920, 1080, 60, 12000)), Some((1280, 720, 30, 2000)));
        i.va_driver = Some("LIBVA_DRIVER_NAME=radeonsi".into());
        app.audio.lock().unwrap().pipeline = "gst-launch-1.0 -q alsasrc".into();
    }
    app.hub.update_status(|s| {
        s.input = tapkvm_proto::InputState::Locked;
        s.level = 0;
    });
    assert_eq!(
        running(&ask().await).unwrap(),
        "# backend uvc, encoder va\n# the server runs this now\n# with LIBVA_DRIVER_NAME=radeonsi\n\n# level 0: 1920x1080@60 12000 kbps\n# light stream in the same command: 1280x720@30 2000 kbps\ngst-launch-1.0 -q x\n\n# audio\ngst-launch-1.0 -q alsasrc\n"
    );
    app.hub.update_status(|s| s.input = tapkvm_proto::InputState::Lost);
    let t = running(&ask().await).unwrap();
    assert!(t.contains("\n# there is no picture now. This was the last command\n"), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The saved settings, without a change to the file. A file that cannot be read is said.
#[test]
fn the_saved_settings_are_only_read() {
    let (cfg, dir) = rig("saved");
    let (db, note) = saved_settings(&cfg);
    assert_eq!((db.setting("video.max_mode").unwrap(), note), (None, None), "no database yet");
    std::fs::create_dir_all(&cfg.server.data_dir).unwrap();
    let real = crate::db::Db::open(&cfg.db_path()).unwrap();
    real.set_setting("video.max_mode", "1080p60").unwrap();
    real.set_setting("metrics.token_hash", "secret").unwrap();
    real.flush().unwrap();
    drop(real);
    let before = std::fs::read(cfg.db_path()).unwrap();
    let (db, note) = saved_settings(&cfg);
    assert_eq!((db.setting("video.max_mode").unwrap().as_deref(), note), (Some("1080p60"), None));
    assert_eq!(db.setting("metrics.token_hash").unwrap(), None, "only what the video needs");
    assert_eq!(std::fs::read(cfg.db_path()).unwrap(), before);
    std::fs::write(cfg.db_path(), "damaged").unwrap();
    let _ = std::fs::remove_file(cfg.server.data_dir.join("tapkvm.db.prev"));
    let (_, note) = saved_settings(&cfg);
    assert!(note.unwrap().contains("the saved settings cannot be read"));
    let _ = std::fs::remove_dir_all(&dir);
}
