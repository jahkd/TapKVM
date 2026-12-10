//! Audio supervisor (DECISIONS.md D1, D15).
//!
//! Audio is best-effort and never disturbs video:
//! * **No capture device** (I2S overlay/card missing) → `Unavailable` ("No audio").
//! * **Card present but no clock** (the I2S wires from the C790 are not
//!   connected, so ALSA never delivers data) → `Unavailable`; re-probed every
//!   5 s, so audio starts by itself as soon as the wires are attached.
//! * **Source sends no audio** (TC358743 `audio_present` = 0) → `Paused`.
//! * **Video input not locked** → packets are dropped and state is `Paused`
//!   (clients show "buffering" and pause audio with the frozen frame).
//! * Disabled by the admin → `Disabled`.

use crate::app::App;
use crate::ogg::{OggEvent, OggParser};
use crate::pipeline::{self, AudioSource, Backend};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tracing::{debug, info, warn};
use tapkvm_proto::{AudioConfig, AudioState, InputState};

struct Tracker {
    app: Arc<App>,
    last: Option<AudioState>,
}

impl Tracker {
    fn set(&mut self, state: AudioState, reason: Option<&str>) {
        if self.last == Some(state) {
            return;
        }
        match (self.last, state) {
            (_, AudioState::Active) => info!("audio started"),
            (Some(AudioState::Active), AudioState::Unavailable) => {
                warn!("audio lost: {}", reason.unwrap_or("capture stopped"))
            }
            (_, AudioState::Unavailable) => info!("audio unavailable: {}", reason.unwrap_or("no capture device")),
            (_, AudioState::Paused) => debug!("audio paused: {}", reason.unwrap_or("")),
            (_, AudioState::Disabled) => info!("audio disabled by admin"),
        }
        self.last = Some(state);
        if matches!(state, AudioState::Unavailable | AudioState::Disabled) {
            self.app.hub.set_audio_config(None);
        }
        self.app.audio.lock().unwrap().reason = reason.map(String::from);
        self.app.hub.update_status(|s| s.audio = state);
    }
}

fn resolve_source(app: &App, backend: Backend) -> Option<AudioSource> {
    if backend == Backend::Test {
        return Some(AudioSource::TestTone);
    }
    let dev = &app.cfg.audio.alsa_device;
    if dev != "auto" && !dev.is_empty() {
        return Some(AudioSource::Alsa(dev.clone()));
    }
    // HDMI receivers expose their audio as an ALSA card (C790: I2S "tc358743";
    // Rockchip: "hdmiin"); `find_hdmi_alsa_card` knows both names.
    if backend.uses_dv_timings() {
        return pipeline::find_hdmi_alsa_card().map(AudioSource::Alsa);
    }
    None
}

pub async fn run(app: Arc<App>) {
    // Wait for the video supervisor to settle the backend.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let backend = loop {
        let b = app.input.lock().unwrap().backend.clone();
        if let Some(b) = Backend::parse(&b) {
            break b;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let mut t = Tracker { app: app.clone(), last: None };
    let mut generation: u16 = 0;

    loop {
        if !app.audio_enabled() {
            t.set(AudioState::Disabled, None);
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }
        let Some(src) = resolve_source(&app, backend) else {
            t.set(AudioState::Unavailable, Some("no HDMI audio capture device (I2S overlay not loaded?)"));
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        if app.sim.audio_off() {
            t.set(AudioState::Unavailable, Some("simulated: I2S wires disconnected"));
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        if backend == Backend::Tc358743
            && let Some(0) = crate::v4l2::get_ctrl(&app.cfg.video.device, "audio_present").await
        {
            t.set(AudioState::Paused, Some("HDMI source is not sending audio"));
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }

        let args = pipeline::audio_args(&src, app.cfg.audio.bitrate);
        let line = pipeline::command_line(&app.cfg, &args);
        debug!("audio pipeline: {line}");
        {
            let mut a = app.audio.lock().unwrap();
            a.pipeline = line;
            a.source = Some(match &src {
                AudioSource::Alsa(d) => d.clone(),
                AudioSource::TestTone => "test tone".into(),
            });
        }
        let mut child = match pipeline::spawn(&app.cfg, &args) {
            Ok(c) => c,
            Err(e) => {
                t.set(AudioState::Unavailable, Some(&format!("cannot start audio pipeline: {e}")));
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        generation = generation.wrapping_add(1);
        let mut out = child.stdout.take().expect("piped");
        let mut parser = OggParser::new();
        let mut buf = vec![0u8; 16 * 1024];
        let started = Instant::now();
        let mut last_data: Option<Instant> = None;
        let mut check = tokio::time::interval(Duration::from_secs(2));

        let reason: Option<&str> = loop {
            tokio::select! {
                r = tokio::time::timeout(Duration::from_millis(500), out.read(&mut buf)) => {
                    match r {
                        Err(_) => {
                            let since = last_data.unwrap_or(started).elapsed();
                            if last_data.is_none() && since > Duration::from_secs(3) {
                                break Some("no audio clock from the HDMI receiver (are the I2S wires connected?)");
                            }
                            if last_data.is_some() && since > Duration::from_secs(2) {
                                break Some("audio data stopped");
                            }
                        }
                        Ok(Ok(0)) | Ok(Err(_)) => break Some("audio pipeline exited"),
                        Ok(Ok(n)) => {
                            last_data = Some(Instant::now());
                            for ev in parser.push(&buf[..n]) {
                                match ev {
                                    OggEvent::Head { channels, .. } => {
                                        app.audio.lock().unwrap().channels = Some(channels);
                                        app.hub.set_audio_config(Some(AudioConfig { codec: "opus".into(), sample_rate: 48_000, channels }));
                                    }
                                    OggEvent::Packet(p) => {
                                        if app.hub.status().input == InputState::Locked {
                                            app.hub.publish_audio(&p, generation);
                                            t.set(AudioState::Active, None);
                                        } else {
                                            t.set(AudioState::Paused, Some("video input not stable"));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                _ = check.tick() => {
                    if !app.audio_enabled() || app.sim.audio_off() {
                        break None;
                    }
                    if backend == Backend::Tc358743
                        && let Some(0) = crate::v4l2::get_ctrl(&app.cfg.video.device, "audio_present").await {
                            break None;
                        }
                }
            }
        };
        let _ = child.kill().await;
        if let Some(r) = reason {
            t.set(AudioState::Unavailable, Some(r));
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
}
