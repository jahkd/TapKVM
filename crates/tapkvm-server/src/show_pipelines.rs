//! `tapkvm-server pipeline`: the GStreamer commands of this machine.
//!
//! A server that runs says what it runs. Else the commands are calculated as the supervisor
//! does it (`input.rs`), from the config file and the saved settings.

use crate::config::Config;
use crate::control::{self, Ctl};
use crate::db::Db;
use crate::encoders::Encoders;
use crate::pipeline::{self, Backend, second};
use crate::quality::{self, SourceMode};
use crate::{audio, input, v4l2};
use serde_json::Value;
use std::fmt::Write;

/// `backend`: calculate for this one, also while the server runs. `light`: with the light
/// stream in each command where it helps.
pub async fn command(mut cfg: Config, backend: Option<String>, light: bool) -> anyhow::Result<()> {
    if backend.is_none() && !light {
        // A socket that does not answer: the server has another version, or it stops now.
        if let Ok(Some(status)) = control::send(&Ctl::Status, &control::socket_path()).await
            && let Some(text) = running(&status)
        {
            print!("{text}");
            return Ok(());
        }
    }
    if let Some(b) = backend {
        cfg.video.backend = b;
    }
    let (db, note) = saved_settings(&cfg);
    if let Some(n) = note {
        eprintln!("({n})");
    }
    let encoders = Encoders::real();
    encoders.load(&db);
    print!("{}", calculated(&cfg, &db, &encoders, light).await);
    Ok(())
}

/// The saved settings of the video in memory, and why they are not there. The file does
/// not change.
pub fn saved_settings(cfg: &Config) -> (Db, Option<String>) {
    let db = Db::open_in_memory().expect("a database in memory");
    let note = match crate::db::settings_in_file(&cfg.db_path()) {
        Ok(all) => {
            for (k, v) in
                all.iter().filter(|(k, _)| ["video.", "quality.", "audio.", "risk.video.", "hw."].iter().any(|p| k.starts_with(p)))
            {
                let _ = db.set_setting_quiet(k, v);
            }
            None
        }
        Err(e) => {
            Some(format!("the saved settings cannot be read, so this is for the config file alone. Run the command with sudo: {e:#}"))
        }
    };
    (db, note)
}

/// What the server runs, from its answer to `status`. `None`: it has not started the video.
pub fn running(status: &Value) -> Option<String> {
    let (i, stream) = (&status["input"], &status["stream"]);
    let command = i["pipeline"].as_str().filter(|p| !p.is_empty())?;
    let size = |v: &Value| {
        let n = |k: usize| v[k].as_u64().unwrap_or(0);
        format!("{}x{}@{} {} kbps", n(0), n(1), n(2), n(3))
    };
    let mut t = format!("# backend {}, encoder {}\n", i["backend"].as_str()?, i["encoder"].as_str()?);
    t +=
        if stream["input"] == "locked" { "# the server runs this now\n" } else { "# there is no picture now. This was the last command\n" };
    if let Some(d) = i["va_driver"].as_str() {
        let _ = writeln!(t, "# with {d}");
    }
    let _ = writeln!(t, "\n# level {}: {}", stream["level"], size(&i["output"]));
    if i["light"].is_array() {
        let _ = writeln!(t, "# light stream in the same command: {}", size(&i["light"]));
    }
    let _ = writeln!(t, "{command}");
    match status["audio"]["pipeline"].as_str().filter(|p| !p.is_empty()) {
        Some(a) => _ = writeln!(t, "\n# audio\n{a}"),
        None => _ = writeln!(t, "\n# audio: {}", status["audio"]["reason"].as_str().unwrap_or("not running")),
    }
    Some(t)
}

/// The commands for each level that the supervisor would start.
pub async fn calculated(cfg: &Config, db: &Db, encoders: &Encoders, with_light: bool) -> String {
    let b = pipeline::detect_backend(cfg).await;
    let chosen = encoders.choose(cfg).await;
    let e = chosen.encoder;
    let mut t = format!("# backend {}, encoder {}\n", b.as_str(), e.as_str());
    match &chosen.va_driver {
        Some(d) => _ = writeln!(t, "# with {}={d}", pipeline::VA_DRIVER_VAR),
        None if std::env::var_os(pipeline::VA_DRIVER_VAR).is_some() => _ = writeln!(t, "# without {}", pipeline::VA_DRIVER_VAR),
        None => {}
    }
    if let Some(why) = encoders.instead() {
        let _ = writeln!(t, "# {why}");
    }
    if pipeline::no_device(cfg, b) {
        let _ = writeln!(t, "# no capture device ({}): the server waits for one", cfg.video.device);
        return t;
    }
    let v = &cfg.video;
    let (profile, _) = input::profile_of(cfg, db);
    let limit = encoders.limit_of(b, &chosen);
    let cap = input::fps_cap_1080(b, e, profile);
    let (budget, pinned) = quality::settings(cfg, db);
    let room = quality::room_for_one(budget, quality::QualityConfig::default().headroom, pinned);
    let config = SourceMode { width: v.width, height: v.height, fps: v.fps };
    let (src, card) = if b == Backend::Uvc {
        let list = v4l2::read_card_list(&v.device).await.unwrap_or_default();
        let (plain, better) = input::card_modes(cfg, db, &list, &limit, cap, room);
        better.unwrap_or(plain)
    } else {
        let timings = if b.uses_dv_timings() { v4l2::query_dv_timings(&v.device).await.ok().flatten() } else { None };
        (timings.map_or(config, |t| SourceMode { width: t.width, height: t.height, fps: t.fps }), None)
    };
    let (pixel_format, colorimetry) = input::capture_formats(b, &v.device, card).await;
    let rates = input::max_mode(db).rates(&limit);
    let ladder = quality::board_ladder(src, cap, quality::board_limit_lifted(db), &rates);
    let light = second::light_of(&ladder);
    let pi_codec = v4l2::pi_codec();
    let test_overlay = b == Backend::Test && pipeline::element_exists(cfg, "timeoverlay").await;
    if let Some(n) = pinned {
        let _ = writeln!(t, "# the settings always use level {}", n.min(ladder.len() - 1));
    }
    let mode = input::second_mode(db);
    let (mut next_to, mut why) = (vec![], None);
    for (i, l) in ladder.iter().enumerate() {
        let helps = second::helps(*l, light);
        if helps {
            match encoders.second_room(&chosen, mode, *l, light) {
                Ok(()) => next_to.push(i.to_string()),
                Err(e) => why = why.or(Some(e)),
            }
        }
        let p = pipeline::VideoParams {
            backend: b,
            encoder: e,
            element: Some(chosen.element.clone()),
            va_rate: chosen.va_rate,
            va_baseline: chosen.va_baseline,
            device: v.device.clone(),
            src,
            level: *l,
            keyframe_interval_s: v.keyframe_interval_s,
            zero_copy: input::zero_copy(cfg, b, e, pi_codec),
            pixel_format,
            colorimetry,
            test_overlay,
            pi_codec,
            milli: card.and_then(|m| m.milli),
            light: (with_light && helps).then_some(light),
            pc: encoders.is_pc(),
        };
        let line = pipeline::command_line(cfg, &pipeline::video_args(&p));
        let _ = writeln!(t, "\n# level {i}: {}x{}@{} {} kbps\n{line}", l.width, l.height, l.fps, l.bitrate_kbps);
    }
    let _ = match (next_to.is_empty(), why) {
        (true, None) => writeln!(t, "\n# light stream: no, the main stream is small already"),
        (true, Some(_)) if mode == second::SecondStream::Off => writeln!(t, "\n# light stream: no, it is off in the settings"),
        (true, Some(why)) => writeln!(t, "\n# light stream: no, {why}"),
        (false, _) => writeln!(
            t,
            "\n# light stream: {}x{}@{} {} kbps, next to level {}, while a viewer needs it (--second-stream shows it)",
            light.width,
            light.height,
            light.fps,
            light.bitrate_kbps,
            next_to.join(", ")
        ),
    };
    let _ = match audio::resolve_source(cfg, b, &v.device) {
        _ if !db.setting_bool("audio.enabled", cfg.audio.enabled) => writeln!(t, "\n# audio: off in the settings"),
        Some(a) => writeln!(t, "\n# audio\n{}", pipeline::command_line(cfg, &pipeline::audio_args(&a, None, cfg.audio.bitrate))),
        None => writeln!(t, "\n# audio: no sound card of the capture device found"),
    };
    t
}
