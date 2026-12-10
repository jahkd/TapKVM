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
    /// TC358743 HDMI-to-CSI bridge (C790/C779/B101) on a Raspberry Pi. TapKVM
    /// writes its own EDID (D45) and captures UYVY.
    Tc358743,
    /// An SoC's built-in HDMI receiver driven through V4L2 DV timings, e.g. the
    /// Rockchip RK3588 `hdmirx` (Radxa Rock 5B, Orange Pi 5 Plus). Like the
    /// TC358743 it reports the incoming mode, but it keeps the board's own EDID
    /// (these receivers accept up to 4K) and captures in whatever pixel format
    /// the driver reports (NV12/NV16/NV24/BGR…). Not yet tested on hardware.
    HdmiRx,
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
            "hdmirx" => Self::HdmiRx,
            "uvc" => Self::Uvc,
            "avf" => Self::Avf,
            "mf" => Self::Mf,
            "test" => Self::Test,
            _ => return None,
        })
    }
    /// HDMI receivers that report the incoming mode through V4L2 DV timings
    /// (query + set before streaming), as opposed to USB grabbers that just
    /// offer fixed modes.
    pub fn uses_dv_timings(&self) -> bool {
        matches!(self, Self::Tc358743 | Self::HdmiRx)
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Tc358743 => "tc358743",
            Self::HdmiRx => "hdmirx",
            Self::Uvc => "uvc",
            Self::Avf => "avf",
            Self::Mf => "mf",
            Self::Test => "test",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    /// A V4L2 memory-to-memory H.264 encoder: the Raspberry Pi (Zero/1/2/3/4)
    /// VideoCore encoder, and other SoCs' stateful encoders that GStreamer
    /// registers as `v4l2h264enc` (the first such device).
    V4l2,
    /// Rockchip MPP hardware encoder (`mpph264enc` from gstreamer-rockchip, on
    /// Rockchip vendor images: RK3588/RK3568/RK3566 boards from Radxa, Orange Pi,
    /// Pine64…). Not yet tested on hardware.
    Mpp,
    /// NVIDIA Jetson (ARM) hardware encoder, `nvv4l2h264enc` from L4T/DeepStream.
    /// Needs frames in NVMM memory, so `nvvidconv` goes in front. Untested.
    Jetson,
    /// NXP i.MX 8M Plus VPU (`vpuenc_h264`, NXP's imx-gst plugins). Untested.
    ImxVpu,
    /// NVIDIA desktop/workstation GPUs: NVENC (`nvh264enc`, GStreamer nvcodec).
    /// Tested on an RTX 4070 SUPER (D48).
    Nvenc,
    /// VA-API (`vah264enc`, GStreamer `va`): AMD Radeon (Mesa radeonsi) and
    /// Intel (iHD) GPUs. Tested on AMD Raphael graphics (D48).
    Va,
    /// VA-API low-power encoder (`vah264lpenc`): newer Intel GPUs expose only
    /// this one. Same options as `Va`.
    VaLp,
    /// Intel Quick Sync through oneVPL (`qsvh264enc`). Untested; after VA-API.
    Qsv,
    /// Vulkan Video (`vulkanh264enc`). **Experimental, never chosen
    /// automatically**: with GStreamer 1.28 on an RTX 4070 it ignored the bitrate
    /// (~20 Mbit/s for a 6 Mbit/s target) and crashed at end of stream (D48).
    Vulkan,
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
            "mpp" => Self::Mpp,
            "jetson" => Self::Jetson,
            "imx" => Self::ImxVpu,
            "nvenc" => Self::Nvenc,
            "va" => Self::Va,
            "valp" => Self::VaLp,
            "qsv" => Self::Qsv,
            "vulkan" => Self::Vulkan,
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
            Self::Mpp => "mpp",
            Self::Jetson => "jetson",
            Self::ImxVpu => "imx",
            Self::Nvenc => "nvenc",
            Self::Va => "va",
            Self::VaLp => "valp",
            Self::Qsv => "qsv",
            Self::Vulkan => "vulkan",
            Self::X264 => "x264",
            Self::OpenH264 => "openh264",
            Self::VtEnc => "vtenc",
            Self::Mf => "mf",
        }
    }
    /// Encoders backed by dedicated hardware (cheap on the CPU, but specific to
    /// a chip and its firmware — the first thing to rule out when they fail).
    pub fn is_hardware(&self) -> bool {
        !matches!(self, Self::X264 | Self::OpenH264)
    }
    /// Hardware that encodes 1080p60 with room to spare (everything except the
    /// Raspberry Pi's VideoCore encoder, which tops out at 1080p30, and the
    /// software encoders on a Pi-class CPU). Used by `input::fps_cap_1080`.
    pub fn does_1080p60(&self) -> bool {
        self.is_hardware() && *self != Self::V4l2
    }
    /// GStreamer element name; `detect_encoder` checks it is installed.
    pub fn element(&self) -> &'static str {
        match self {
            Self::V4l2 => "v4l2h264enc",
            Self::Mpp => "mpph264enc",
            Self::Jetson => "nvv4l2h264enc",
            Self::ImxVpu => "vpuenc_h264",
            Self::Nvenc => "nvh264enc",
            Self::Va => "vah264enc",
            Self::VaLp => "vah264lpenc",
            Self::Qsv => "qsvh264enc",
            Self::Vulkan => "vulkanh264enc",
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
        // Rockchip: "snps_hdmirx" (mainline) / "rk_hdmirx" (vendor kernels).
        if i.contains("hdmirx") {
            return Backend::HdmiRx;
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
        // Hardware first. GStreamer only registers these elements when a matching
        // device exists (no `v4l2h264enc` on a Pi 5, which has no encoder), so
        // "installed" also means "this board has one".
        // SoC video engines first (only present on their boards), then PC GPUs:
        // NVIDIA's dedicated encoder, then VA-API (AMD/Intel), then Quick Sync.
        // Vulkan is left out on purpose (experimental, D48): set it explicitly.
        order.extend([
            Encoder::V4l2,
            Encoder::Mpp,
            Encoder::Jetson,
            Encoder::ImxVpu,
            Encoder::Nvenc,
            Encoder::Va,
            Encoder::VaLp,
            Encoder::Qsv,
        ]);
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
    /// GStreamer pixel format the capture device delivers (`UYVY`, `NV12`…),
    /// read from it at each start for `HdmiRx`; `None` = the backend default.
    pub pixel_format: Option<&'static str>,
    /// GStreamer colorimetry the capture device insists on (`bt601`, `bt709`),
    /// read from it at each start; `None` leaves it to negotiation.
    pub colorimetry: Option<&'static str>,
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
        Backend::Tc358743 | Backend::HdmiRx => {
            let io = if p.zero_copy { "io-mode=dmabuf" } else { "io-mode=auto" };
            // The TC358743 reports a fixed colorimetry (BT.601 for 720p on the
            // Zero W); left open, GStreamer may pick the encoder's preference and
            // v4l2src fails with "Device wants bt601 colorimetry".
            let color = p.colorimetry.map(|c| format!(",colorimetry={c}")).unwrap_or_default();
            add(&format!(
                "v4l2src device={} {io} ! video/x-raw,format={},width={},height={},framerate={}/1{color}",
                p.device,
                p.pixel_format.unwrap_or("UYVY"),
                src.width,
                src.height,
                src.fps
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
            // Profile and level go only in the output caps: GStreamer 1.26 sets them
            // from there, and without a level it picks one the Pi firmware rejects.
            // No `video_bitrate_mode=1` (CBR): on the Zero W (Trixie, kernel 6.18)
            // the encoder refuses to start with it ("Failed enabling i/p port, ret
            // -3"); the default VBR still targets `video_bitrate`. Found on hardware.
            let oio = if p.zero_copy && p.backend == Backend::Tc358743 { "output-io-mode=dmabuf-import" } else { "" };
            add(&format!(
                "! v4l2h264enc {oio} extra-controls=controls,video_bitrate={},h264_i_frame_period={kf},repeat_sequence_header=1 ! video/x-h264,level=(string)4,profile=high",
                kbps * 1000
            ));
        }
        // Only the essentials, so older gstreamer-rockchip builds accept it:
        // `bps` target, `gop` keyframe interval. h264parse below repeats SPS/PPS.
        Encoder::Mpp => add(&format!("! mpph264enc bps={} gop={kf}", kbps * 1000)),
        // PC GPU encoders take NV12; videoconvert turns UYVY/I420 into it on the CPU
        // (cheap next to the encode). Options are the ones verified on real
        // hardware or documented for the element; an unknown one would make
        // gst-launch fail, so nothing optional is set.
        Encoder::Nvenc => {
            add(&format!("! videoconvert ! video/x-raw,format=NV12 ! nvh264enc bitrate={kbps} gop-size={kf} zerolatency=true"))
        }
        Encoder::Va | Encoder::VaLp => add(&format!(
            "! videoconvert ! video/x-raw,format=NV12 ! {} bitrate={kbps} key-int-max={kf} b-frames=0 rate-control=vbr",
            p.encoder.element()
        )),
        Encoder::Qsv => add(&format!("! videoconvert ! video/x-raw,format=NV12 ! qsvh264enc bitrate={kbps} gop-size={kf}")),
        Encoder::Vulkan => add(&format!(
            "! videoconvert ! video/x-raw,format=NV12 ! vulkanupload ! vulkanh264enc bitrate={kbps} idr-period={kf} b-frames=0 rate-control=vbr"
        )),
        // Jetson: nvvidconv copies into NVMM (GPU) memory, which the encoder needs.
        Encoder::Jetson => add(&format!(
            "! nvvidconv ! video/x-raw(memory:NVMM),format=NV12 ! nvv4l2h264enc bitrate={} iframeinterval={kf} insert-sps-pps=true",
            kbps * 1000
        )),
        Encoder::ImxVpu => add(&format!("! videoconvert ! vpuenc_h264 bitrate={kbps} gop-size={kf}")),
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
            pixel_format: None,
            colorimetry: None,
            test_overlay: true,
        }
    }

    #[test]
    fn colorimetry_is_pinned_on_the_source_caps_only_when_known() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 3000 };
        let mut p = params(Backend::Tc358743, Encoder::V4l2, l);
        assert!(!video_args(&p).join(" ").contains("colorimetry"));
        p.colorimetry = Some("bt601");
        assert!(video_args(&p).join(" ").contains("framerate=30/1,colorimetry=bt601 !"), "{}", video_args(&p).join(" "));
    }

    #[test]
    fn pi_encoder_settings_the_zero_w_accepts() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 3000 };
        let a = video_args(&params(Backend::Tc358743, Encoder::V4l2, l)).join(" ");
        // Tested on the Pi Zero W (Trixie): CBR makes the encoder refuse to start,
        // and the level must be in the caps.
        assert!(!a.contains("video_bitrate_mode"), "{a}");
        assert!(!a.contains("h264_level") && !a.contains("h264_profile"), "{a}");
        assert!(a.contains("video_bitrate=3000000,h264_i_frame_period=30,repeat_sequence_header=1"), "{a}");
        assert!(a.contains("video/x-h264,level=(string)4,profile=high"), "{a}");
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

#[cfg(test)]
mod gpu_tests {
    use super::*;

    fn args(e: Encoder) -> String {
        let l = Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 };
        let p = VideoParams {
            backend: Backend::Uvc,
            encoder: e,
            device: "/dev/video0".into(),
            src: SourceMode { width: 1920, height: 1080, fps: 30 },
            level: l,
            keyframe_interval_s: 1,
            zero_copy: false,
            pixel_format: None,
            colorimetry: None,
            test_overlay: false,
        };
        video_args(&p).join(" ")
    }

    #[test]
    fn every_encoder_name_round_trips() {
        use Encoder::*;
        for e in [V4l2, Mpp, Jetson, ImxVpu, Nvenc, Va, VaLp, Qsv, Vulkan, X264, OpenH264, VtEnc, Mf] {
            assert_eq!(Encoder::parse(e.as_str()), Some(e), "{e:?}");
        }
    }

    /// The exact options verified on real hardware (D48: RTX 4070 SUPER,
    /// AMD Raphael via Mesa radeonsi, GStreamer 1.28). Changing them needs a
    /// new hardware test: unknown options make gst-launch fail.
    #[test]
    fn gpu_encoder_options_are_the_verified_ones() {
        let a = args(Encoder::Nvenc);
        assert!(a.contains("videoconvert ! video/x-raw,format=NV12 ! nvh264enc bitrate=6000 gop-size=30 zerolatency=true !"), "{a}");
        let a = args(Encoder::Va);
        assert!(a.contains("! vah264enc bitrate=6000 key-int-max=30 b-frames=0 rate-control=vbr !"), "{a}");
        assert!(args(Encoder::VaLp).contains("! vah264lpenc bitrate=6000 key-int-max=30"));
        assert!(args(Encoder::Vulkan).contains("! vulkanupload ! vulkanh264enc bitrate=6000"));
        // Jetson needs NVMM memory and takes bit/s.
        assert!(
            args(Encoder::Jetson)
                .contains("nvvidconv ! video/x-raw(memory:NVMM),format=NV12 ! nvv4l2h264enc bitrate=6000000 iframeinterval=30")
        );
        assert!(args(Encoder::Mpp).contains("mpph264enc bps=6000000 gop=30"));
    }

    #[test]
    fn hardware_classes() {
        use Encoder::*;
        for e in [V4l2, Mpp, Jetson, ImxVpu, Nvenc, Va, VaLp, Qsv, Vulkan] {
            assert!(e.is_hardware(), "{e:?}");
        }
        // The Pi's VideoCore is the one hardware encoder limited to 1080p30.
        assert!(!V4l2.does_1080p60());
        assert!(Nvenc.does_1080p60() && Va.does_1080p60() && Mpp.does_1080p60());
        assert!(!X264.does_1080p60() && !X264.is_hardware());
    }
}
