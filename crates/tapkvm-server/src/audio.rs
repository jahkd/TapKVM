//! Audio supervisor (DECISIONS.md D1, D15).
//!
//! Audio is best-effort and never disturbs video:
//! * **No capture device** (I2S overlay/card missing) → `Unavailable` ("No audio").
//! * **Card present but no clock** (the I2S wires from the C790 are not
//!   connected, so ALSA never delivers data) → `Unavailable`; tried again
//!   after 5 s, then less often, up to once a minute, so audio starts by
//!   itself after the wires are attached.
//! * **Source sends no audio** (TC358743 `audio_present` = 0) → `Paused`.
//! * **Video input not locked** → packets are dropped and state is `Paused`
//!   (clients show "buffering" and pause audio with the frozen frame).
//! * Disabled by the admin → `Disabled`.

use crate::app::App;
use crate::ogg::{OggEvent, OggParser};
use crate::pipeline::{self, AudioSource, Backend};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tapkvm_proto::{AudioConfig, AudioState, InputState};
use tokio::io::AsyncReadExt;
use tracing::{debug, info, warn};

/// An Opus packet of digital silence has 3 or 6 bytes, whatever the bit rate. Sound that is hard to
/// hear already has more than 300 at 96 kbit/s.
const SILENCE: usize = 8;
const EXITED: &str = "audio pipeline exited";
/// Silence for this long is worth a line on the dashboard.
const SILENT_AFTER: Duration = Duration::from_secs(5);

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

/// Where the sound comes from. `device`: the capture device in use now.
pub fn resolve_source(cfg: &crate::config::Config, backend: Backend, device: &str) -> Option<AudioSource> {
    if backend == Backend::Test {
        return Some(AudioSource::TestTone);
    }
    let dev = &cfg.audio.alsa_device;
    if dev != "auto" && !dev.is_empty() {
        return Some(AudioSource::Alsa(dev.clone()));
    }
    // HDMI receivers expose their audio as an ALSA card (C790: I2S "tc358743";
    // Rockchip: "hdmiin"); `find_hdmi_alsa_card` knows both names.
    if backend.uses_dv_timings() {
        return pipeline::find_hdmi_alsa_card().map(AudioSource::Alsa);
    }
    // D134: a USB grabber's own sound card (same USB device as the video).
    if backend == Backend::Uvc {
        return pipeline::usb_grabber_card(device).map(AudioSource::Alsa);
    }
    None
}

/// The samples a second that the source sends, where the capture card cannot know it: the I2S
/// input of a board takes the rate that it is told, and a wrong one loses sound or changes its
/// pitch (D251). `None`: the sound card knows its rate, or the receiver does not tell one.
async fn rate_of_source(backend: Backend, src: &AudioSource, device: &str) -> Option<u32> {
    let i2s = matches!(src, AudioSource::Alsa(card) if pipeline::is_receiver_card(card));
    if !backend.uses_dv_timings() || !i2s {
        return None;
    }
    let rate = crate::v4l2::get_ctrl(device, "audio_sampling_rate").await?;
    // The rates of HDMI.
    [32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000].into_iter().find(|r| i64::from(*r) == rate)
}

/// How long to wait after a run that ended, with `silent` runs in a row that
/// gave no data at all.
fn retry_after(silent: u32) -> Duration {
    Duration::from_secs((5 << silent.saturating_sub(1).min(4)).min(60))
}

/// Wait before the next start, at most [`retry_after`]. It ends early when sound
/// is turned off, and (true) when the picture comes back: a receiver gives no
/// sound without a source either. `lost`: there was no picture before the wait.
async fn wait_retry(app: &App, silent: u32, mut lost: bool) -> bool {
    let ended = Instant::now();
    while app.audio_enabled() && ended.elapsed() < retry_after(silent) {
        let now = app.hub.status().input == InputState::Lost;
        if lost && !now {
            return true;
        }
        lost = now;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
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
    // Runs in a row without any data (no I2S wires).
    let mut silent = 0u32;
    // A rate that the sound card did not take. It then runs as it does without a known rate.
    let mut refused: Option<u32> = None;

    loop {
        if !app.audio_enabled() {
            silent = 0;
            t.set(AudioState::Disabled, None);
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }
        let device = app.input.lock().unwrap().device.clone();
        let Some(src) = resolve_source(&app.cfg, backend, &device) else {
            if backend == Backend::Uvc && device.is_empty() {
                t.set(AudioState::Paused, Some("no capture card"));
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            let why = if backend == Backend::Uvc {
                "the capture card has no sound interface (set [audio] alsa_device to use another card)"
            } else {
                "no HDMI audio capture device (I2S overlay not loaded?)"
            };
            t.set(AudioState::Unavailable, Some(why));
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        if app.sim.audio_off() {
            t.set(AudioState::Unavailable, Some("simulated: I2S wires disconnected"));
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        if backend == Backend::Tc358743
            && let Some(0) = crate::v4l2::get_ctrl(&device, "audio_present").await
        {
            silent = 0;
            t.set(AudioState::Paused, Some("HDMI source is not sending audio"));
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }

        let known = rate_of_source(backend, &src, &device).await;
        let rate = known.filter(|r| refused != Some(*r));
        let args = pipeline::audio_args(&src, rate, app.cfg.audio.bitrate);
        let line = pipeline::command_line(&app.cfg, &args);
        debug!("audio pipeline: {line}");
        {
            let mut a = app.audio.lock().unwrap();
            (a.rate, a.silent) = (known, false);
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
        // Since when each packet is silent.
        let mut quiet: Option<Instant> = None;
        let no_picture = app.hub.status().input == InputState::Lost;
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
                        Ok(Ok(0)) | Ok(Err(_)) => break Some(EXITED),
                        // D211: the picture has another device now (or none), so this sound
                        // can be from a webcam. Not one packet of it goes out.
                        Ok(Ok(_)) if app.input.lock().unwrap().device != device => break None,
                        Ok(Ok(n)) => {
                            last_data = Some(Instant::now());
                            for ev in parser.push(&buf[..n]) {
                                match ev {
                                    OggEvent::Head { channels, .. } => {
                                        app.audio.lock().unwrap().channels = Some(channels);
                                        app.hub.set_audio_config(Some(AudioConfig { codec: "opus".into(), sample_rate: 48_000, channels }));
                                    }
                                    OggEvent::Packet(p) => {
                                        if p.len() > SILENCE {
                                            quiet = None;
                                        }
                                        let silent = p.len() <= SILENCE && quiet.get_or_insert_with(Instant::now).elapsed() >= SILENT_AFTER;
                                        let mut a = app.audio.lock().unwrap();
                                        if a.silent != silent {
                                            a.silent = silent;
                                        }
                                        drop(a);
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
                    if !app.audio_enabled() || app.sim.audio_off() || app.input.lock().unwrap().device != device {
                        break None;
                    }
                    if backend == Backend::Tc358743
                        && let Some(0) = crate::v4l2::get_ctrl(&device, "audio_present").await {
                            break None;
                        }
                    if let Some(now) = rate_of_source(backend, &src, &device).await
                        && known != Some(now) {
                            info!("the source sends sound with {now} samples a second now");
                            break None;
                        }
                }
            }
        };
        let _ = child.kill().await;
        if let Some(r) = reason {
            t.set(AudioState::Unavailable, Some(r));
            // Not for "no audio clock": there the wires are the cause, and the rate is right.
            if last_data.is_none() && r == EXITED {
                refused = rate;
            }
            silent = if last_data.is_some() { 0 } else { silent.saturating_add(1) };
            if wait_retry(&app, silent, no_picture).await {
                silent = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{test_app, test_app_with};

    /// What viewers are told about sound follows the tracker: the state, the
    /// reason shown on the dashboard, and no stale audio format once sound is gone.
    #[tokio::test]
    async fn state_changes_reach_viewers_and_the_dashboard() {
        let (app, _rx) = test_app();
        let mut t = Tracker { app: app.clone(), last: None };
        app.hub.set_audio_config(Some(AudioConfig { codec: "opus".into(), sample_rate: 48_000, channels: 2 }));
        t.set(AudioState::Active, None);
        assert_eq!(app.hub.status().audio, AudioState::Active);
        assert!(app.hub.audio_config().is_some(), "the format stays while sound plays");
        t.set(AudioState::Paused, Some("HDMI input lost"));
        assert_eq!(app.hub.status().audio, AudioState::Paused);
        assert_eq!(app.audio.lock().unwrap().reason.as_deref(), Some("HDMI input lost"));
        assert!(app.hub.audio_config().is_some(), "a pause keeps the format: sound resumes without a new handshake");
        t.set(AudioState::Unavailable, Some("capture card not found"));
        assert_eq!(app.hub.status().audio, AudioState::Unavailable);
        assert!(app.hub.audio_config().is_none(), "no stale format once sound is gone");
        assert_eq!(app.audio.lock().unwrap().reason.as_deref(), Some("capture card not found"));
        // The same state again changes nothing (no log spam, reason kept).
        t.set(AudioState::Unavailable, Some("something else"));
        assert_eq!(app.audio.lock().unwrap().reason.as_deref(), Some("capture card not found"));
        t.set(AudioState::Disabled, None);
        assert_eq!(app.hub.status().audio, AudioState::Disabled);
        assert_eq!(app.audio.lock().unwrap().reason, None);
    }

    /// Where sound comes from: the test tone for the test backend, the
    /// configured ALSA device when one is named, and nothing for a capture
    /// device that has no HDMI audio of its own (USB grabbers).
    #[test]
    fn audio_source_choice() {
        let (app, _rx) = test_app();
        assert!(matches!(resolve_source(&app.cfg, Backend::Test, &app.cfg.video.device), Some(AudioSource::TestTone)));
        assert!(
            resolve_source(&app.cfg, Backend::Uvc, &app.cfg.video.device).is_none(),
            "auto + a USB grabber without a sound interface: no sound source"
        );
        let mut cfg = crate::config::Config::default();
        cfg.network.netd_socket.clear();
        cfg.audio.alsa_device = "hw:1,0".into();
        let (app, _rx) = test_app_with(cfg);
        assert!(
            matches!(resolve_source(&app.cfg, Backend::Uvc, &app.cfg.video.device), Some(AudioSource::Alsa(d)) if d == "hw:1,0"),
            "a named device always wins"
        );
        assert!(matches!(resolve_source(&app.cfg, Backend::Tc358743, &app.cfg.video.device), Some(AudioSource::Alsa(d)) if d == "hw:1,0"));
    }

    fn page(header_type: u8, packet: &[u8]) -> Vec<u8> {
        let mut v = b"OggS".to_vec();
        v.extend([0, header_type]);
        v.extend([0u8; 20]);
        v.push(1);
        v.push(packet.len() as u8);
        v.extend_from_slice(packet);
        v
    }

    /// An app on the test backend whose `gst-launch-1.0` is `script` (with
    /// `$D` = its folder, holding `head.ogg`, `pkt.ogg` and `mode`).
    fn rig(name: &str, script: &str, sim: crate::app::Simulation) -> (Arc<App>, std::path::PathBuf) {
        let dir = crate::testtmp::dir(&format!("audio-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut head = b"OpusHead".to_vec();
        head.extend([1, 2, 0x38, 0x01]);
        head.extend(48000u32.to_le_bytes());
        head.extend([0, 0, 0]);
        let mut h = page(2, &head);
        h.extend(page(0, b"OpusTags\0\0\0\0"));
        std::fs::write(dir.join("head.ogg"), h).unwrap();
        std::fs::write(dir.join("pkt.ogg"), page(0, &[0xfc, 1, 2, 3])).unwrap();
        std::fs::write(dir.join("mode"), "stream").unwrap();
        let launch = dir.join("gst-launch-1.0");
        std::fs::write(&launch, format!("#!/bin/sh\nD='{}'\n{script}\n", dir.display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&launch, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cfg = crate::config::Config::default();
        cfg.network.netd_socket.clear();
        cfg.video.gst_launch = launch.to_string_lossy().into_owned();
        let (mut app, _rx) = test_app_with(cfg);
        Arc::get_mut(&mut app).unwrap().sim = sim;
        app.input.lock().unwrap().backend = "test".into();
        (app, dir)
    }

    const MODES: &str = "cat \"$D/head.ogg\"\nwhile true; do\n  case \"$(cat \"$D/mode\")\" in\n    exit) exit 0 ;;\n    silent) sleep 0.2 ;;\n    *) cat \"$D/pkt.ogg\"; sleep 0.05 ;;\n  esac\ndone";

    fn reason(app: &App) -> Option<String> {
        app.audio.lock().unwrap().reason.clone()
    }

    async fn until(what: &str, secs: u64, f: impl FnMut() -> bool) {
        crate::tests::eventually(what, secs, f).await;
    }

    /// D211: sound comes only from the capture device in use. A webcam that gets the
    /// old name of the card must not send the sound of the room.
    #[tokio::test]
    async fn sound_ends_with_the_capture_card_and_follows_it() {
        use crate::netd::nm::script::Script;
        let (app, dir) = rig("follow", MODES, Default::default());
        let root = dir.join("root");
        for (video, usb, card, id) in [("video0", "1-1", "card0", "Webcam"), ("video2", "1-2", "card1", "MS2109")] {
            let dev = root.join("devices").join(usb).join(format!("{usb}:1.0"));
            std::fs::create_dir_all(&dev).unwrap();
            for (class, node) in [("video4linux", video), ("sound", card)] {
                let c = root.join("sys/class").join(class).join(node);
                std::fs::create_dir_all(&c).unwrap();
                std::os::unix::fs::symlink(&dev, c.join("device")).unwrap();
                std::fs::write(c.join("id"), id).unwrap();
            }
        }
        {
            let mut i = app.input.lock().unwrap();
            (i.backend, i.device) = ("uvc".into(), "/dev/video0".into());
        }
        app.hub.update_status(|s| s.input = InputState::Locked);
        let fake = crate::netd_tools::host::Fake { root, runner: Script::new(&[]), pm: "", os: "" };
        let task = tokio::spawn(crate::netd_tools::host::with(fake, run(app.clone())));
        let source = |app: &App| app.audio.lock().unwrap().source.clone().unwrap_or_default();
        until("sound", 10, || app.hub.status().audio == AudioState::Active && source(&app).contains("Webcam")).await;
        app.input.lock().unwrap().device.clear();
        // At once: the check every 2 seconds is too late for a microphone.
        until("no sound without a card", 1, || reason(&app).as_deref() == Some("no capture card")).await;
        app.input.lock().unwrap().device = "/dev/video2".into();
        until("the sound of the card", 10, || app.hub.status().audio == AudioState::Active && source(&app).contains("MS2109")).await;
        task.abort();
    }

    /// Sound plays while the picture is locked, pauses while it isn't,
    /// stops with a reason when the data stops or the pipeline exits, and
    /// follows the admin's switch.
    #[tokio::test]
    async fn sound_follows_the_picture_the_pipeline_and_the_switch() {
        let (app, dir) = rig("life", MODES, Default::default());
        app.hub.update_status(|s| s.input = InputState::Locked);
        let task = tokio::spawn(run(app.clone()));
        until("sound plays", 10, || app.hub.status().audio == AudioState::Active).await;
        assert_eq!(app.hub.audio_config().map(|c| c.channels), Some(2));
        assert_eq!(app.audio.lock().unwrap().source.as_deref(), Some("test tone"));
        assert!(app.audio.lock().unwrap().pipeline.contains("gst-launch-1.0"));
        app.hub.update_status(|s| s.input = InputState::Unstable);
        until("paused with the picture", 5, || app.hub.status().audio == AudioState::Paused).await;
        assert_eq!(reason(&app).as_deref(), Some("video input not stable"));
        std::fs::write(dir.join("mode"), "silent").unwrap();
        until("the data stopped", 10, || reason(&app).as_deref() == Some("audio data stopped")).await;
        assert_eq!(app.hub.status().audio, AudioState::Unavailable);
        assert!(app.hub.audio_config().is_none());
        app.db.set_setting("audio.enabled", "0").unwrap();
        until("turned off", 15, || app.hub.status().audio == AudioState::Disabled).await;
        std::fs::write(dir.join("mode"), "exit").unwrap();
        app.db.set_setting("audio.enabled", "1").unwrap();
        until("the pipeline exited", 10, || reason(&app).as_deref() == Some("audio pipeline exited")).await;
        task.abort();
    }

    /// 1.7.1: a source with 32000 samples a second was recorded as 48000. A third of the sound was
    /// missing, and the rest was too high. A source can change its rate at any time.
    #[tokio::test]
    async fn sound_has_the_rate_of_the_source() {
        use crate::netd_tools::host::{script, with};
        let (mut app, dir) = rig("rate", MODES, Default::default());
        Arc::get_mut(&mut app).unwrap().cfg.audio.alsa_device = "hw:CARD=tc358743,DEV=0".into();
        {
            let mut i = app.input.lock().unwrap();
            (i.backend, i.device) = ("tc358743".into(), "/dev/video0".into());
        }
        app.hub.update_status(|s| s.input = InputState::Locked);
        let file = dir.join("rate-of-the-source");
        std::fs::write(&file, "32000").unwrap();
        let answer = file.clone();
        let s = script::Script::new()
            .on("v4l2-ctl -d /dev/video0 --get-ctrl=audio_present", Ok("audio_present: 1\n"))
            .on_fn("v4l2-ctl -d /dev/video0 --get-ctrl=audio_sampling_rate", move |_| {
                Ok(format!("audio_sampling_rate: {}\n", std::fs::read_to_string(&answer).unwrap()))
            });
        let (fake, ..) = script::machine("audio-rate-root", s);
        let task = tokio::spawn(with(fake, run(app.clone())));
        let line = |app: &App| app.audio.lock().unwrap().pipeline.clone();
        until("32000", 10, || {
            app.hub.status().audio == AudioState::Active && line(&app).contains("! audio/x-raw,rate=32000 ! audioconvert")
        })
        .await;
        assert_eq!(app.audio.lock().unwrap().rate, Some(32_000));
        assert!(line(&app).contains("rate=48000,channels=2 ! opusenc"), "Opus gets 48000: {}", line(&app));
        // A value that no source has, for a moment while the signal comes back: the sound goes on.
        std::fs::write(&file, "0").unwrap();
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert!(line(&app).contains("rate=32000 !"));
        std::fs::write(&file, "44100").unwrap();
        until("44100", 10, || app.hub.status().audio == AudioState::Active && line(&app).contains("rate=44100 !")).await;
        task.abort();
    }

    /// A board with its own HDMI input tells the rate too. When its sound card does not take it,
    /// the sound runs without it, as before 1.7.1, and a new rate gets a new try.
    #[tokio::test]
    async fn a_rate_that_the_sound_card_refuses_does_not_cost_the_sound() {
        use crate::netd_tools::host::{script, with};
        let refuse = format!("case \"$*\" in *rate=44100*) exit 1 ;; esac\n{MODES}");
        let (mut app, dir) = rig("refused", &refuse, Default::default());
        Arc::get_mut(&mut app).unwrap().cfg.audio.alsa_device = "hw:CARD=rockchiphdmiin,DEV=0".into();
        {
            let mut i = app.input.lock().unwrap();
            (i.backend, i.device) = ("hdmirx".into(), "/dev/video0".into());
        }
        app.hub.update_status(|s| s.input = InputState::Locked);
        let file = dir.join("rate-of-the-source");
        std::fs::write(&file, "44100").unwrap();
        let answer = file.clone();
        let s = script::Script::new().on_fn("v4l2-ctl -d /dev/video0 --get-ctrl=audio_sampling_rate", move |_| {
            Ok(format!("audio_sampling_rate: {}\n", std::fs::read_to_string(&answer).unwrap()))
        });
        let (fake, ..) = script::machine("audio-refused-root", s);
        let task = tokio::spawn(with(fake, run(app.clone())));
        let line = |app: &App| app.audio.lock().unwrap().pipeline.clone();
        until("sound without the rate", 15, || app.hub.status().audio == AudioState::Active).await;
        assert!(!line(&app).contains("rate=44100"), "{}", line(&app));
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(app.hub.status().audio, AudioState::Active, "it stays");
        std::fs::write(&file, "32000").unwrap();
        until("the new rate", 10, || app.hub.status().audio == AudioState::Active && line(&app).contains("rate=32000 !")).await;
        task.abort();
    }

    /// The DVR of a user sent sound without any sound in it: "Active" told nobody why it is quiet.
    #[tokio::test]
    async fn silence_is_told_from_sound() {
        let script = MODES.replace("silent) sleep 0.2", "silence) cat \"$D/quiet.ogg\"; sleep 0.05");
        let (app, dir) = rig("silence", &script, Default::default());
        std::fs::write(dir.join("pkt.ogg"), page(0, &[0xfc; 200])).unwrap();
        std::fs::write(dir.join("quiet.ogg"), page(0, &[0xfc, 0xff, 0xfe, 0, 0, 0])).unwrap();
        app.hub.update_status(|s| s.input = InputState::Locked);
        let task = tokio::spawn(run(app.clone()));
        until("sound plays", 10, || app.hub.status().audio == AudioState::Active).await;
        std::fs::write(dir.join("mode"), "silence").unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(!app.audio.lock().unwrap().silent, "a pause in the sound");
        until("silence", 6, || app.audio.lock().unwrap().silent).await;
        assert_eq!(app.hub.status().audio, AudioState::Active, "the sound still runs");
        std::fs::write(dir.join("mode"), "stream").unwrap();
        until("sound again", 2, || !app.audio.lock().unwrap().silent).await;
        task.abort();
    }

    /// Turned off while playing: the pipeline stops at the next check.
    #[tokio::test]
    async fn turning_sound_off_stops_a_playing_pipeline() {
        let (app, _dir) = rig("off", MODES, Default::default());
        app.hub.update_status(|s| s.input = InputState::Locked);
        let task = tokio::spawn(run(app.clone()));
        until("sound plays", 10, || app.hub.status().audio == AudioState::Active).await;
        app.db.set_setting("audio.enabled", "0").unwrap();
        until("turned off", 10, || app.hub.status().audio == AudioState::Disabled).await;
        task.abort();
    }

    /// Without the I2S wires no start can work: the starts get rarer, up to
    /// one a minute.
    #[test]
    fn silent_runs_back_off_to_a_minute() {
        let s: Vec<u64> = (0..8).map(|n| retry_after(n).as_secs()).collect();
        assert_eq!(s, [5, 5, 10, 20, 40, 60, 60, 60], "no silent run, then one, two, ...");
        assert_eq!(retry_after(u32::MAX).as_secs(), 60);
    }

    /// The long wait is for missing wires only: it ends when the source is back
    /// and when sound is turned off.
    #[tokio::test]
    async fn the_long_wait_ends_when_the_picture_returns_or_sound_is_off() {
        let (app, _rx) = test_app();
        let set = |i| app.hub.update_status(|s| s.input = i);
        let soon = Duration::from_secs(8);
        set(InputState::Lost);
        let back = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            set(InputState::Locked);
        };
        let (r, ()) = tokio::join!(tokio::time::timeout(soon, wait_retry(&app, 9, false)), back);
        assert_eq!(r, Ok(true), "the source is back");
        assert_eq!(tokio::time::timeout(soon, wait_retry(&app, 9, true)).await, Ok(true), "back during the run before");
        // A steady picture without wires waits, also through short gaps.
        set(InputState::Unstable);
        let locked = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            set(InputState::Locked);
        };
        let (r, ()) = tokio::join!(tokio::time::timeout(Duration::from_millis(2500), wait_retry(&app, 9, false)), locked);
        assert!(r.is_err(), "still waiting");
        let off = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            app.db.set_setting("audio.enabled", "0").unwrap();
        };
        let (r, ()) = tokio::join!(tokio::time::timeout(soon, wait_retry(&app, 9, false)), off);
        assert_eq!(r, Ok(false), "turned off");
    }

    /// A card that never delivers data has no clock (the I2S wires).
    #[tokio::test]
    async fn no_data_at_all_means_no_audio_clock() {
        let (app, _dir) = rig("noclock", "exec sleep 30", Default::default());
        let task = tokio::spawn(run(app.clone()));
        until("no clock", 10, || reason(&app).as_deref().is_some_and(|r| r.starts_with("no audio clock"))).await;
        assert_eq!(app.hub.status().audio, AudioState::Unavailable);
        task.abort();
    }

    /// Reasons that never start a pipeline: simulated unplugged wires, no
    /// program, no sound card for this kind of capture device.
    #[tokio::test]
    async fn reasons_before_any_pipeline() {
        let sim = crate::app::Simulation {
            audio_toggle: Some(Duration::from_secs(1000)),
            started: Some(Instant::now() - Duration::from_secs(1500)),
            ..Default::default()
        };
        let (app, _dir) = rig("sim", MODES, sim);
        let task = tokio::spawn(run(app.clone()));
        until("simulated", 10, || reason(&app).as_deref() == Some("simulated: I2S wires disconnected")).await;
        task.abort();

        let (app, _dir) = rig("nogst", MODES, Default::default());
        let mut cfg = app.cfg.clone();
        cfg.video.gst_launch = "/nonexistent/gst-launch-1.0".into();
        let (app, _rx) = test_app_with(cfg);
        app.input.lock().unwrap().backend = "test".into();
        let task = tokio::spawn(run(app.clone()));
        until("cannot start", 10, || reason(&app).as_deref().is_some_and(|r| r.starts_with("cannot start audio pipeline"))).await;
        task.abort();

        let (app, _rx) = test_app();
        app.input.lock().unwrap().backend = "uvc".into();
        let task = tokio::spawn(run(app.clone()));
        until("no card", 10, || reason(&app).as_deref() == Some("no capture card")).await;
        app.input.lock().unwrap().device = "/dev/video99".into();
        until("no USB sound", 10, || reason(&app).as_deref().is_some_and(|r| r.starts_with("the capture card has no sound interface")))
            .await;
        task.abort();
    }
}
