//! Input supervisor: owns the video pipeline and keeps the stream alive.
//!
//! ```text
//!            ┌────────── source mode (query HDMI timings / config) ◄─────────────┐
//!            ▼                                                                   │
//!   build ladder → spawn gst (generation N) → read AUs → Hub                     │
//!            │                                                                   │
//!            ├─ quality change / settings / restart ............ Reconfigure ───►┤
//!            ├─ source timing changed .......................... SourceChanged ─►┤
//!            ├─ 1080p30 can't be sustained (D3) ................ EdidFallback ──►┤
//!            ├─ no signal (timings gone) ....................... NoSignal ──────►┤ (wait + periodic rescan)
//!            └─ exited / stalled / no frames ................... Failed ────────►┘ (recovery ladder)
//! ```
//!
//! **Input states** sent to clients (DECISIONS.md D8): `Locked` while frames
//! flow; `Unstable` after a 700 ms gap (clients keep showing the last frame with
//! a "buffering" overlay, audio pauses); `Lost` after 3 s or when the signal is
//! gone. Every transition is logged.
//!
//! **Recovery ladder** on consecutive failures:
//! 1–2: restart the pipeline (1 s, 2 s backoff) · 3: force an HDMI rescan
//! (clear + re-apply EDID, the source re-handshakes) · 4: disable zero-copy if it
//! was on · 5: reload the capture kernel modules via `tapkvm-netd` · then cycle
//! 3→5 with backoff capped at 30 s, logging an error.
//!
//! **No signal** (cable unplugged / source off) is not a failure: we poll every
//! second, rescan every 30 s and reload drivers every 5 minutes.

use crate::app::{App, SupervisorCmd};
use crate::edid::{self, EdidProfile};
use crate::netctl::NetdRequest;
use crate::pipeline::{self, Backend, Encoder, VideoParams};
use crate::quality::{self, Level, Reason, SourceMode};
use crate::v4l2;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tapkvm_proto::{InputState, VideoConfig, avc_codec_string};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

enum Outcome {
    Reconfigure,
    SourceChanged,
    EdidFallback,
    Rescan,
    NoSignal,
    Failed(String),
    Shutdown,
}

struct Sup {
    app: Arc<App>,
    backend: Backend,
    encoder: Encoder,
    profile: EdidProfile,
    auto_edid: bool,
    /// D94: "720p-auto": find the 720p rate this source sends.
    rate_search: bool,
    /// Rates tried since the source was plugged in (cleared when it's unplugged or locks).
    rates_tried: Vec<EdidProfile>,
    zero_copy: bool,
    /// The hardware encoder was given up on for this run (see `on_failure`).
    sw_fallback: bool,
    test_overlay: bool,
    edid_applied: bool,
    generation: u16,
    fails: u32,
    lost_since: Option<Instant>,
    lost_error_logged: bool,
    last_rescan: Instant,
    /// Hot-plug rescans since the signal was lost (backoff, see [`rescan_after`]).
    rescans: u32,
    last_reload: Instant,
    /// Consecutive "signal present, no frames" failures (HDCP heuristic, G6).
    no_picture: u32,
    /// The mode the HDMI receiver last reported (width, height, frames a second).
    source: Option<(u32, u32, u32)>,
}

fn edid_path(app: &App) -> std::path::PathBuf {
    app.cfg.server.data_dir.join("edid.txt")
}

impl Sup {
    fn set_input(&self, s: InputState) {
        self.app.hub.update_status(|st| st.input = s);
    }

    /// Explanation shown on the dashboard and sent to clients (G6).
    fn set_hint(&self, hint: Option<String>) {
        let changed = self.app.input.lock().unwrap().hint != hint;
        if changed {
            if let Some(h) = &hint {
                warn!("input diagnosis: {h}");
            }
            self.app.input.lock().unwrap().hint = hint.clone();
            self.app.hub.update_status(|s| s.hint = hint);
        }
    }

    fn hint_is_mode(&self) -> bool {
        self.app.input.lock().unwrap().hint.as_deref().is_some_and(crate::diagnose::is_mode_hint)
    }

    fn input_state(&self) -> InputState {
        self.app.hub.status().input
    }

    /// Apply quality settings from the DB to the controller.
    fn apply_quality_settings(&self) {
        let auto = self.app.setting_bool("quality.auto", self.app.cfg.quality.auto);
        let pinned = self.app.setting_u32("quality.pinned_level", self.app.cfg.quality.pinned_level as u32) as usize;
        let budget = self.app.setting_u32("quality.budget_kbps", self.app.cfg.quality.budget_kbps);
        let mut q = self.app.quality.lock().unwrap();
        q.cfg.budget_kbps = budget.max(1000);
        q.pin(if auto { None } else { Some(pinned) });
        drop(q);
        self.app.hub.update_status(|s| s.auto_quality = auto);
    }

    async fn write_edid(&mut self) {
        let path = edid_path(&self.app);
        let rgb_only = self.app.db.setting("video.edid_color").ok().flatten().as_deref() == Some("rgb");
        let hex = edid::to_hex(&edid::generate_with(self.profile, rgb_only));
        if let Err(e) = std::fs::write(&path, hex) {
            error!("cannot write EDID file {}: {e}", path.display());
            return;
        }
        let dev = self.app.cfg.video.device.clone();
        let _ = v4l2::clear_edid(&dev).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        match v4l2::set_edid(&dev, &path).await {
            Ok(()) => info!("EDID {} written to the HDMI receiver; waiting for the source to re-negotiate", self.profile.as_str()),
            Err(e) => warn!("could not write EDID: {e}"),
        }
        self.edid_applied = true;
        self.last_rescan = Instant::now();
        self.app.input.lock().unwrap().edid_profile = self.profile.as_str().into();
        // Sources need a moment after a hot-plug before timings are stable.
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }

    async fn reload_modules(&mut self) {
        self.last_reload = Instant::now();
        if !self.app.netd.enabled() {
            return;
        }
        warn!("reloading capture drivers (last-resort input recovery)");
        match self.app.netd.request(&NetdRequest::ReloadCaptureModules).await {
            Ok(r) if r.ok => {
                v4l2::forget_nodes();
                self.edid_applied = false;
            }
            Ok(r) => warn!("driver reload failed: {}", r.error.unwrap_or_default()),
            Err(e) => warn!("driver reload unavailable: {e}"),
        }
    }

    fn mark_lost(&mut self, why: &str) {
        if self.lost_since.is_none() {
            self.lost_since = Some(Instant::now());
            self.lost_error_logged = false;
            warn!("HDMI input lost: {why}");
            self.app.input.lock().unwrap().lost_since = Some(crate::db::unix_now());
        }
        self.set_input(InputState::Lost);
        self.app.hub.clear_gop();
        if let Some(t) = self.lost_since
            && t.elapsed() > Duration::from_secs(60)
            && !self.lost_error_logged
        {
            self.lost_error_logged = true;
            error!("HDMI input still unavailable after 60 s ({why}); check the cable, the source and the C790 ribbon");
        }
    }

    fn mark_recovered(&mut self) {
        if let Some(t) = self.lost_since.take() {
            info!("HDMI input recovered after {:.1} s", t.elapsed().as_secs_f32());
        }
        // D94: the rate this source sends; tried first at the next plug-in.
        if self.rate_search && self.backend == Backend::Tc358743 {
            self.rates_tried.clear();
            let before = learned_rate(&self.app);
            if before != Some(self.profile) {
                let _ = self.app.db.set_setting("video.edid_learned", self.profile.as_str());
                let what = format!("{} (was {})", self.profile.as_str(), before.map(|p| p.as_str()).unwrap_or("not known"));
                crate::api::audit(&self.app, "system", "", "hdmi.rate", &what, "ok");
                info!("HDMI source locks at {}: remembered for the next plug-in", self.profile.as_str());
            }
        }
        self.fails = 0;
        self.no_picture = 0;
        self.rescans = 0;
        self.set_hint(None);
        let mut i = self.app.input.lock().unwrap();
        i.lost_since = None;
        i.failures = 0;
    }

    /// Wait up to `d`, returning early on a supervisor command.
    async fn wait(&mut self, d: Duration, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Option<Outcome> {
        tokio::select! {
            _ = tokio::time::sleep(d) => None,
            c = cmds.recv() => match c {
                None => Some(Outcome::Shutdown),
                Some(SupervisorCmd::ApplyQuality) => { self.apply_quality_settings(); None }
                Some(SupervisorCmd::Restart) => Some(Outcome::Reconfigure),
                Some(SupervisorCmd::Rescan) => Some(Outcome::Rescan),
            }
        }
    }

    async fn source_mode(&mut self) -> Result<SourceMode, String> {
        let app = self.app.clone();
        let c = &app.cfg.video;
        match self.backend {
            Backend::Tc358743 | Backend::HdmiRx => {
                // Only the TC358743 gets TapKVM's EDID (D45); other receivers keep
                // the board's own, which already lists their capabilities.
                if self.backend == Backend::Tc358743 && !self.edid_applied {
                    self.write_edid().await;
                }
                match v4l2::query_dv_timings(&c.device).await {
                    Ok(Some(t)) => {
                        self.source = Some((t.width, t.height, t.fps));
                        // Set (or, once the source changed to a supported mode, clear)
                        // only the mode hint; other hints clear when frames arrive.
                        // The limits are the TC358743's two lanes; other receivers have their own.
                        let refused = (self.backend == Backend::Tc358743).then_some(());
                        match refused.and_then(|_| crate::diagnose::unsupported_mode(t.width, t.height, t.fps)) {
                            Some(h) => self.set_hint(Some(h)),
                            None if self.hint_is_mode() => self.set_hint(None),
                            None => {}
                        }
                        v4l2::set_dv_timings_from_query(&c.device).await.map_err(|e| e.to_string())?;
                        v4l2::configure_media(&c.device, t.width, t.height).await;
                        Ok(SourceMode { width: t.width, height: t.height, fps: t.fps })
                    }
                    Ok(None) => Err("no HDMI signal".into()),
                    Err(e) => Err(format!("cannot query HDMI timings: {e}")),
                }
            }
            Backend::Test if self.app.sim.input_dropped() => Err("simulated signal loss".into()),
            _ => Ok(SourceMode { width: c.width, height: c.height, fps: c.fps }),
        }
    }

    fn evaluate_quality(&self, now: Instant) -> bool {
        let sample = self.app.hub.sample();
        let mut q = self.app.quality.lock().unwrap();
        if let Some(ch) = q.evaluate(now, sample) {
            let l = q.ladder()[ch.to];
            let why = match ch.reason {
                Reason::ViewerJoined => "viewer joined",
                Reason::ViewerLeft => "viewer left",
                Reason::Congestion => "network congestion",
                Reason::Stable => "network stable",
                Reason::Pinned => "admin setting",
            };
            info!(
                "quality level {} -> {}: {}x{}@{} {} kbps ({why}; {} viewers, {} lagging, {} kbps sent, budget {} kbps)",
                ch.from,
                ch.to,
                l.width,
                l.height,
                l.fps,
                l.bitrate_kbps,
                sample.viewers,
                sample.lagging,
                sample.sent_kbps,
                q.effective_budget(now)
            );
            drop(q);
            self.app.hub.update_status(|s| s.level = ch.to as u8);
            return true;
        }
        false
    }

    async fn run_pipeline(&mut self, src: SourceMode, level: Level, level_idx: usize, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Outcome {
        let app = self.app.clone();
        let cap = if self.backend.uses_dv_timings() {
            crate::v4l2::capture_format(&app.cfg.video.device).await
        } else {
            crate::v4l2::CaptureFormat::default()
        };
        // D134: how the USB grabber offers this mode (MJPEG or raw).
        let uvc_fmt =
            if self.backend == Backend::Uvc { crate::v4l2::uvc_format(&app.cfg.video.device, src.width, src.height).await } else { None };
        let params = VideoParams {
            backend: self.backend,
            encoder: self.encoder,
            device: app.cfg.video.device.clone(),
            src,
            level,
            keyframe_interval_s: app.cfg.video.keyframe_interval_s,
            zero_copy: self.zero_copy,
            // HDMI receivers insist on their own colorimetry (and, for HdmiRx,
            // pixel format); pinning them avoids GStreamer negotiating something
            // else and v4l2src failing ("Device wants bt601 colorimetry").
            pixel_format: match self.backend {
                Backend::HdmiRx => cap.pixel,
                Backend::Uvc => uvc_fmt,
                _ => None,
            },
            colorimetry: cap.colorimetry,
            test_overlay: self.test_overlay,
            pi_codec: crate::v4l2::pi_codec(),
        };
        let args = pipeline::video_args(&params);
        let cmdline = pipeline::command_line(&app.cfg, &args);
        debug!("video pipeline: {cmdline}");
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        {
            let mut i = app.input.lock().unwrap();
            i.pipeline = cmdline;
            i.generation = generation;
            i.restarts += 1;
            i.source = Some((src.width, src.height, src.fps));
            i.output = Some((level.width, level.height, level.fps, level.bitrate_kbps));
            i.zero_copy = self.zero_copy;
        }
        let mut child = match pipeline::spawn(&app.cfg, &args) {
            Ok(c) => c,
            Err(e) => return Outcome::Failed(format!("cannot start {}: {e}", app.cfg.video.gst_launch)),
        };
        let mut stdout = child.stdout.take().expect("piped stdout");
        let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(err) = child.stderr.take() {
            let tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    debug!(target: "gst", "{l}");
                    let mut t = tail.lock().unwrap();
                    if t.len() == 20 {
                        t.pop_front();
                    }
                    t.push_back(l);
                }
            });
        }
        let tail_text = |t: &Arc<Mutex<VecDeque<String>>>| {
            let t = t.lock().unwrap();
            t.iter().rev().take(3).rev().cloned().collect::<Vec<_>>().join(" | ")
        };

        app.hub.clear_gop();
        let mut parser = crate::annexb::AnnexBParser::new();
        let started = Instant::now();
        let mut last_frame: Option<Instant> = None;
        let mut got_key = false;
        let mut first = true;
        let mut buf = vec![0u8; 256 * 1024];
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let mut qtick = tokio::time::interval(Duration::from_secs(1));
        let mut ttick = tokio::time::interval(Duration::from_secs(2));
        let mut frames_prev = app.hub.frames.load(Ordering::Relaxed);
        let mut bytes_prev = app.hub.video_bytes.load(Ordering::Relaxed);
        let mut flat_secs = 0u32;
        let mut fps_low_secs = 0u32;
        let mut unstable_logged = false;
        let is_native = (level.width, level.height, level.fps) == (src.width, src.height, src.fps);

        loop {
            tokio::select! {
                r = stdout.read(&mut buf) => {
                    let n = match r {
                        Ok(0) | Err(_) => {
                            let status = child.wait().await.map(|s| pipeline::describe_exit(&s)).unwrap_or_else(|e| e.to_string());
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            return Outcome::Failed(format!("video pipeline exited ({status}): {}", tail_text(&stderr_tail)));
                        }
                        Ok(n) => n,
                    };
                    if app.sim.stalled() {
                        continue; // fault injection: pipeline alive, frames vanish
                    }
                    for au in parser.push(&buf[..n]) {
                        if !got_key {
                            if !au.keyframe {
                                continue;
                            }
                            got_key = true;
                        }
                        if let Some(sps) = &au.sps
                            && let Some(codec) = avc_codec_string(sps) {
                                app.hub.set_video_config(Some(VideoConfig {
                                    codec,
                                    width: level.width,
                                    height: level.height,
                                    fps: level.fps,
                                    bitrate_kbps: level.bitrate_kbps,
                                    level: level_idx as u8,
                                }));
                            }
                        app.hub.publish_video(&au.data, au.keyframe, au.has_config, generation, first);
                        first = false;
                        last_frame = Some(Instant::now());
                    }
                    if last_frame.is_some() && self.input_state() != InputState::Locked {
                        if self.input_state() == InputState::Unstable {
                            info!("input stable again");
                        }
                        self.set_input(InputState::Locked);
                        self.mark_recovered();
                        unstable_logged = false;
                    }
                }
                _ = tick.tick() => {
                    match last_frame {
                        None if started.elapsed() > Duration::from_secs(8) => {
                            return Outcome::Failed(format!("no video frames within 8 s of start: {}", tail_text(&stderr_tail)));
                        }
                        None => {}
                        Some(t) => {
                            let gap = t.elapsed();
                            if gap > Duration::from_secs(3) {
                                return Outcome::Failed(format!("video stalled: no frames for {:.1} s", gap.as_secs_f32()));
                            }
                            if gap > Duration::from_millis(700) && self.input_state() == InputState::Locked {
                                self.set_input(InputState::Unstable);
                                if !unstable_logged {
                                    unstable_logged = true;
                                    warn!("input unstable: no frame for {} ms; clients hold the last frame", gap.as_millis());
                                }
                            }
                        }
                    }
                }
                _ = qtick.tick() => {
                    let frames = app.hub.frames.load(Ordering::Relaxed);
                    let fps = (frames - frames_prev) as f32;
                    frames_prev = frames;
                    app.input.lock().unwrap().delivered_fps = fps;
                    // D95: a locked input whose video is almost free to encode
                    // for 20 s is a flat picture (all black): say so, the
                    // source is the place to look, not TapKVM.
                    let bytes = app.hub.video_bytes.load(Ordering::Relaxed);
                    let kbps = (bytes.saturating_sub(bytes_prev) * 8 / 1000) as u32;
                    bytes_prev = bytes;
                    // Switchable on System → Automations (D100).
                    let watch = self.app.setting_bool("auto.black_picture", true);
                    flat_secs = if watch && self.input_state() == InputState::Locked && fps > 0.0 && kbps < FLAT_KBPS { flat_secs + 1 } else { 0 };
                    let flat_hint = crate::diagnose::FLAT_PICTURE.to_string();
                    if flat_secs == FLAT_AFTER {
                        info!("the source sends a flat (black) picture: {kbps} kbit/s for {FLAT_AFTER} s");
                        self.set_hint(Some(flat_hint));
                    } else if flat_secs == 0 && self.app.input.lock().unwrap().hint.as_deref() == Some(flat_hint.as_str()) {
                        self.set_hint(None);
                    }
                    if self.evaluate_quality(Instant::now()) {
                        return Outcome::Reconfigure;
                    }
                    // D3: 1080p30 over a 2-lane CSI link may not keep up -> settle on 25.
                    if self.auto_edid && self.backend == Backend::Tc358743 && self.profile == EdidProfile::P1080p30
                        && src.height == 1080 && src.fps >= 29 && is_native && self.input_state() == InputState::Locked
                    {
                        fps_low_secs = if fps < level.fps as f32 * 0.85 { fps_low_secs + 1 } else { 0 };
                        if fps_low_secs >= 10 {
                            warn!("1080p30 capture only reaches {fps:.0} fps: switching EDID to 1080p25 (D3 fallback)");
                            return Outcome::EdidFallback;
                        }
                    }
                }
                _ = app.hub.membership.notified() => {
                    if self.evaluate_quality(Instant::now()) {
                        return Outcome::Reconfigure;
                    }
                }
                _ = ttick.tick() => {
                    match self.backend {
                        Backend::Tc358743 | Backend::HdmiRx => match v4l2::query_dv_timings(&app.cfg.video.device).await {
                            Ok(Some(t)) if (t.width, t.height, t.fps) != (src.width, src.height, src.fps) => {
                                info!("HDMI source mode changed: {}x{}@{} -> {}x{}@{}", src.width, src.height, src.fps, t.width, t.height, t.fps);
                                return Outcome::SourceChanged;
                            }
                            Ok(Some(_)) => {}
                            Ok(None) => return Outcome::NoSignal,
                            Err(e) => debug!("timing poll failed: {e}"),
                        },
                        Backend::Test if app.sim.input_dropped() => return Outcome::NoSignal,
                        _ => {}
                    }
                }
                c = cmds.recv() => match c {
                    None => return Outcome::Shutdown,
                    Some(SupervisorCmd::ApplyQuality) => {
                        self.apply_quality_settings();
                        if self.evaluate_quality(Instant::now()) {
                            return Outcome::Reconfigure;
                        }
                    }
                    Some(SupervisorCmd::Restart) => {
                        info!("video pipeline restart requested");
                        return Outcome::Reconfigure;
                    }
                    Some(SupervisorCmd::Rescan) => {
                        info!("HDMI rescan requested");
                        return Outcome::Rescan;
                    }
                }
            }
        }
    }

    async fn on_failure(&mut self, reason: String, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Option<Outcome> {
        self.fails += 1;
        let n = self.fails;
        {
            let mut i = self.app.input.lock().unwrap();
            i.failures = n;
            i.last_error = Some(reason.clone());
        }
        self.mark_lost(&reason);
        warn!("video input failure #{n}: {reason}");
        if crate::diagnose::is_no_picture_failure(&reason) {
            self.no_picture += 1;
            // An unsupported-mode diagnosis is more specific than the HDCP guess.
            let tc = self.backend == Backend::Tc358743;
            let fast = self.source.filter(|&(w, h, f)| tc && crate::diagnose::near_limit(w, h, f));
            if let Some((w, h, f)) = fast.filter(|_| self.no_picture >= crate::diagnose::NO_PICTURE_THRESHOLD) {
                // D130: a mode at the board's limit explains a missing picture better than HDCP.
                self.set_hint(Some(crate::diagnose::no_picture_near_limit(w, h, f)));
            } else if !self.hint_is_mode()
                && let Some(h) = crate::diagnose::no_picture(tc, self.no_picture)
            {
                self.set_hint(Some(h));
            }
        } else {
            self.no_picture = 0;
        }
        let tc = self.backend == Backend::Tc358743;
        let step = if n <= 5 { n } else { 3 + (n - 6) % 3 };
        let backoff = match n {
            1 => Duration::from_secs(1),
            2 => Duration::from_secs(2),
            _ => Duration::from_secs((1u64 << (n - 2).min(5)).min(30)),
        };
        match step {
            3 if tc => {
                info!("recovery: forcing an HDMI rescan");
                self.write_edid().await;
            }
            4 if self.zero_copy => {
                warn!("recovery: disabling zero-copy capture");
                self.zero_copy = false;
            }
            5 if tc => self.reload_modules().await,
            _ => {}
        }
        if n == 5 {
            error!("video input keeps failing after {n} attempts; still retrying (last error: {reason})");
        }
        // Last resort on boards nobody has tested: hardware encoders depend on
        // the chip, its firmware and the GStreamer plugin version (on the Zero W
        // the firmware refused CBR, for example). After two recovery rounds,
        // switch to a software encoder once — slower, but a picture. Cleared on
        // restart, so a fixed firmware/plugin is picked up again.
        if n == SW_FALLBACK_AFTER && self.encoder.is_hardware() && !self.sw_fallback {
            self.sw_fallback = true;
            for e in [Encoder::X264, Encoder::OpenH264] {
                if pipeline::element_exists(&self.app.cfg, e.element()).await {
                    error!(
                        "hardware encoder {} keeps failing; switching to software encoder {} until the next restart",
                        self.encoder.as_str(),
                        e.as_str()
                    );
                    self.encoder = e;
                    self.zero_copy = false;
                    self.app.input.lock().unwrap().encoder = format!("{} (fallback)", e.as_str());
                    break;
                }
            }
        }
        self.wait(backoff, cmds).await
    }

    async fn on_no_signal(&mut self, reason: &str, cmds: &mut mpsc::Receiver<SupervisorCmd>) -> Option<Outcome> {
        self.mark_lost(reason);
        self.no_picture = 0;
        self.set_hint(Some(crate::diagnose::NO_SIGNAL.into()));
        // D94: a source is plugged in (5 V on the cable) but sends nothing:
        // offer the next 720p rate, giving each a few seconds to lock.
        if self.backend == Backend::Tc358743 && self.rate_search {
            let dev = self.app.cfg.video.device.clone();
            match v4l2::get_ctrl(&dev, "power_present").await {
                Some(0) => self.rates_tried.clear(),
                Some(_) if self.last_rescan.elapsed() > RATE_WAIT => {
                    if let Some(next) = next_rate(learned_rate(&self.app), &self.rates_tried) {
                        self.rates_tried.push(next);
                        self.profile = next;
                        info!("source plugged in but no picture: offering {}", next.as_str());
                        self.write_edid().await;
                        return self.wait(Duration::from_secs(1), cmds).await;
                    }
                }
                _ => {}
            }
        }
        if self.backend == Backend::Tc358743 {
            // Each rescan rewrites the EDID, which pulses hot-plug: the source sees
            // the monitor unplugged and plugged in again. A Mac needs 20-40 s to
            // settle after that, so frequent rescans kept it from ever settling.
            // Back off instead: 30 s, 1, 2, 4, 8 min, then every 10 min.
            if self.last_rescan.elapsed() > rescan_after(self.rescans) {
                self.rescans = self.rescans.saturating_add(1);
                info!("no HDMI signal: rescanning input (attempt {}, next in {} s)", self.rescans, rescan_after(self.rescans).as_secs());
                self.write_edid().await;
            }
            if self.last_reload.elapsed() > Duration::from_secs(300)
                && self.lost_since.is_some_and(|t| t.elapsed() > Duration::from_secs(300))
            {
                self.reload_modules().await;
            }
        }
        self.wait(Duration::from_secs(1), cmds).await
    }
}

/// D95: below this many kbit/s the encoded picture is flat (a black frame
/// at 720p is about 20 kbit/s; a still desktop with a keyframe every second
/// is several hundred).
const FLAT_KBPS: u32 = 60;
const FLAT_AFTER: u32 = 20;

/// D94: the setting value that searches the 720p rates.
pub const RATE_AUTO: &str = "720p-auto";
/// The order rates are tried in: lightest first (D58), then the most common.
const RATE_ORDER: [EdidProfile; 3] = [EdidProfile::P720p30, EdidProfile::P720p60, EdidProfile::P720p50];
/// How long a source gets to lock on an offered rate before the next one.
const RATE_WAIT: Duration = Duration::from_secs(15);

fn profile_setting(app: &App) -> String {
    app.db.setting("video.edid_profile").ok().flatten().filter(|s| !s.is_empty()).unwrap_or_else(|| app.cfg.video.edid_profile.clone())
}

/// Is the 720p rate search on (`video.edid_profile = 720p-auto`)?
pub fn rate_search(app: &App) -> bool {
    profile_setting(app) == RATE_AUTO
}

/// The 720p rate the last source locked on.
pub fn learned_rate(app: &App) -> Option<EdidProfile> {
    app.db.setting("video.edid_learned").ok().flatten().and_then(|s| EdidProfile::parse(&s)).filter(|p| RATE_ORDER.contains(p))
}

/// The next rate to offer: the remembered one first, then the order above,
/// skipping what was tried since the plug-in. `None`: all tried.
pub fn next_rate(learned: Option<EdidProfile>, tried: &[EdidProfile]) -> Option<EdidProfile> {
    learned.into_iter().chain(RATE_ORDER).find(|p| !tried.contains(p))
}

/// Wait before the next hot-plug rescan, after `done` rescans without a signal.
fn rescan_after(done: u32) -> Duration {
    Duration::from_secs((30u64 << done.min(5)).min(600))
}

/// The EDID profile to offer and whether `auto` (1080p30 with the D3 fallback
/// to 1080p25) is on. The default is 720p30 (D58); `auto` is still available. The admin GUI's choice (`video.edid_profile`, D45) wins
/// over the config file.
pub fn chosen_profile(app: &App) -> (EdidProfile, bool) {
    let choice = profile_setting(app);
    if choice == RATE_AUTO {
        return (learned_rate(app).unwrap_or(EdidProfile::P720p30), false);
    }
    match EdidProfile::parse(&choice) {
        Some(p) => (p, false),
        None if app.db.setting("video.edid_fallback").ok().flatten().as_deref() == Some("1080p25") => (EdidProfile::P1080p25, true),
        None => (EdidProfile::P1080p30, true),
    }
}

/// Failures (two full recovery rounds) before giving up on a hardware encoder.
const SW_FALLBACK_AFTER: u32 = 8;

/// Highest frame rate offered for 1080p sources.
/// * TC358743: what the EDID profile allows (30, or 25 after the D3 fallback);
///   the C790's two CSI lanes can't carry more anyway.
/// * Rockchip MPP, PC GPUs (NVENC, VA-API, Quick Sync), Jetson, i.MX VPU:
///   1080p60 with room to spare (`Encoder::does_1080p60`).
/// * Anything else (Pi V4L2 encoder with a USB grabber, software x264, unknown
///   V4L2 encoders): 30, safe for a Pi-class CPU and network.
pub fn fps_cap_1080(backend: Backend, encoder: Encoder, profile: EdidProfile) -> u32 {
    match (backend, encoder) {
        (Backend::Tc358743, _) => profile.fps_cap_1080(),
        (_, e) if e.does_1080p60() => 60,
        _ => 30,
    }
}

pub async fn run(app: Arc<App>, mut cmds: mpsc::Receiver<SupervisorCmd>) {
    let backend = pipeline::detect_backend(&app.cfg).await;
    let encoder = pipeline::detect_encoder(&app.cfg).await;
    let (profile, auto_edid) = chosen_profile(&app);
    let zero_copy = app.cfg.video.zero_copy && backend == Backend::Tc358743 && encoder == Encoder::V4l2 && crate::v4l2::pi_codec();
    info!("video backend {}, encoder {}, device {}", backend.as_str(), encoder.as_str(), app.cfg.video.device);
    {
        let mut i = app.input.lock().unwrap();
        i.backend = backend.as_str().into();
        i.encoder = encoder.as_str().into();
        i.device = app.cfg.video.device.clone();
        i.edid_profile = if backend == Backend::Tc358743 { profile.as_str().into() } else { "n/a".into() };
    }
    let long_ago = Instant::now() - Duration::from_secs(3600);
    let mut s = Sup {
        app: app.clone(),
        backend,
        encoder,
        profile,
        auto_edid,
        rate_search: rate_search(&app),
        rates_tried: vec![],
        zero_copy,
        sw_fallback: false,
        test_overlay: backend == Backend::Test && pipeline::element_exists(&app.cfg, "timeoverlay").await,
        edid_applied: false,
        generation: 0,
        fails: 0,
        lost_since: None,
        lost_error_logged: false,
        last_rescan: long_ago,
        rescans: 0,
        last_reload: Instant::now(),
        no_picture: 0,
        source: None,
    };
    s.apply_quality_settings();

    loop {
        let src = match s.source_mode().await {
            Ok(m) => m,
            Err(why) => match s.on_no_signal(&why, &mut cmds).await {
                Some(Outcome::Shutdown) => return,
                Some(Outcome::Rescan) => {
                    (s.profile, s.auto_edid) = chosen_profile(&app);
                    s.rate_search = rate_search(&app);
                    s.rates_tried.clear();
                    s.edid_applied = false;
                    continue;
                }
                _ => continue,
            },
        };
        let (level, idx) = {
            let mut q = app.quality.lock().unwrap();
            q.set_ladder(quality::board_ladder(src, fps_cap_1080(s.backend, s.encoder, s.profile)));
            (q.current(), q.level())
        };
        app.hub.update_status(|st| st.level = idx as u8);
        if s.input_state() != InputState::Locked && s.lost_since.is_none() {
            s.set_input(InputState::Starting);
        }
        let out = s.run_pipeline(src, level, idx, &mut cmds).await;
        let follow = match out {
            Outcome::Reconfigure | Outcome::SourceChanged => None,
            Outcome::EdidFallback => {
                s.profile = EdidProfile::P1080p25;
                let _ = app.db.set_setting("video.edid_fallback", "1080p25");
                s.edid_applied = false;
                None
            }
            Outcome::Rescan => {
                (s.profile, s.auto_edid) = chosen_profile(&app);
                s.rate_search = rate_search(&app);
                s.rates_tried.clear();
                s.edid_applied = false;
                None
            }
            Outcome::NoSignal => s.on_no_signal("HDMI signal lost", &mut cmds).await,
            Outcome::Failed(reason) => s.on_failure(reason, &mut cmds).await,
            Outcome::Shutdown => return,
        };
        match follow {
            Some(Outcome::Shutdown) => return,
            Some(Outcome::Rescan) => s.edid_applied = false,
            _ => {}
        }
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;

    #[test]
    fn rates_are_tried_remembered_first_then_lightest() {
        use EdidProfile::*;
        assert_eq!(next_rate(None, &[]), Some(P720p30));
        assert_eq!(next_rate(None, &[P720p30]), Some(P720p60));
        assert_eq!(next_rate(Some(P720p60), &[]), Some(P720p60), "the rate that worked last time first");
        assert_eq!(next_rate(Some(P720p60), &[P720p60]), Some(P720p30));
        assert_eq!(next_rate(None, &[P720p30, P720p60, P720p50]), None, "all tried: back to normal rescans");
    }

    #[test]
    fn hot_plug_rescans_back_off() {
        let s: Vec<u64> = (0..8).map(|n| rescan_after(n).as_secs()).collect();
        assert_eq!(s, [30, 60, 120, 240, 480, 600, 600, 600]);
    }

    #[test]
    fn frame_rate_cap_per_board() {
        // C790 on any Pi: the EDID profile decides (30, or 25 after the fallback).
        assert_eq!(fps_cap_1080(Backend::Tc358743, Encoder::V4l2, EdidProfile::P1080p30), 30);
        assert_eq!(fps_cap_1080(Backend::Tc358743, Encoder::X264, EdidProfile::P1080p25), 25);
        // Rockchip MPP encodes 1080p60 easily.
        assert_eq!(fps_cap_1080(Backend::HdmiRx, Encoder::Mpp, EdidProfile::P1080p30), 60);
        assert_eq!(fps_cap_1080(Backend::Uvc, Encoder::Mpp, EdidProfile::P1080p30), 60);
        // Everything else stays at a Pi-safe 30.
        assert_eq!(fps_cap_1080(Backend::HdmiRx, Encoder::X264, EdidProfile::P1080p30), 30);
        assert_eq!(fps_cap_1080(Backend::Uvc, Encoder::V4l2, EdidProfile::P1080p30), 30);
    }

    #[test]
    fn only_hardware_encoders_get_the_software_fallback() {
        assert!(Encoder::V4l2.is_hardware() && Encoder::Mpp.is_hardware());
        assert!(!Encoder::X264.is_hardware() && !Encoder::OpenH264.is_hardware());
        assert_eq!(Encoder::Mpp.element(), "mpph264enc");
    }
}
