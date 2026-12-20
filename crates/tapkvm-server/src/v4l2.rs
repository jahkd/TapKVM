//! Thin async wrappers around `v4l2-ctl` (package `v4l-utils`) for the TC358743.
//!
//! We shell out instead of issuing ioctls so the server stays portable and the
//! exact commands are easy to reproduce by hand when debugging (see
//! `docs/OPERATIONS.md`). Every call has a timeout: a wedged driver must never
//! hang the supervisor.

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
#[cfg(not(unix))]
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timings {
    pub width: u32,
    pub height: u32,
    /// Rounded frame rate.
    pub fps: u32,
}

async fn run(args: &[&str], timeout: Duration) -> anyhow::Result<(bool, String)> {
    let (ok, mut text, err) = exec("v4l2-ctl", args, timeout).await?;
    text.push_str(&err);
    Ok((ok, text))
}

/// Run a program with a time limit: (succeeded, stdout, stderr). Through the
/// test seam (`netd_tools::host`) on Unix.
async fn exec(prog: &str, args: &[&str], timeout: Duration) -> anyhow::Result<(bool, String, String)> {
    #[cfg(unix)]
    {
        let o = crate::netd_tools::host::output_timed(prog, args, timeout).await?;
        Ok((o.ok, o.stdout, o.stderr))
    }
    #[cfg(not(unix))]
    {
        let fut = Command::new(prog).args(args).kill_on_drop(true).output();
        let out = tokio::time::timeout(timeout, fut).await.map_err(|_| anyhow::anyhow!("{prog} {} timed out", args.join(" ")))??;
        Ok((out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
    }
}

/// The video4linux class folder, under a test's root when there is one.
fn sys_v4l() -> std::path::PathBuf {
    #[cfg(unix)]
    return crate::netd_tools::host::path(SYS_V4L);
    #[cfg(not(unix))]
    std::path::PathBuf::from(SYS_V4L)
}

// ------------------------------------------------------------ device nodes
//
// Older Pi kernels expose the TC358743 "video-node centric": EDID, DV timings
// and controls all work on /dev/video0 (the Unicam capture node). Media-
// controller ("MC-centric") kernels (always on the Pi 5's rp1-cfe, and
// possibly on newer Unicam kernels) reject those ioctls on the video node;
// they go to the bridge's own /dev/v4l-subdevN, and pad formats are set with
// `media-ctl`. We detect which one we have instead of assuming (D42).

const SYS_V4L: &str = "/sys/class/video4linux";

/// Nodes used for one capture device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nodes {
    /// Where EDID / DV-timing / control ioctls go.
    pub control: String,
    /// `true` if the capture node is media-controller centric.
    pub mc: bool,
    /// `/dev/mediaN` of the capture device (MC only).
    pub media: Option<String>,
    /// Media entity name of the TC358743 (e.g. `tc358743 10-000f`).
    pub bridge_entity: Option<String>,
    /// Media entity name of the CSI receiver subdev (`unicam`, `csi2`), if any.
    pub receiver_entity: Option<String>,
}

static NODES: Mutex<Option<(String, Nodes)>> = Mutex::new(None);

/// Does `v4l2-ctl --info` report a media-controller-centric node (`I/O MC`)?
pub fn is_mc_centric(info: &str) -> bool {
    // Only the "Device Caps" block counts (the node itself, not the whole driver).
    let caps = info.split("Device Caps").nth(1).unwrap_or(info);
    caps.lines().any(|l| l.trim() == "I/O MC")
}

/// `(device path, entity name)` of every V4L2 subdevice under `sys_root`.
pub fn list_subdevs(sys_root: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(sys_root) else { return out };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.starts_with("v4l-subdev") {
            continue;
        }
        if let Ok(name) = std::fs::read_to_string(e.path().join("name")) {
            out.push((format!("/dev/{n}"), name.trim().to_string()));
        }
    }
    out.sort();
    out
}

/// `/dev/mediaN` of a video node, from `<sys_root>/videoN/device/mediaN`.
pub fn media_device_for(sys_root: &Path, video: &str) -> Option<String> {
    let base = Path::new(video).file_name()?.to_string_lossy().into_owned();
    let rd = std::fs::read_dir(sys_root.join(&base).join("device")).ok()?;
    let mut m: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("media") && n[5..].chars().all(|c| c.is_ascii_digit()) && n.len() > 5)
        .collect();
    m.sort();
    m.first().map(|n| format!("/dev/{n}"))
}

/// One `/dev/videoN` as sysfs describes it (D134).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoNode {
    pub dev: String,
    pub name: String,
    pub driver: String,
    pub index: u32,
}

/// Drivers (and name parts) of nodes that are not HDMI capture: hardware
/// codecs, ISPs, scalers, statistics and metadata nodes. On Rockchip, Allwinner
/// and Amlogic boards /dev/video0 is often one of these.
const NOT_CAPTURE: &[&str] = &[
    "bcm2835-codec",
    "bcm2835-isp",
    "rpivid",
    "pispbe",
    "hantro",
    "rkvdec",
    "rkvenc",
    "rockchip-rga",
    "rkisp",
    "rockchip-vpu",
    "cedrus",
    "sun8i-di",
    "sun8i-rotate",
    "meson-vdec",
    "meson-ge2d",
    "amlogic",
    "coda",
    "imx-jpeg",
    "mxc-jpeg",
    "vicodec",
    "wave5",
    "tegra-vde",
    "nvdec",
    "nvenc",
    "mtk-vcodec",
    "qcom-venus",
    "venus",
    "s5p-mfc",
    "exynos-gsc",
    "vim2m",
    "vivid-m2m",
    "decode",
    "encode",
    "-isp",
    "_isp",
    "stats",
    "params",
    "embedded",
    "-meta",
    "image_fx",
    "codec",
];

/// Names of CSI/HDMI receivers TapKVM captures from directly.
const RECEIVERS: &[&str] =
    &["tc358743", "unicam", "csi2_ch0", "hdmirx", "rkcif", "tegra", "vi-output", "mxc", "imx-capture", "sun6i-csi", "csi"];

pub fn list_video_nodes(sys_root: &Path) -> Vec<VideoNode> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(sys_root) else { return out };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.starts_with("video") || !n[5..].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let p = e.path();
        let read = |f: &str| std::fs::read_to_string(p.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
        let driver = std::fs::read_link(p.join("device/driver"))
            .ok()
            .and_then(|l| l.file_name().map(|f| f.to_string_lossy().into_owned()))
            .unwrap_or_default();
        out.push(VideoNode { dev: format!("/dev/{n}"), name: read("name"), driver, index: read("index").parse().unwrap_or(0) });
    }
    out.sort_by_key(|v| v.dev[10..].parse::<u32>().unwrap_or(u32::MAX));
    out
}

/// Can this node be an HDMI capture source? `None` = no; otherwise a rank
/// (higher is better): a CSI/HDMI receiver, then a USB grabber, then anything else.
pub fn capture_rank(v: &VideoNode) -> Option<u8> {
    let name = v.name.to_ascii_lowercase();
    let drv = v.driver.to_ascii_lowercase();
    if NOT_CAPTURE.iter().any(|x| drv.contains(x) || name.contains(x)) {
        return None;
    }
    // The second node of a USB camera/grabber is its metadata node; Pi 5's
    // rp1-cfe has many, only csi2_ch0 carries the picture.
    if (drv == "uvcvideo" && v.index != 0) || (drv.contains("cfe") && !name.contains("csi2_ch0")) {
        return None;
    }
    Some(if RECEIVERS.iter().any(|x| name.contains(x) || drv.contains(x)) {
        3
    } else if drv == "uvcvideo" {
        2
    } else {
        1
    })
}

#[cfg(any(target_os = "linux", test))] // the capture node is looked up on Linux only (lib.rs)
/// The capture node to use, from the machine's video nodes (D134).
pub fn pick_capture(nodes: &[VideoNode]) -> Option<String> {
    let mut best: Option<(u8, &VideoNode)> = None;
    for v in nodes {
        if let Some(r) = capture_rank(v)
            && best.is_none_or(|(b, _)| r > b)
        {
            best = Some((r, v));
        }
    }
    best.map(|(_, v)| v.dev.clone())
}

#[cfg(any(target_os = "linux", test))] // the capture node is looked up on Linux only (lib.rs)
/// `video.device`: "auto" (or empty) finds the capture node; a configured
/// node that is missing or is a codec/ISP node is replaced by the capture
/// node found, when there is one (D134). Anything else is kept as written.
pub fn resolve_device(configured: &str, sys_root: &Path) -> String {
    let nodes = list_video_nodes(sys_root);
    let found = pick_capture(&nodes);
    let c = configured.trim();
    if c.is_empty() || c == "auto" {
        return found.unwrap_or_else(|| "/dev/video0".into());
    }
    let unusable = match nodes.iter().find(|v| v.dev == c) {
        Some(v) => capture_rank(v).is_none(),
        None => c.starts_with("/dev/video") && !Path::new(c).exists(),
    };
    match found {
        Some(f) if unusable => f,
        _ => c.to_string(),
    }
}

/// Is the V4L2 H.264 encoder the Raspberry Pi's bcm2835-codec (D134)?
pub fn pi_codec() -> bool {
    static PI: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PI.get_or_init(|| pi_codec_in(Path::new(SYS_V4L)))
}

/// The same, under `sys_root` (a temporary tree in tests).
pub fn pi_codec_in(sys_root: &Path) -> bool {
    list_video_nodes(sys_root).iter().any(|v| v.driver == "bcm2835-codec")
}

/// Is a TC358743 bridge present (D134)? On non-Pi CSI receivers (Rockchip
/// rkcif, Jetson, i.MX, Allwinner) the video node's own name doesn't say so;
/// the bridge shows up as a subdevice.
pub fn has_tc358743(sys_root: &Path) -> bool {
    list_subdevs(sys_root).iter().any(|(_, n)| n.starts_with("tc358743"))
}

/// Pure decision: which nodes to use, from `--info` text and the subdev list.
pub fn pick_nodes(video: &str, info: &str, subdevs: &[(String, String)], media: Option<String>) -> Nodes {
    let mc = is_mc_centric(info);
    let bridge = subdevs.iter().find(|(_, n)| n.starts_with("tc358743"));
    // The CSI receiver entity: Pi (unicam, rp1-cfe csi2), Rockchip (rkcif,
    // rockchip-mipi-csi2), Jetson (nvcsi), i.MX (mxc/imx mipi-csi2),
    // Allwinner (sun6i-mipi-csi2) (D134).
    let receiver = subdevs.iter().find(|(_, n)| {
        n == "unicam"
            || n.starts_with("unicam ")
            || n == "csi2"
            || n.starts_with("csi2 ")
            || n.contains("cfe")
            || n.contains("mipi-csi")
            || n.contains("mipi_csi")
            || n.starts_with("rkcif")
            || n.starts_with("nvcsi")
            || n.contains("csis")
    });
    match (mc, bridge) {
        (true, Some((dev, name))) => Nodes {
            control: dev.clone(),
            mc: true,
            media,
            bridge_entity: Some(name.clone()),
            receiver_entity: receiver.map(|(_, n)| n.clone()),
        },
        _ => Nodes { control: video.to_string(), mc: false, media: None, bridge_entity: None, receiver_entity: None },
    }
}

/// Resolve (and cache) the nodes for `video`. Cheap after the first call.
pub async fn nodes(video: &str) -> Nodes {
    if let Some((v, n)) = NODES.lock().unwrap().as_ref()
        && v == video
    {
        return n.clone();
    }
    let info = info(video).await.unwrap_or_default();
    let sys = &sys_v4l();
    let n = pick_nodes(video, &info, &list_subdevs(sys), media_device_for(sys, video));
    if n.mc {
        tracing::info!(
            "capture is media-controller based: HDMI receiver control through {} ({}), media {}",
            n.control,
            n.bridge_entity.as_deref().unwrap_or("?"),
            n.media.as_deref().unwrap_or("?")
        );
    }
    // Only cache a successful probe; an unanswered --info may be a driver still loading.
    if !info.is_empty() {
        *NODES.lock().unwrap() = Some((video.to_string(), n.clone()));
    }
    n
}

/// Forget cached nodes (after a driver reload: subdev numbers may change).
pub fn forget_nodes() {
    *NODES.lock().unwrap() = None;
}

async fn control(dev: &str) -> String {
    if dev.starts_with("/dev/video") { nodes(dev).await.control } else { dev.to_string() }
}

/// `media-ctl -V` arguments that set UYVY `w`x`h` on the bridge's source pad and
/// the receiver's sink pad (MC-centric kernels only; the video node format is
/// set by GStreamer's caps).
pub fn media_format_args(n: &Nodes, w: u32, h: u32) -> Vec<Vec<String>> {
    let (Some(media), Some(bridge)) = (&n.media, &n.bridge_entity) else { return vec![] };
    let fmt = format!("[fmt:UYVY8_1X16/{w}x{h} field:none colorspace:srgb]");
    let mut v = vec![vec!["-d".into(), media.clone(), "-V".into(), format!("'{bridge}':0 {fmt}")]];
    if let Some(r) = &n.receiver_entity {
        v.push(vec!["-d".into(), media.clone(), "-V".into(), format!("'{r}':0 {fmt}")]);
    }
    v
}

/// On MC-centric kernels, propagate the source mode through the media graph.
/// Best effort: failures are logged, the pipeline then reports what is wrong.
pub async fn configure_media(video: &str, w: u32, h: u32) {
    let n = nodes(video).await;
    for args in media_format_args(&n, w, h) {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        match exec("media-ctl", &a, Duration::from_secs(3)).await {
            Ok((true, _, _)) => {}
            Ok((false, _, err)) => tracing::warn!("media-ctl {}: {}", args.join(" "), err.trim()),
            Err(e) if e.to_string().ends_with("timed out") => tracing::warn!("{e}"),
            Err(e) => tracing::warn!("media-ctl not runnable ({e}). Install v4l-utils"),
        }
    }
}

/// Driver/card info (`v4l2-ctl --info`), used for backend auto-detection.
pub async fn info(dev: &str) -> Option<String> {
    run(&["-d", dev, "--info"], Duration::from_secs(3)).await.ok().map(|(_, s)| s)
}

/// Current incoming HDMI timings, or `None` if there is no stable signal.
pub async fn query_dv_timings(dev: &str) -> anyhow::Result<Option<Timings>> {
    let dev = &control(dev).await;
    let dev = dev.as_str();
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

/// GStreamer colorimetry for a `Colorspace` line of `v4l2-ctl --get-fmt-video`.
pub fn parse_colorimetry(fmt: &str) -> Option<&'static str> {
    let line = fmt.lines().find(|l| l.trim_start().starts_with("Colorspace"))?;
    let v = line.split(':').nth(1)?.trim().to_ascii_lowercase();
    if v.starts_with("smpte 170m") || v.starts_with("rec. 601") {
        Some("bt601")
    } else if v.starts_with("rec. 709") {
        Some("bt709")
    } else {
        None
    }
}

/// GStreamer format name for the `Pixel Format` line of `--get-fmt-video`
/// (e.g. `Pixel Format      : 'NV16' (Y/UV 4:2:2)`). Only formats HDMI
/// receivers actually deliver; anything else → `None` (backend default).
pub fn parse_pixel_format(fmt: &str) -> Option<&'static str> {
    let line = fmt.lines().find(|l| l.trim_start().starts_with("Pixel Format"))?;
    let fourcc = line.split('\'').nth(1)?;
    Some(match fourcc {
        "UYVY" => "UYVY",
        "YUYV" => "YUY2",
        "NV12" => "NV12",
        "NV16" => "NV16",
        "NV24" => "NV24",
        "BGR3" => "BGR",
        "RGB3" => "RGB",
        _ => return None,
    })
}

/// How a USB grabber delivers a mode (D134): MJPEG (most grabbers; needs a
/// decoder) or raw video (YUYV/NV12 grabbers, and many at 720p and below).
/// From `v4l2-ctl --list-formats-ext`: the first format that offers exactly
/// `width`x`height`, preferring MJPEG (USB 2 can't carry raw 1080p), then raw.
pub fn uvc_format_for(list: &str, width: u32, height: u32) -> Option<&'static str> {
    let mut fmt: Option<&'static str> = None;
    let mut found: Vec<&'static str> = vec![];
    let want = format!("{width}x{height}");
    for l in list.lines() {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix('[').and_then(|r| r.split_once("]: '")).map(|(_, r)| r) {
            let four = rest.split('\'').next().unwrap_or("");
            fmt = match four {
                "MJPG" | "JPEG" => Some("MJPG"),
                "YUYV" => Some("YUY2"),
                "UYVY" => Some("UYVY"),
                "NV12" => Some("NV12"),
                "YU12" => Some("I420"),
                _ => None,
            };
        } else if let Some(size) = t.strip_prefix("Size: Discrete ")
            && size.trim() == want
            && let Some(f) = fmt
            && !found.contains(&f)
        {
            found.push(f);
        }
    }
    found.iter().find(|f| **f == "MJPG").or(found.first()).copied()
}

pub async fn uvc_format(dev: &str, width: u32, height: u32) -> Option<&'static str> {
    match run(&["-d", dev, "--list-formats-ext"], Duration::from_secs(3)).await {
        Ok((true, text)) => uvc_format_for(&text, width, height),
        _ => None,
    }
}

/// What the capture node currently delivers (read after the timings are set).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureFormat {
    pub pixel: Option<&'static str>,
    pub colorimetry: Option<&'static str>,
}

pub async fn capture_format(dev: &str) -> CaptureFormat {
    match run(&["-d", dev, "--get-fmt-video"], Duration::from_secs(3)).await {
        Ok((true, text)) => CaptureFormat { pixel: parse_pixel_format(&text), colorimetry: parse_colorimetry(&text) },
        _ => CaptureFormat::default(),
    }
}

/// Lock the receiver to the detected timings (required before streaming).
pub async fn set_dv_timings_from_query(dev: &str) -> anyhow::Result<()> {
    let dev = &control(dev).await;
    let dev = dev.as_str();
    let (ok, text) = run(&["-d", dev, "--set-dv-bt-timings", "query"], Duration::from_secs(3)).await?;
    anyhow::ensure!(ok, "set-dv-bt-timings failed: {}", text.trim());
    Ok(())
}

/// Write an EDID hex file. The source sees a hot-plug and re-negotiates.
/// Checksums are computed by `edid.rs` (v4l2-ctl 1.30, on Trixie, no longer
/// has `--fix-edid-checksums`).
pub async fn set_edid(dev: &str, file: &Path) -> anyhow::Result<()> {
    let dev = &control(dev).await;
    let dev = dev.as_str();
    let arg = format!("--set-edid=file={},format=hex", file.display());
    let (ok, text) = run(&["-d", dev, &arg], Duration::from_secs(5)).await?;
    anyhow::ensure!(ok, "set-edid failed: {}", text.trim());
    Ok(())
}

/// Remove the EDID (source sees "unplugged"). Used as part of a forced rescan.
pub async fn clear_edid(dev: &str) -> anyhow::Result<()> {
    let dev = &control(dev).await;
    let dev = dev.as_str();
    let _ = run(&["-d", dev, "--clear-edid"], Duration::from_secs(5)).await?;
    Ok(())
}

/// Read an integer V4L2 control (e.g. `audio_present`, `audio_sampling_rate`).
pub async fn get_ctrl(dev: &str, name: &str) -> Option<i64> {
    let dev = &control(dev).await;
    let dev = dev.as_str();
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
    fn the_pi_codec_is_found_by_its_driver() {
        let d = crate::testtmp::dir("pi-codec");
        let _ = std::fs::remove_dir_all(&d);
        assert!(!pi_codec_in(&d), "no folder");
        std::fs::create_dir_all(d.join("video0")).unwrap();
        std::fs::write(d.join("video0/name"), "unicam-image\n").unwrap();
        assert!(!pi_codec_in(&d), "a capture node only");
        #[cfg(unix)]
        {
            std::fs::create_dir_all(d.join("video10/device")).unwrap();
            std::os::unix::fs::symlink("/sys/bus/platform/drivers/bcm2835-codec", d.join("video10/device/driver")).unwrap();
            assert!(pi_codec_in(&d), "the codec's node");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `v4l2-ctl --get-fmt-video` on the Pi Zero W (Trixie) with a 720p60 source.
    const PI_FMT: &str = "Format Video Capture:\n\tWidth/Height      : 1280/720\n\tPixel Format      : 'UYVY' (UYVY 4:2:2)\n\tField             : None\n\tBytes per Line    : 2560\n\tSize Image        : 1843200\n\tColorspace        : SMPTE 170M\n\tTransfer Function : Default (maps to Rec. 709)\n";

    /// D134: raw-video grabbers work, MJPEG stays first where both exist.
    #[test]
    fn usb_grabbers_in_mjpeg_or_raw() {
        const BOTH: &str = "ioctl: VIDIOC_ENUM_FMT\n\tType: Video Capture\n\n\t[0]: 'MJPG' (Motion-JPEG, compressed)\n\t\tSize: Discrete 1920x1080\n\t\t\tInterval: Discrete 0.017s (60.000 fps)\n\t\tSize: Discrete 1280x720\n\t[1]: 'YUYV' (YUYV 4:2:2)\n\t\tSize: Discrete 1280x720\n\t\t\tInterval: Discrete 0.100s (10.000 fps)\n\t\tSize: Discrete 640x480\n";
        assert_eq!(uvc_format_for(BOTH, 1920, 1080), Some("MJPG"));
        assert_eq!(uvc_format_for(BOTH, 1280, 720), Some("MJPG"), "MJPEG first: raw 720p only at 10 fps on USB 2");
        assert_eq!(uvc_format_for(BOTH, 640, 480), Some("YUY2"));
        assert_eq!(uvc_format_for(BOTH, 800, 600), None);
        const NV12: &str = "\t[0]: 'NV12' (Y/UV 4:2:0)\n\t\tSize: Discrete 1920x1080\n";
        assert_eq!(uvc_format_for(NV12, 1920, 1080), Some("NV12"));
    }

    fn node(dev: &str, name: &str, driver: &str, index: u32) -> VideoNode {
        VideoNode { dev: dev.into(), name: name.into(), driver: driver.into(), index }
    }

    /// D134: the capture node is found among codecs and ISPs on every board.
    #[test]
    fn the_capture_node_is_found_among_codecs_and_isps() {
        // A Pi Zero W as it really lists itself.
        let pi = vec![
            node("/dev/video0", "unicam-image", "unicam", 0),
            node("/dev/video10", "bcm2835-codec-decode", "bcm2835-codec", 0),
            node("/dev/video11", "bcm2835-codec-encode", "bcm2835-codec", 0),
            node("/dev/video13", "bcm2835-isp-output0", "bcm2835-isp", 0),
            node("/dev/video16", "bcm2835-isp-stats2", "bcm2835-isp", 3),
        ];
        assert_eq!(pick_capture(&pi).as_deref(), Some("/dev/video0"));
        // Rockchip: video0 is the decoder, a USB grabber is video2 (+ its metadata node).
        let rk = vec![
            node("/dev/video0", "rkvdec", "rkvdec", 0),
            node("/dev/video1", "rockchip,rk3568-vepu-enc", "hantro-vpu", 0),
            node("/dev/video2", "USB3.0 Capture: USB3.0 Capture", "uvcvideo", 0),
            node("/dev/video3", "USB3.0 Capture: USB3.0 Capture", "uvcvideo", 1),
        ];
        assert_eq!(pick_capture(&rk).as_deref(), Some("/dev/video2"));
        // RK3588 HDMI input beats a USB grabber.
        let rk5 = vec![node("/dev/video1", "USB Video", "uvcvideo", 0), node("/dev/video20", "stream_hdmirx", "snps_hdmirx", 0)];
        assert_eq!(pick_capture(&rk5).as_deref(), Some("/dev/video20"));
        // Pi 5: only rp1-cfe's csi2_ch0.
        let pi5 = vec![
            node("/dev/video0", "rp1-cfe-csi2_ch0", "rp1-cfe", 0),
            node("/dev/video1", "rp1-cfe-csi2_ch1", "rp1-cfe", 1),
            node("/dev/video4", "rp1-cfe-fe_image0", "rp1-cfe", 4),
            node("/dev/video20", "pispbe-input", "pispbe", 0),
        ];
        assert_eq!(pick_capture(&pi5).as_deref(), Some("/dev/video0"));
        // Nothing usable.
        assert_eq!(pick_capture(&[node("/dev/video0", "cedrus", "cedrus", 0)]), None);
    }

    #[test]
    fn a_configured_device_is_kept_unless_it_cannot_capture() {
        let d = crate::testtmp::dir("v4l-resolve");
        for (n, name, drv, idx) in [("video0", "rkvdec", "rkvdec", "0"), ("video2", "USB Video", "uvcvideo", "0")] {
            std::fs::create_dir_all(d.join(n).join("device")).unwrap();
            std::fs::create_dir_all(d.join("drivers").join(drv)).unwrap();
            std::fs::write(d.join(n).join("name"), format!("{name}\n")).unwrap();
            std::fs::write(d.join(n).join("index"), idx).unwrap();
            std::os::unix::fs::symlink(d.join("drivers").join(drv), d.join(n).join("device/driver")).unwrap();
        }
        assert_eq!(resolve_device("auto", &d), "/dev/video2");
        assert_eq!(resolve_device("", &d), "/dev/video2");
        assert_eq!(resolve_device("/dev/video0", &d), "/dev/video2", "a decoder node is replaced");
        assert_eq!(resolve_device("/dev/video2", &d), "/dev/video2");
        assert_eq!(
            resolve_device("/dev/v4l/by-id/usb-grabber-video-index0", &d),
            "/dev/v4l/by-id/usb-grabber-video-index0",
            "a stable link is kept"
        );
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(resolve_device("auto", &d), "/dev/video0", "nothing found: the old default");
    }

    #[test]
    fn colorimetry_from_the_capture_format() {
        assert_eq!(parse_colorimetry(PI_FMT), Some("bt601"));
        assert_eq!(parse_colorimetry(&PI_FMT.replace("SMPTE 170M", "Rec. 709")), Some("bt709"));
        // Unknown or missing: leave it to GStreamer.
        assert_eq!(parse_colorimetry(&PI_FMT.replace("SMPTE 170M", "sRGB")), None);
        assert_eq!(parse_colorimetry("garbage"), None);
    }

    #[test]
    fn pixel_format_from_the_capture_format() {
        assert_eq!(parse_pixel_format(PI_FMT), Some("UYVY"));
        // Rockchip hdmirx typically reports NV16 or BGR3.
        assert_eq!(parse_pixel_format("\tPixel Format      : 'NV16' (Y/UV 4:2:2)"), Some("NV16"));
        assert_eq!(parse_pixel_format("\tPixel Format      : 'BGR3' (24-bit BGR 8-8-8)"), Some("BGR"));
        assert_eq!(parse_pixel_format("\tPixel Format      : 'MJPG' (Motion-JPEG)"), None);
    }

    #[test]
    fn parses_query_output() {
        let out = "\tActive width: 1920\n\tActive height: 1080\n\tTotal width: 2200\n\tTotal height: 1125\n\tFrame format: progressive\n\tPolarities: +vsync +hsync\n\tPixelclock: 74250000 Hz (30.00 frames per second)\n";
        assert_eq!(parse_timings(out), Some(Timings { width: 1920, height: 1080, fps: 30 }));
        let p25 = out.replace("30.00", "25.00");
        assert_eq!(parse_timings(&p25).unwrap().fps, 25);
        assert_eq!(parse_timings("VIDIOC_QUERY_DV_TIMINGS: failed: No link has been severed"), None);
        assert_eq!(parse_timings("Active width: 0\nActive height: 0\n"), None);
    }

    const INFO_LEGACY: &str = "Driver Info:\n\tDriver name      : unicam\n\tCard type        : unicam\n\tCapabilities     : 0xa5a00001\n\t\tVideo Capture\n\t\tI/O MC\n\t\tDevice Capabilities\n\tDevice Caps      : 0x25200001\n\t\tVideo Capture\n\t\tRead/Write\n\t\tStreaming\n\t\tExtended Pix Format\n";
    const INFO_MC: &str = "Driver Info:\n\tDriver name      : unicam\n\tCard type        : unicam-image\n\tCapabilities     : 0xa4a00001\n\t\tVideo Capture\n\t\tI/O MC\n\tDevice Caps      : 0x24a00001\n\t\tVideo Capture\n\t\tStreaming\n\t\tExtended Pix Format\n\t\tI/O MC\n";

    fn subdevs() -> Vec<(String, String)> {
        vec![("/dev/v4l-subdev0".into(), "unicam".into()), ("/dev/v4l-subdev1".into(), "tc358743 10-000f".into())]
    }

    #[test]
    fn mc_detection_looks_only_at_the_node_caps() {
        // The driver-wide caps list "I/O MC" on both; only the node's Device Caps decide.
        assert!(!is_mc_centric(INFO_LEGACY));
        assert!(is_mc_centric(INFO_MC));
        assert!(!is_mc_centric(""));
    }

    #[test]
    fn legacy_kernels_keep_everything_on_the_video_node() {
        let n = pick_nodes("/dev/video0", INFO_LEGACY, &subdevs(), Some("/dev/media0".into()));
        assert_eq!(n.control, "/dev/video0");
        assert!(!n.mc);
        assert!(media_format_args(&n, 1920, 1080).is_empty());
    }

    #[test]
    fn mc_kernels_use_the_bridge_subdev_and_media_ctl() {
        let n = pick_nodes("/dev/video0", INFO_MC, &subdevs(), Some("/dev/media1".into()));
        assert_eq!(n.control, "/dev/v4l-subdev1");
        assert!(n.mc);
        assert_eq!(n.bridge_entity.as_deref(), Some("tc358743 10-000f"));
        assert_eq!(n.receiver_entity.as_deref(), Some("unicam"));
        let a = media_format_args(&n, 1280, 720);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0], ["-d", "/dev/media1", "-V", "'tc358743 10-000f':0 [fmt:UYVY8_1X16/1280x720 field:none colorspace:srgb]"]);
        assert_eq!(a[1][3], "'unicam':0 [fmt:UYVY8_1X16/1280x720 field:none colorspace:srgb]");
    }

    #[test]
    fn mc_without_a_bridge_subdev_falls_back_to_the_video_node() {
        let n = pick_nodes("/dev/video0", INFO_MC, &[], None);
        assert_eq!(n.control, "/dev/video0");
        assert!(!n.mc);
    }

    #[test]
    fn sysfs_scan_finds_subdevs_and_media_device() {
        let d = crate::testtmp::dir("v4l");
        let _ = std::fs::remove_dir_all(&d);
        for (node, name) in [("v4l-subdev0", "unicam\n"), ("v4l-subdev1", "tc358743 10-000f\n"), ("video0", "unicam-image\n")] {
            std::fs::create_dir_all(d.join(node)).unwrap();
            std::fs::write(d.join(node).join("name"), name).unwrap();
        }
        std::fs::create_dir_all(d.join("video0/device/media0")).unwrap();
        std::fs::create_dir_all(d.join("video0/device/mediatype")).unwrap();
        assert_eq!(list_subdevs(&d), subdevs());
        assert_eq!(media_device_for(&d, "/dev/video0").as_deref(), Some("/dev/media0"));
        assert_eq!(media_device_for(&d, "/dev/video9"), None);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
