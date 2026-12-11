//! H.264 encoders TapKVM knows how to drive, and the order they are tried in.

use super::element_exists;
use crate::config::Config;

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
