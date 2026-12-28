//! H.264 encoders TapKVM knows how to drive, and the order they are tried in.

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
    /// a chip and its firmware: the first thing to rule out when they fail).
    pub fn is_hardware(&self) -> bool {
        !matches!(self, Self::X264 | Self::OpenH264)
    }
    /// Hardware that encodes 1080p60 with room to spare (everything except the
    /// Raspberry Pi's VideoCore encoder, which tops out at 1080p30, and the
    /// software encoders on a Pi-class CPU). Used by `input::fps_cap_1080`.
    pub fn does_1080p60(&self) -> bool {
        self.is_hardware() && *self != Self::V4l2
    }
    /// GStreamer element name (`encoders.rs` checks that it is installed and works).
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

/// The automatic order on Linux. This is the one list of encoders: the probes
/// (`capabilities.rs`), the detection (`encoders.rs`) and `scripts/device/check.sh`
/// use it (test `every_list_of_encoders_is_this_one`).
///
/// GStreamer only registers these elements when a matching device exists (no
/// `v4l2h264enc` on a Pi 5). SoC video engines come first (only present on their
/// boards), then PC GPUs: NVIDIA, VA-API (AMD and Intel), Quick Sync. Vulkan is
/// left out on purpose (experimental, D48): it is used only if the admin sets it.
pub const LINUX_ORDER: [Encoder; 10] = [
    Encoder::V4l2,
    Encoder::Mpp,
    Encoder::Jetson,
    Encoder::ImxVpu,
    Encoder::Nvenc,
    Encoder::Va,
    Encoder::VaLp,
    Encoder::Qsv,
    Encoder::X264,
    Encoder::OpenH264,
];

/// The automatic order on this system.
pub fn auto_order() -> Vec<Encoder> {
    let own: &[Encoder] = if cfg!(target_os = "macos") {
        &[Encoder::VtEnc, Encoder::X264, Encoder::OpenH264]
    } else if cfg!(target_os = "windows") {
        &[Encoder::Mf, Encoder::X264, Encoder::OpenH264]
    } else {
        &LINUX_ORDER
    };
    own.to_vec()
}

/// How a VA encoder keeps the bitrate. The driver decides which modes there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VaRate {
    #[default]
    Vbr,
    Cbr,
}

impl VaRate {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vbr => "vbr",
            Self::Cbr => "cbr",
        }
    }
}

/// One encoder that this machine can have: the kind, and the GStreamer element,
/// which has another name for a second GPU (`varenderD129h264enc`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub encoder: Encoder,
    pub element: String,
    pub va_rate: VaRate,
    /// A VA encoder that can send the Constrained Baseline profile, see [`va_baseline`].
    pub va_baseline: bool,
    /// The value of `LIBVA_DRIVER_NAME` for its process. `None`: the variable is
    /// taken away, so libva takes the driver that belongs to each render node.
    pub va_driver: Option<String>,
}

impl From<Encoder> for Candidate {
    fn from(encoder: Encoder) -> Self {
        Self { encoder, element: encoder.element().into(), va_rate: VaRate::default(), va_baseline: false, va_driver: None }
    }
}

/// The elements of more GPUs for `e` in the list of `gst-inspect-1.0`, by name.
pub fn more_elements(list: &str, e: Encoder) -> Vec<String> {
    let (before, after) = match e {
        Encoder::Nvenc => ("nvh264device", "enc"),
        Encoder::Va => ("varenderD", "h264enc"),
        Encoder::VaLp => ("varenderD", "h264lpenc"),
        Encoder::Qsv => ("qsvh264device", "enc"),
        _ => return vec![],
    };
    let number = |n: &str| n.strip_prefix(before)?.strip_suffix(after)?.parse::<u16>().ok();
    let mut found: Vec<(u16, &str)> =
        list.lines().filter_map(|l| l.split(':').nth(1)).map(str::trim).filter_map(|n| Some((number(n)?, n))).collect();
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, n)| n.to_string()).collect()
}

/// The encoder with this GStreamer element, also of another GPU. `None`: TapKVM does not
/// select it (an unknown name, or Vulkan).
pub fn encoder_of(element: &str) -> Option<Encoder> {
    auto_order().into_iter().find(|e| e.element() == element || more_elements(&format!("x:  {element}: x"), *e) == [element])
}

/// The rate control for a VA encoder, from the text of `gst-inspect-1.0 <element>`.
/// `None`: the driver has only a constant quality, which ignores the bitrate.
pub fn va_rate(inspect: &str) -> Option<VaRate> {
    let mut lines = inspect.lines().skip_while(|l| !l.trim_start().starts_with("rate-control ")).skip(1);
    // The next property ends the list. A text without a list tells nothing: as before.
    let modes: Vec<&str> = lines
        .by_ref()
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|l| l.trim().strip_prefix('(')?.split_once("):").map(|(_, m)| m.trim()))
        .filter_map(|m| m.split_whitespace().next())
        .collect();
    match () {
        _ if modes.is_empty() || modes.contains(&"vbr") => Some(VaRate::Vbr),
        _ if modes.contains(&"cbr") => Some(VaRate::Cbr),
        _ => None,
    }
}

/// Does this VA encoder offer the Constrained Baseline profile? From the text of
/// `gst-inspect-1.0 <element>`.
///
/// The drivers select High if nobody asks, and they do not say in the stream that the
/// pictures come in order. OpenH264 then loses most pictures. The apps from 1.6.0 on change
/// the stream before they decode it, the apps before them do not. OpenH264 plays Baseline as it is.
pub fn va_baseline(inspect: &str) -> bool {
    inspect.lines().any(|l| l.trim_start().starts_with("profile:") && l.contains("constrained-baseline"))
}

/// The lowest H.264 level (times 10) for this size and rate, table A-1, from level 4 up.
pub fn h264_level(width: u32, height: u32, fps: u32) -> u32 {
    let blocks = width.div_ceil(16) * height.div_ceil(16);
    let rate = blocks * fps;
    const LEVELS: [(u32, u32, u32); 5] =
        [(40, 8192, 245_760), (42, 8704, 522_240), (50, 22_080, 589_824), (51, 36_864, 983_040), (52, 36_864, 2_073_600)];
    LEVELS.iter().find(|(_, size, speed)| blocks <= *size && rate <= *speed).map_or(52, |l| l.0)
}
