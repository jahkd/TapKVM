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
    if crate::v4l2::device_exists(&cfg.video.device)
        && !crate::v4l2::is_camera(&cfg.video.device)
        && let Some(info) = crate::v4l2::info(&cfg.video.device).await
    {
        let tc = || crate::v4l2::has_tc358743(std::path::Path::new("/sys/class/video4linux"));
        return from_device_info(&info, tc);
    }
    Backend::Test
}

/// No capture device was found: `auto` gives [`Backend::Test`] then. The
/// supervisor waits for a device (D211), the pattern is only for `backend = "test"`.
pub fn no_device(cfg: &Config, found: Backend) -> bool {
    found == Backend::Test && Backend::parse(&cfg.video.backend).is_none()
}

/// The backend for a V4L2 device, from what `v4l2-ctl --info` says about it
/// (its driver and card names). `tc358743_subdev` is asked only when the node
/// is neither a USB device nor an HDMI receiver: a TC358743 bridge on another
/// SoC's CSI receiver (D134). Pure, so every board profile's capture driver is
/// tested against it (C12, D156).
pub fn from_device_info(info: &str, tc358743_subdev: impl FnOnce() -> bool) -> Backend {
    let i = info.to_ascii_lowercase();
    if i.contains("unicam") || i.contains("tc358743") || i.contains("rp1-cfe") || i.contains("rp1_cfe") {
        return Backend::Tc358743;
    }
    // D134: a TC358743 on another SoC's CSI receiver (rkcif, Jetson, i.MX,
    // Allwinner): the bridge is a subdevice, the node isn't a USB device.
    if !i.contains("uvcvideo") && !i.contains("hdmirx") && tc358743_subdev() {
        return Backend::Tc358743;
    }
    // Rockchip: "snps_hdmirx" (mainline) / "rk_hdmirx" (vendor kernels).
    if i.contains("hdmirx") {
        return Backend::HdmiRx;
    }
    Backend::Uvc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `v4l2-ctl --info` as the kernel's drivers fill it in.
    fn info(driver: &str) -> String {
        format!("Driver Info:\n\tDriver name      : {driver}\n\tCard type        : {driver}\n\tBus info         : platform:{driver}\n")
    }

    /// The V4L2 driver name each capture kernel module reports. A board whose
    /// profile names a capture module not listed here fails below: say which
    /// driver it is, and what detection must make of it.
    const DRIVERS: &[(&str, &str)] = &[
        ("bcm2835_unicam", "unicam"),
        ("bcm2835_unicam_legacy", "unicam"), // the same driver, renamed in the rpi-6.12 kernel
        ("unicam", "unicam"),
        ("rp1_cfe", "rp1-cfe"),
        ("synopsys_hdmirx", "snps_hdmirx"),
        ("rockchip_hdmirx", "rk_hdmirx"),
        ("uvcvideo", "uvcvideo"),
    ];
    /// Not a capture device of its own: the TC358743 is a bridge (a subdevice).
    const BRIDGES: &[&str] = &["tc358743"];

    #[test]
    fn known_drivers_give_their_backend() {
        for (drv, sub, want) in [
            ("unicam", false, Backend::Tc358743),
            ("rp1-cfe", false, Backend::Tc358743),
            ("snps_hdmirx", false, Backend::HdmiRx),
            ("rk_hdmirx", false, Backend::HdmiRx),
            ("uvcvideo", false, Backend::Uvc),
            ("uvcvideo", true, Backend::Uvc),
            ("rkcif", true, Backend::Tc358743),
            ("tegra-video", true, Backend::Tc358743),
            ("rkcif", false, Backend::Uvc),
        ] {
            assert_eq!(from_device_info(&info(drv), || sub), want, "{drv} (TC358743 subdevice: {sub})");
        }
    }

    /// C12: every board profile maps to a pipeline. Each capture module its
    /// profile names is a driver detection turns into the profile's own
    /// backend, and that backend has golden pipelines
    /// (src/tests/golden/video-pipelines.txt).
    #[test]
    fn every_board_profile_maps_to_a_pipeline() {
        let golden = include_str!("../tests/golden/video-pipelines.txt");
        let mut boards = 0;
        for b in crate::board::all() {
            if b.capture.backend == "auto" {
                assert!(b.capture.modules.is_empty(), "{}: backend auto names capture modules", b.id);
                continue;
            }
            let want = Backend::parse(&b.capture.backend).unwrap_or_else(|| panic!("{}: capture.backend {:?}", b.id, b.capture.backend));
            assert!(golden.contains(&format!("[{} ", want.as_str())), "{}: no golden pipeline for {}", b.id, want.as_str());
            let drivers: Vec<_> = b.capture.modules.iter().filter(|m| !BRIDGES.contains(&m.as_str())).collect();
            assert!(!drivers.is_empty(), "{}: capture.modules names no capture driver", b.id);
            for m in drivers {
                let drv = DRIVERS.iter().find(|(module, _)| module == m).map(|(_, d)| *d);
                let drv = drv.unwrap_or_else(|| panic!("{}: capture module {m:?} is not in DRIVERS: add its V4L2 driver name", b.id));
                // The TC358743 boards have the bridge as a subdevice; the others don't.
                let sub = want == Backend::Tc358743;
                assert_eq!(from_device_info(&info(drv), || sub), want, "{}: module {m} (driver {drv})", b.id);
            }
            boards += 1;
        }
        assert!(boards >= 26, "only {boards} board profiles checked");
    }
}
