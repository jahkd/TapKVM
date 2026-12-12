//! Plain-language explanations for a missing picture (G6), shown on the
//! dashboard and sent to clients in `Status.hint`.
//!
//! The TC358743 cannot capture HDCP-protected content: the source then keeps a
//! valid HDMI link (timings lock) but the bridge delivers no usable frames. It
//! also cannot capture modes above its CSI-2 bandwidth (1080p50/60, 4K). We
//! cannot read the HDCP state directly, so the HDCP hint is a heuristic:
//! *signal present + repeated "no frames" failures*.

/// Largest pixel rate the 2-lane C790 path sustains: 1920×1080 at 30 fps.
const MAX_PIXEL_RATE: u64 = 1920 * 1080 * 30;

/// Consecutive "signal present but no frames" failures before we suggest HDCP.
pub const NO_PICTURE_THRESHOLD: u32 = 2;

/// D95: locked, but every frame is the same flat (black) picture.
pub const FLAT_PICTURE: &str = "The source is connected but sends a completely black picture. On the source, check that this display is switched on and shows something: on a Mac, System Settings → Displays (not mirroring a sleeping screen; move a window onto it). Through a USB-C adapter, try another adapter or port: some adapters blank the picture for a screen without HDCP copy protection, which the capture chip does not have.";

pub const NO_SIGNAL: &str = "No HDMI signal: check that the source is switched on and the cable is plugged in at both ends.";

/// Hint for a detected source mode the capture path cannot handle, if any.
pub fn unsupported_mode(width: u32, height: u32, fps: u32) -> Option<String> {
    let rate = width as u64 * height as u64 * fps as u64;
    (width > 1920 || height > 1080 || rate > MAX_PIXEL_RATE).then(|| {
        format!(
            "The source sends {width}x{height}@{fps}, which the capture board cannot take. \
             Set the source to 1080p (24/25/30 Hz) or 720p (50/60 Hz): TapKVM advertises these modes in its EDID \
             (Settings → HDMI input mode picks the preferred one)."
        )
    })
}

/// Is `hint` an unsupported-mode hint (from [`unsupported_mode`])?
pub fn is_mode_hint(hint: &str) -> bool {
    hint.contains("which the capture board cannot take")
}

/// True for pipeline failures that mean "running, but no frames arrive".
pub fn is_no_picture_failure(reason: &str) -> bool {
    reason.starts_with("no video frames") || reason.starts_with("video stalled")
}

/// Hint after `n` consecutive no-picture failures while a signal is present.
pub fn no_picture(hdmi_bridge: bool, n: u32) -> Option<String> {
    if n < NO_PICTURE_THRESHOLD {
        return None;
    }
    Some(if hdmi_bridge {
        "HDMI signal detected but no picture arrives. The source is probably HDCP-protected \
         (streaming apps, Blu-ray, some consoles and set-top boxes): turn HDCP off on the source \
         or use a source without copy protection. TapKVM cannot capture protected content."
            .into()
    } else {
        "The capture device is running but delivers no frames: check the source and try another USB port or cable.".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_and_unsupported_modes() {
        for (w, h, f) in [(1920, 1080, 30), (1920, 1080, 25), (1280, 720, 60), (720, 576, 50), (640, 480, 60)] {
            assert_eq!(unsupported_mode(w, h, f), None, "{w}x{h}@{f}");
        }
        for (w, h, f) in [(1920, 1080, 60), (1920, 1080, 50), (3840, 2160, 30), (2560, 1440, 30), (1920, 1200, 30)] {
            let m = unsupported_mode(w, h, f).unwrap_or_else(|| panic!("{w}x{h}@{f} should be unsupported"));
            assert!(m.contains(&format!("{w}x{h}@{f}")));
            assert!(is_mode_hint(&m));
        }
    }

    #[test]
    fn hdcp_hint_needs_repeated_failures() {
        assert!(is_no_picture_failure("no video frames within 8 s of start: x"));
        assert!(is_no_picture_failure("video stalled: no frames for 3.1 s"));
        assert!(!is_no_picture_failure("video pipeline exited (exit status: 1): x"));
        assert_eq!(no_picture(true, 1), None);
        assert!(no_picture(true, 2).unwrap().contains("HDCP"));
        assert!(!no_picture(false, 5).unwrap().contains("HDCP"));
        assert!(!is_mode_hint(&no_picture(true, 2).unwrap()) && !is_mode_hint(NO_SIGNAL));
    }
}
