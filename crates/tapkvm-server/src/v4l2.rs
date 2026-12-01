//! Thin async wrappers around `v4l2-ctl` (package `v4l-utils`) for the TC358743.
//!
//! We shell out instead of issuing ioctls so the server stays portable and the
//! exact commands are easy to reproduce by hand when debugging (see
//! `docs/OPERATIONS.md`). Every call has a timeout: a wedged driver must never
//! hang the supervisor.

use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timings {
    pub width: u32,
    pub height: u32,
    /// Rounded frame rate.
    pub fps: u32,
}

async fn run(args: &[&str], timeout: Duration) -> anyhow::Result<(bool, String)> {
    let fut = Command::new("v4l2-ctl").args(args).kill_on_drop(true).output();
    let out = tokio::time::timeout(timeout, fut).await.map_err(|_| anyhow::anyhow!("v4l2-ctl {} timed out", args.join(" ")))??;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.success(), text))
}

/// Driver/card info (`v4l2-ctl --info`), used for backend auto-detection.
pub async fn info(dev: &str) -> Option<String> {
    run(&["-d", dev, "--info"], Duration::from_secs(3)).await.ok().map(|(_, s)| s)
}

/// Current incoming HDMI timings, or `None` if there is no stable signal.
pub async fn query_dv_timings(dev: &str) -> anyhow::Result<Option<Timings>> {
    let (ok, text) = run(&["-d", dev, "--query-dv-timings"], Duration::from_secs(3)).await?;
    if !ok {
        return Ok(None);
    }
    Ok(parse_timings(&text))
}

pub fn parse_timings(text: &str) -> Option<Timings> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("no link") || lower.contains("no signal") || lower.contains("no lock") || lower.contains("failed") {
        return None;
    }
    let num_after = |key: &str| -> Option<f64> {
        let line = text.lines().find(|l| l.trim_start().starts_with(key))?;
        let rest = line.split(':').nth(1)?.trim();
        rest.split_whitespace().next()?.parse().ok()
    };
    let width = num_after("Active width")? as u32;
    let height = num_after("Active height")? as u32;
    // "Pixelclock: 148500000 Hz (60.00 frames per second)"
    let fps = text
        .lines()
        .find(|l| l.contains("frames per second"))
        .and_then(|l| l.split('(').nth(1))
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse::<f64>().ok())
        .map(|f| f.round() as u32)
        .unwrap_or(0);
    if width == 0 || height == 0 || fps == 0 {
        return None;
    }
    Some(Timings { width, height, fps })
}

/// Lock the receiver to the detected timings (required before streaming).
pub async fn set_dv_timings_from_query(dev: &str) -> anyhow::Result<()> {
    let (ok, text) = run(&["-d", dev, "--set-dv-bt-timings", "query"], Duration::from_secs(3)).await?;
    anyhow::ensure!(ok, "set-dv-bt-timings failed: {}", text.trim());
    Ok(())
}

/// Write an EDID hex file. The source sees a hot-plug and re-negotiates.
pub async fn set_edid(dev: &str, file: &Path) -> anyhow::Result<()> {
    let arg = format!("--set-edid=file={},format=hex", file.display());
    let (ok, text) = run(&["-d", dev, &arg, "--fix-edid-checksums"], Duration::from_secs(5)).await?;
    anyhow::ensure!(ok, "set-edid failed: {}", text.trim());
    Ok(())
}

/// Remove the EDID (source sees "unplugged"). Used as part of a forced rescan.
pub async fn clear_edid(dev: &str) -> anyhow::Result<()> {
    let _ = run(&["-d", dev, "--clear-edid"], Duration::from_secs(5)).await?;
    Ok(())
}

/// Read an integer V4L2 control (e.g. `audio_present`, `audio_sampling_rate`).
pub async fn get_ctrl(dev: &str, name: &str) -> Option<i64> {
    let arg = format!("--get-ctrl={name}");
    let (ok, text) = run(&["-d", dev, &arg], Duration::from_secs(2)).await.ok()?;
    if !ok {
        return None;
    }
    text.split(':').nth(1)?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query_output() {
        let out = "\tActive width: 1920\n\tActive height: 1080\n\tTotal width: 2200\n\tTotal height: 1125\n\tFrame format: progressive\n\tPolarities: +vsync +hsync\n\tPixelclock: 74250000 Hz (30.00 frames per second)\n";
        assert_eq!(parse_timings(out), Some(Timings { width: 1920, height: 1080, fps: 30 }));
        let p25 = out.replace("30.00", "25.00");
        assert_eq!(parse_timings(&p25).unwrap().fps, 25);
        assert_eq!(parse_timings("VIDIOC_QUERY_DV_TIMINGS: failed: No link has been severed"), None);
        assert_eq!(parse_timings("Active width: 0\nActive height: 0\n"), None);
    }
}
