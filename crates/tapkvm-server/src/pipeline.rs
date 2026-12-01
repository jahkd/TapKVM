//! GStreamer pipeline templates (DECISIONS.md D5).
//!
//! The server never links GStreamer. It runs `gst-launch-1.0 -q <pipeline>` and
//! reads the encoded output from the child's stdout:
//! * video: H.264 Annex-B byte stream (one access unit per buffer),
//! * audio: Opus in Ogg.
//!
//! This keeps `tapkvm-server` a single static binary on every platform; what
//! differs per platform is just the pipeline text built here. Run
//! `tapkvm-server pipeline --print` to see the exact command for your machine.

use crate::config::Config;
use crate::quality::{Level, SourceMode};
use std::process::Stdio;
use tokio::process::{Child, Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// TC358743 HDMI-to-CSI bridge (C790/C779/B101) on a Raspberry Pi.
    Tc358743,
    /// USB (UVC) HDMI capture dongle, MJPEG output.
    Uvc,
    /// macOS AVFoundation device.
    Avf,
    /// Windows Media Foundation device.
    Mf,
    /// Moving test pattern + test tone (development, demos, CI).
    Test,
}

impl Backend {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "tc358743" => Self::Tc358743,
            "uvc" => Self::Uvc,
            "avf" => Self::Avf,
            "mf" => Self::Mf,
            "test" => Self::Test,
            _ => return None,
        })
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Tc358743 => "tc358743",
            Self::Uvc => "uvc",
            Self::Avf => "avf",
            Self::Mf => "mf",
            Self::Test => "test",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    /// Raspberry Pi (Zero/1/2/3/4) VideoCore hardware encoder.
    V4l2,
    X264,
    OpenH264,
    /// macOS VideoToolbox.
    VtEnc,
    /// Windows Media Foundation.
    Mf,
}

impl Encoder {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "v4l2" => Self::V4l2,
            "x264" => Self::X264,
            "openh264" => Self::OpenH264,
            "vtenc" => Self::VtEnc,
            "mf" => Self::Mf,
            _ => return None,
        })
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::V4l2 => "v4l2",
            Self::X264 => "x264",
            Self::OpenH264 => "openh264",
            Self::VtEnc => "vtenc",
            Self::Mf => "mf",
        }
    }
    fn element(&self) -> &'static str {
        match self {
            Self::V4l2 => "v4l2h264enc",
            Self::X264 => "x264enc",
            Self::OpenH264 => "openh264enc",
            Self::VtEnc => "vtenc_h264",
            Self::Mf => "mfh264enc",
        }
    }
}

pub fn gst_inspect_path(cfg: &Config) -> String {
    cfg.video.gst_launch.replace("gst-launch-1.0", "gst-inspect-1.0")
}

/// Is a GStreamer element installed?
pub async fn element_exists(cfg: &Config, element: &str) -> bool {
    Command::new(gst_inspect_path(cfg))
        .args(["--exists", element])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

pub async fn detect_backend(cfg: &Config) -> Backend {
    if let Some(b) = Backend::parse(&cfg.video.backend) {
        return b;
    }
    if cfg!(target_os = "macos") {
        return Backend::Avf;
    }
    if cfg!(target_os = "windows") {
        return Backend::Mf;
    }
    if std::path::Path::new(&cfg.video.device).exists()
        && let Some(info) = crate::v4l2::info(&cfg.video.device).await
    {
        let i = info.to_ascii_lowercase();
        if i.contains("unicam") || i.contains("tc358743") || i.contains("rp1-cfe") || i.contains("rp1_cfe") {
            return Backend::Tc358743;
        }
        return Backend::Uvc;
    }
    tracing::warn!("no capture device at {}; using the test pattern backend", cfg.video.device);
    Backend::Test
}

pub async fn detect_encoder(cfg: &Config) -> Encoder {
    if let Some(e) = Encoder::parse(&cfg.video.encoder) {
        return e;
    }
    let mut order = vec![];
    if cfg!(target_os = "macos") {
        order.push(Encoder::VtEnc);
    }
    if cfg!(target_os = "windows") {
        order.push(Encoder::Mf);
    }
    if cfg!(target_os = "linux") {
        order.push(Encoder::V4l2);
    }
    order.extend([Encoder::X264, Encoder::OpenH264]);
    for e in order {
        if element_exists(cfg, e.element()).await {
            return e;
        }
    }
    tracing::error!("no H.264 encoder found (install gstreamer1.0-plugins-good/ugly/bad); trying x264enc anyway");
    Encoder::X264
}

/// Everything needed to build one video pipeline.
#[derive(Debug, Clone)]
pub struct VideoParams {
    pub backend: Backend,
    pub encoder: Encoder,
    pub device: String,
    pub src: SourceMode,
    pub level: Level,
    pub keyframe_interval_s: u32,
    pub zero_copy: bool,
    /// Test backend: draw a running clock (needs GStreamer's pango plugin, which
    /// minimal installs lack — detected at startup with `element_exists("timeoverlay")`).
    pub test_overlay: bool,
}

/// Build `gst-launch-1.0` arguments for the video pipeline.
pub fn video_args(p: &VideoParams) -> Vec<String> {
    let mut a: Vec<String> = vec!["-q".into()];
    let mut add = |s: &str| a.extend(s.split(' ').filter(|x| !x.is_empty()).map(String::from));
    let l = p.level;
    let src = p.src;
    let pi_hw = p.encoder == Encoder::V4l2;

    // ---- source
    match p.backend {
        Backend::Test => {
            // Produced directly at the level's size/rate: nothing to scale.
            add(&format!(
                "videotestsrc is-live=true pattern=ball background-color=0xff202040 ! video/x-raw,width={},height={},framerate={}/1",
                l.width, l.height, l.fps
            ));
            if p.test_overlay {
                add("! timeoverlay halignment=left valignment=top shaded-background=true");
            }
        }
        Backend::Tc358743 => {
            let io = if p.zero_copy { "io-mode=dmabuf" } else { "io-mode=auto" };
            add(&format!(
                "v4l2src device={} {io} ! video/x-raw,format=UYVY,width={},height={},framerate={}/1",
                p.device, src.width, src.height, src.fps
            ));
        }
        Backend::Uvc => add(&format!(
            "v4l2src device={} ! image/jpeg,width={},height={},framerate={}/1 ! jpegdec",
            p.device, src.width, src.height, src.fps
        )),
        Backend::Avf => add(&format!(
            "avfvideosrc device-index={} ! video/x-raw,width={},height={},framerate={}/1",
            p.device.parse::<u32>().unwrap_or(0),
            src.width,
            src.height,
            src.fps
        )),
        Backend::Mf => add(&format!(
            "mfvideosrc device-index={} ! video/x-raw,width={},height={},framerate={}/1",
            p.device.parse::<u32>().unwrap_or(0),
            src.width,
            src.height,
            src.fps
        )),
    }

    if p.backend != Backend::Test {
        // ---- frame rate reduction (cheap: just drops buffers)
        if l.fps < src.fps {
            add(&format!("! videorate drop-only=true ! video/x-raw,framerate={}/1", l.fps));
        }
        // ---- scaling
        if (l.width, l.height) != (src.width, src.height) {
            if pi_hw {
                // ISP hardware scaler on the Pi.
                add(&format!("! v4l2convert ! video/x-raw,width={},height={}", l.width, l.height));
            } else {
                add(&format!("! videoscale ! video/x-raw,width={},height={}", l.width, l.height));
            }
        }
    }

    // ---- encoder
    let kf = (p.keyframe_interval_s.max(1) * l.fps.max(1)).max(1);
    let kbps = l.bitrate_kbps;
    match p.encoder {
        Encoder::V4l2 => {
            let oio = if p.zero_copy && p.backend == Backend::Tc358743 { "output-io-mode=dmabuf-import" } else { "" };
            add(&format!(
                "! v4l2h264enc {oio} extra-controls=controls,video_bitrate={},video_bitrate_mode=1,h264_i_frame_period={kf},repeat_sequence_header=1,h264_profile=4,h264_level=11 ! video/x-h264,level=(string)4,profile=high",
                kbps * 1000
            ));
        }
        Encoder::X264 => add(&format!(
            "! videoconvert ! video/x-raw,format=I420 ! x264enc tune=zerolatency speed-preset=ultrafast bitrate={kbps} vbv-buf-capacity=500 key-int-max={kf} bframes=0 byte-stream=true aud=true"
        )),
        Encoder::OpenH264 => add(&format!(
            "! videoconvert ! video/x-raw,format=I420 ! openh264enc bitrate={} gop-size={kf} rate-control=bitrate complexity=low",
            kbps * 1000
        )),
        Encoder::VtEnc => add(&format!(
            "! videoconvert ! vtenc_h264 realtime=true allow-frame-reordering=false bitrate={kbps} max-keyframe-interval={kf}"
        )),
        Encoder::Mf => add(&format!("! videoconvert ! mfh264enc low-latency=true bitrate={kbps} gop-size={kf}")),
    }

    add("! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au ! fdsink fd=1 sync=false");
    a
}

/// Where audio comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioSource {
    Alsa(String),
    TestTone,
}

pub fn audio_args(src: &AudioSource, bitrate: u32) -> Vec<String> {
    let mut a: Vec<String> = vec!["-q".into()];
    let mut add = |s: &str| a.extend(s.split(' ').filter(|x| !x.is_empty()).map(String::from));
    match src {
        AudioSource::Alsa(dev) => add(&format!("alsasrc device={dev} buffer-time=200000 latency-time=20000 do-timestamp=true")),
        AudioSource::TestTone => add("audiotestsrc is-live=true wave=sine freq=440 volume=0.1"),
    }
    add(&format!(
        "! audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2 ! opusenc bitrate={bitrate} frame-size=20 ! oggmux max-delay=20000000 max-page-delay=20000000 ! fdsink fd=1 sync=false"
    ));
    a
}

/// Spawn `gst-launch-1.0` with stdout (media) and stderr (diagnostics) piped.
pub fn spawn(cfg: &Config, args: &[String]) -> std::io::Result<Child> {
    Command::new(&cfg.video.gst_launch)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
}

/// Shell-quoted command line, for logs and `tapkvm-server pipeline --print`.
pub fn command_line(cfg: &Config, args: &[String]) -> String {
    let mut s = cfg.video.gst_launch.clone();
    for a in args {
        s.push(' ');
        if a.contains(['(', ')', ' ', ';', '&']) {
            s.push_str(&format!("'{a}'"));
        } else {
            s.push_str(a);
        }
    }
    s
}

/// Find the TC358743 I2S capture card in `/proc/asound/cards`.
pub fn find_hdmi_alsa_card() -> Option<String> {
    let cards = std::fs::read_to_string("/proc/asound/cards").ok()?;
    find_card_in(&cards)
}

fn find_card_in(cards: &str) -> Option<String> {
    for line in cards.lines() {
        let l = line.to_ascii_lowercase();
        if l.contains("tc358743") || l.contains("hdmi-in") || l.contains("hdmiin") || l.contains("c790") {
            // " 1 [tc358743       ]: simple-card - tc358743"
            let id = line.split('[').nth(1)?.split(']').next()?.trim();
            return Some(format!("hw:CARD={id},DEV=0"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(backend: Backend, encoder: Encoder, level: Level) -> VideoParams {
        VideoParams {
            backend,
            encoder,
            device: "/dev/video0".into(),
            src: SourceMode { width: 1920, height: 1080, fps: 30 },
            level,
            keyframe_interval_s: 1,
            zero_copy: true,
            test_overlay: true,
        }
    }

    #[test]
    fn pi_native_pipeline() {
        let l = Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 };
        let a = video_args(&params(Backend::Tc358743, Encoder::V4l2, l)).join(" ");
        assert!(a.contains("v4l2src device=/dev/video0 io-mode=dmabuf"));
        assert!(a.contains("video_bitrate=6000000"));
        assert!(a.contains("h264_i_frame_period=30"));
        assert!(!a.contains("v4l2convert"), "no scaling at native size");
        assert!(a.ends_with("fdsink fd=1 sync=false"));
    }

    #[test]
    fn pi_720p_uses_hw_scaler() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 3000 };
        let a = video_args(&params(Backend::Tc358743, Encoder::V4l2, l)).join(" ");
        assert!(a.contains("v4l2convert ! video/x-raw,width=1280,height=720"));
    }

    #[test]
    fn pc_test_pipeline_and_fps_drop() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 2000 };
        let a = video_args(&params(Backend::Test, Encoder::X264, l)).join(" ");
        assert!(a.contains("videotestsrc"));
        assert!(a.contains("x264enc"));
        assert!(a.contains("bitrate=2000"));
        let mut p = params(Backend::Uvc, Encoder::X264, l);
        p.src.fps = 60;
        let a = video_args(&p).join(" ");
        assert!(a.contains("videorate drop-only=true ! video/x-raw,framerate=30/1"));
        assert!(a.contains("videoscale"));
    }

    #[test]
    fn audio_and_cards() {
        let a = audio_args(&AudioSource::Alsa("hw:CARD=tc358743,DEV=0".into()), 96000).join(" ");
        assert!(a.contains("alsasrc device=hw:CARD=tc358743,DEV=0"));
        assert!(a.contains("opusenc bitrate=96000"));
        let cards = " 0 [vc4hdmi        ]: vc4-hdmi - vc4-hdmi\n 1 [tc358743       ]: simple-card - tc358743\n";
        assert_eq!(find_card_in(cards).as_deref(), Some("hw:CARD=tc358743,DEV=0"));
        assert_eq!(find_card_in(" 0 [Headphones ]: bcm2835\n"), None);
    }
}
