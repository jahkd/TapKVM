//! Real encodes that show if an encoder works, and how fast it is.
//!
//! A registered element proves little: the driver can be too old, the firmware can
//! refuse the options, or the plugin can crash. So TapKVM runs its own pipeline with
//! a test picture and looks at the H.264 that comes out. The encode is in a process of
//! its own, so a crash or a hang costs nothing but time.

use super::{Backend, Candidate, VideoParams, video_args};
use crate::annexb::AnnexBParser;
use crate::config::Config;
use crate::quality::{Level, SourceMode};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::time::Instant;

/// An encoder that needs longer for the test does not work. A slow board needs some
/// seconds to load GStreamer.
pub const TRIAL_LIMIT: Duration = Duration::from_secs(15);
/// The time for one size of the measurement. A slow encoder is counted until then.
pub const SPEED_LIMIT: Duration = Duration::from_secs(8);
const TRIAL: Level = Level { width: 640, height: 360, fps: 30, bitrate_kbps: 1000 };

/// The sizes of the measurement and how many frames it encodes.
pub const SPEED_LEVELS: [(Level, u32); 3] = [
    (Level { width: 1920, height: 1080, fps: 60, bitrate_kbps: 12_000 }, 240),
    (Level { width: 2560, height: 1440, fps: 60, bitrate_kbps: 18_000 }, 240),
    (Level { width: 3840, height: 2160, fps: 30, bitrate_kbps: 20_000 }, 120),
];

/// TapKVM's own pipeline for `c`, with `source` in place of the test picture.
fn args(c: &Candidate, level: Level, source: &str, pc: bool) -> Vec<String> {
    let all = video_args(&VideoParams {
        backend: Backend::Test,
        encoder: c.encoder,
        element: Some(c.element.clone()),
        va_rate: c.va_rate,
        va_baseline: c.va_baseline,
        device: String::new(),
        src: SourceMode { width: level.width, height: level.height, fps: level.fps },
        level,
        keyframe_interval_s: 1,
        zero_copy: false,
        pixel_format: None,
        colorimetry: None,
        test_overlay: false,
        pi_codec: crate::v4l2::pi_codec(),
        milli: None,
        light: None,
        pc,
    });
    // `-q videotestsrc … ! caps ! encoder …`: what follows the caps is the real pipeline.
    let second = all.iter().enumerate().filter(|(_, a)| *a == "!").nth(1).map_or(all.len(), |(i, _)| i);
    std::iter::once("-q").chain(source.split_whitespace()).map(String::from).chain(all[second..].iter().cloned()).collect()
}

pub fn trial_args(c: &Candidate, pc: bool) -> Vec<String> {
    let Level { width, height, fps, .. } = TRIAL;
    let source = format!("videotestsrc is-live=true num-buffers=5 ! video/x-raw,width={width},height={height},framerate={fps}/1");
    args(c, TRIAL, &source, pc)
}

/// Only on a PC. A picture that moves, in the format and the colours of most capture cards, so that the conversion is
/// measured too. The queue gives the test picture a thread of its own: a real card
/// does not use the processor for it.
pub fn speed_args(c: &Candidate, level: Level, frames: u32) -> Vec<String> {
    let Level { width, height, fps, .. } = level;
    args(
        c,
        level,
        &format!(
            "videotestsrc num-buffers={frames} horizontal-speed=4 ! video/x-raw,format=YUY2,width={width},height={height},framerate={fps}/1,colorimetry=2:4:7:1 ! queue max-size-buffers=4"
        ),
        true,
    )
}

/// What an encode gave.
struct Encoded {
    /// Pictures, and those of them that a decoder can start with.
    pictures: u32,
    keyframes: u32,
    /// From the first picture to the last one.
    time: Duration,
    /// How the process ended. `None`: it did not, in the time that it had.
    end: Option<std::process::ExitStatus>,
    said: String,
}

async fn encode(cfg: &Config, c: &Candidate, args: &[String], limit: Duration, background: bool) -> Result<Encoded, String> {
    let mut child = super::spawn_with(cfg, args, c.va_driver.as_deref(), background)
        .map_err(|e| format!("cannot start {}: {e}", cfg.video.gst_launch))?;
    let (mut out, err) = (child.stdout.take().expect("piped stdout"), child.stderr.take().expect("piped stderr"));
    let said = tokio::spawn(async move {
        let mut text = Vec::new();
        let _ = err.take(64 * 1024).read_to_end(&mut text).await;
        String::from_utf8_lossy(&text).into_owned()
    });
    let end = Instant::now() + limit;
    let mut parser = AnnexBParser::new();
    let (mut pictures, mut keyframes) = (0, 0);
    let mut span: Option<(Instant, Instant)> = None;
    let mut buf = vec![0u8; 256 * 1024];
    let mut closed = false;
    while !closed {
        let units = match tokio::time::timeout_at(end, out.read(&mut buf)).await {
            Err(_) => break,
            Ok(Ok(0) | Err(_)) => {
                closed = true;
                parser.flush()
            }
            Ok(Ok(n)) => parser.push(&buf[..n]),
        };
        for u in units {
            pictures += 1;
            keyframes += u32::from(u.keyframe && u.has_config);
            let now = Instant::now();
            span = Some((span.map_or(now, |s| s.0), now));
        }
    }
    let status = if closed { tokio::time::timeout_at(end, child.wait()).await.ok().and_then(Result::ok) } else { None };
    if status.is_none() {
        let _ = child.kill().await;
    }
    // A process that the encoder left behind can hold the pipe open.
    let said = tokio::time::timeout(Duration::from_secs(1), said).await.ok().and_then(Result::ok).unwrap_or_default();
    Ok(Encoded { pictures, keyframes, time: span.map_or(Duration::ZERO, |(a, b)| b - a), end: status, said })
}

/// The cause in one short line from what GStreamer printed.
fn cause(said: &str) -> String {
    let line = |start: &str| said.lines().map(str::trim).find(|l| l.starts_with(start));
    let l = line("ERROR").or_else(|| line("WARNING: erroneous")).or_else(|| said.lines().map(str::trim).rfind(|l| !l.is_empty()));
    let clean: String = l.unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > 200 { clean.chars().take(200).chain(['…']).collect() } else { clean }
}

fn failure(e: &Encoded) -> String {
    let (what, said) = (e.end.as_ref().map(super::describe_exit).unwrap_or_default(), cause(&e.said));
    if said.contains("no property") {
        return format!(
            "the driver does not offer the options that TapKVM needs. The driver or the GStreamer plugin is too old, or the GPU does not answer ({said})"
        );
    }
    if said.is_empty() { format!("the encoder failed ({what})") } else { format!("the encoder failed ({what}): {said}") }
}

/// Encode some frames. `Err`: why this encoder does not work.
pub async fn trial(cfg: &Config, c: &Candidate, limit: Duration, pc: bool) -> Result<(), String> {
    let e = encode(cfg, c, &trial_args(c, pc), limit, false).await?;
    match e.end {
        None => Err(format!("the encoder did not finish a short test in {} s", limit.as_secs_f32())),
        Some(s) if !s.success() => Err(failure(&e)),
        Some(_) if e.keyframes == 0 => Err("the encoder ran, but no picture came out".into()),
        Some(_) => Ok(()),
    }
}

/// The frames a second that this encoder does at `level`. `None`: it failed, which says
/// nothing about its speed. Another program can have the encoder at this moment.
pub async fn speed(cfg: &Config, c: &Candidate, level: Level, frames: u32, limit: Duration) -> Option<u32> {
    let Ok(e) = encode(cfg, c, &speed_args(c, level, frames), limit, true).await else { return None };
    let failed = e.end.is_some_and(|s| !s.success());
    if failed {
        tracing::info!("encoder {} at {}x{}: {}", c.element, level.width, level.height, failure(&e));
    }
    if failed || e.keyframes == 0 || e.pictures < 10 || e.time.is_zero() {
        return None;
    }
    Some((f64::from(e.pictures - 1) / e.time.as_secs_f64()) as u32)
}
