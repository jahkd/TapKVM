//! Capture backends: the kind of device the picture comes from, and how one is
//! picked when the config says `auto`.

use crate::config::Config;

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
        // D134: a TC358743 on another SoC's CSI receiver (rkcif, Jetson, i.MX,
        // Allwinner): the bridge is a subdevice, the node isn't a USB device.
        if !i.contains("uvcvideo") && !i.contains("hdmirx") && crate::v4l2::has_tc358743(std::path::Path::new("/sys/class/video4linux")) {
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
