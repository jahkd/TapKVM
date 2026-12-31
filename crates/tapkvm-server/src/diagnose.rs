//! Plain-language explanations for a missing picture (G6), shown on the
//! dashboard and sent to clients in `Status.hint`.
//!
//! The TC358743 cannot capture HDCP-protected content: the source then keeps a
//! valid HDMI link (timings lock) but the bridge delivers no usable frames. It
//! also cannot capture modes above its CSI-2 bandwidth (1080p60, 4K; D130). We
//! cannot read the HDCP state directly, so the HDCP hint is a heuristic:
//! *signal present + repeated "no frames" failures*.

/// Largest pixel rate the receiver's two CSI-2 lanes carry (D130): 972 Mbit/s
/// a lane at 16 bits a pixel. 1920×1080 at 50 Hz fits, at 60 Hz it does not.
/// The frame rate the encoder keeps is a separate matter (the quality ladder
/// drops frames: 1280×1024 at 60 Hz is captured whole and encoded at 30).
pub const MAX_PIXEL_RATE: u64 = 2 * 972_000_000 / 16;
/// The fastest mode seen working on a Pi Zero with the C790: 1280×1024 at
/// 60 Hz (a DVR). Faster ones fit the lanes on paper and are tried, but a
/// missing picture there points at the mode before it points at HDCP.
pub const PROVEN_PIXEL_RATE: u64 = 1280 * 1024 * 60;
/// Largest picture the receiver's driver takes.
const MAX_WIDTH: u32 = 1920;
const MAX_HEIGHT: u32 = 1200;
/// What to set the source to instead, in every mode hint.
const SET_INSTEAD: &str = "Set the source to 1920x1080 at 30 Hz or less, or to 1280x720, 1280x1024, 1024x768 or smaller at 60 Hz";

/// Consecutive "signal present but no frames" failures before we suggest HDCP.
pub const NO_PICTURE_THRESHOLD: u32 = 2;

/// D95: locked, but every frame is the same flat (black) picture.
pub const FLAT_PICTURE: &str = "The source is connected but sends a completely black picture. On the source, check that this display is switched on and shows something: on a Mac, System Settings → Displays (not mirroring a sleeping screen, with a window moved onto it). Through a USB-C adapter, try another adapter or port. Some adapters blank the picture for a screen without HDCP copy protection, and the capture chip does not have it.";

/// The largest keyframe that can be black, before and after compression. A black picture
/// repeats the same few bytes, so 75 to 290 bytes are left of it, whatever the size, the
/// frame rate and the encoder (measured from 720p to 4K with x264enc, openh264enc,
/// nvh264enc and vah264enc). The first one of x264enc has 780, with
/// the text about its settings. A console that shows only a login prompt leaves 1990 or more.
const FLAT_KEYFRAME: usize = 100_000;
const FLAT_PACKED: usize = 1000;

/// Is this keyframe a picture with one colour?
pub fn is_flat(keyframe: &[u8]) -> bool {
    use std::io::Write;
    if keyframe.len() > FLAT_KEYFRAME {
        return false;
    }
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(keyframe).and_then(|_| z.finish()).is_ok_and(|v| v.len() <= FLAT_PACKED)
}

/// The encoder does not reach the frame rate above 1080p30.
pub fn too_slow(encoder: &str, l: crate::quality::Level, fps: f32) -> String {
    format!(
        "Only {fps:.0} of {} frames a second arrived at {}x{} with {encoder}. The encoder or the capture device is too slow for it. \
         TapKVM now sends at most 1080p at 30, until the source, the encoder or the largest video changes.",
        l.fps, l.width, l.height
    )
}

/// The better mode of a capture card on Automatic does not work, for [`crate::app::InputInfo::slow`].
pub fn card_mode_failed(m: crate::quality::SourceMode) -> String {
    format!(
        "The capture card gave no stable picture at {}x{} at {}. TapKVM now uses its usual mode, until the encoder or the largest video changes. \
         A faster USB port can help. Disconnect the capture card for 10 seconds, and TapKVM tries the better mode again.",
        m.width, m.height, m.fps
    )
}

/// The same with two streams, for [`crate::app::InputInfo::second_note`].
pub fn too_slow_for_two(encoder: &str, l: crate::quality::Level, fps: f32) -> String {
    format!("{encoder} is too slow for two streams: only {fps:.0} of {} frames a second arrived at {}x{}", l.fps, l.width, l.height)
}

pub const NO_SIGNAL: &str = "No HDMI signal: check that the source is switched on and the cable is plugged in at both ends.";

/// D211: no capture card, or it was disconnected.
pub const NO_CARD: &str = "No capture device: connect the USB capture card, or try another USB port. The picture starts by itself.";

/// The same on a board with a camera connector: the HDMI board can be the cause.
pub const NO_BOARD: &str =
    "No capture device: check the flat cable of the HDMI capture board, or connect a USB capture card. The picture starts by itself.";

/// D211: TapKVM never selects a camera by itself.
pub const ONLY_CAMERA: &str = "Only a camera is connected, and TapKVM does not show it. Connect the capture card. If this device is the capture card, set [video] device to its name in /dev/v4l/by-id/ in the configuration file.";

/// The device is there, but `v4l2-ctl` gives nothing.
pub const NO_ANSWER: &str = "The capture device does not answer. Connect it again, and check that the package v4l-utils is installed.";

/// The card is gone, and another device is there that is perhaps a webcam.
pub const OTHER_DEVICE: &str = "The capture card is disconnected. Another video device is connected, and TapKVM does not use it by itself. If it is your new capture card, restart the TapKVM server.";

/// Is `hint` about a missing capture device?
pub fn is_no_device(hint: &str) -> bool {
    [NO_CARD, NO_BOARD, ONLY_CAMERA, NO_ANSWER, OTHER_DEVICE].contains(&hint)
}

/// Did the capture device itself fail? Then the encoder is not the cause.
pub fn is_capture_failure(reason: &str) -> bool {
    // Not "Internal data stream error": the source says that too when the encoder refuses.
    const CAUSES: [&str; 6] = [
        "Cannot identify device",
        "Could not open",
        "Could not read",
        "is not a capture device",
        "is busy",
        "Failed to allocate required memory", // no USB bandwidth left
    ];
    reason.split(" | ").any(|l| l.contains("GstV4l2Src") && CAUSES.iter().any(|c| l.contains(c)))
}

/// Can no mode of the capture device work now: another program has it, or it does not open?
pub fn is_unavailable(reason: &str) -> bool {
    const CAUSES: [&str; 4] = ["Cannot identify device", "Could not open", "is not a capture device", "is busy"];
    reason.split(" | ").any(|l| l.contains("GstV4l2Src") && CAUSES.iter().any(|c| l.contains(c)))
}

/// Pixels a second of a mode.
pub fn pixel_rate(width: u32, height: u32, fps: u32) -> u64 {
    width as u64 * height as u64 * fps as u64
}

/// Hint for a detected source mode the capture path cannot handle, if any.
pub fn unsupported_mode(width: u32, height: u32, fps: u32) -> Option<String> {
    (width > MAX_WIDTH || height > MAX_HEIGHT || pixel_rate(width, height, fps) > MAX_PIXEL_RATE).then(|| {
        format!(
            "The source sends {width}x{height}@{fps}, which the capture board cannot take. \
             {SET_INSTEAD}: TapKVM offers these modes to the source \
             (Settings → Video & audio → HDMI input mode picks the preferred one)."
        )
    })
}

/// Is this mode faster than any seen working (but within the lanes' budget)?
pub fn near_limit(width: u32, height: u32, fps: u32) -> bool {
    pixel_rate(width, height, fps) > PROVEN_PIXEL_RATE && unsupported_mode(width, height, fps).is_none()
}

/// D130: no picture in a mode at the board's limit. More likely the mode than HDCP.
pub fn no_picture_near_limit(width: u32, height: u32, fps: u32) -> String {
    format!(
        "The source sends {width}x{height}@{fps}, which is at the limit of what the capture board can take, and no picture arrives. \
         {SET_INSTEAD}."
    )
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
/// `protected`: what the capture board says about HDCP, if it can.
pub fn no_picture(hdmi_bridge: bool, n: u32, protected: Option<bool>) -> Option<String> {
    if n < NO_PICTURE_THRESHOLD {
        return None;
    }
    Some(if protected == Some(true) {
        "The source protects its picture with HDCP, so TapKVM cannot show it. \
         Turn HDCP off on the source, or use a source without copy protection."
            .into()
    } else if protected == Some(false) {
        "HDMI signal detected but no picture arrives. The source does not use copy protection (HDCP). \
         Check the HDMI cable, then restart the source."
            .into()
    } else if hdmi_bridge {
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
        // What a DVR or a PC commonly sends, 1080p50 included (it fits two lanes).
        for (w, h, f) in [
            (1920, 1080, 30),
            (1920, 1080, 25),
            (1920, 1080, 50),
            (1280, 720, 60),
            (1280, 1024, 60),
            (1024, 768, 60),
            (800, 600, 60),
            (1440, 900, 60),
            (1600, 900, 60),
            (1600, 1200, 60),
            (720, 576, 50),
            (640, 480, 60),
        ] {
            assert_eq!(unsupported_mode(w, h, f), None, "{w}x{h}@{f}");
        }
        for (w, h, f) in [(1920, 1080, 60), (1920, 1200, 60), (3840, 2160, 30), (2560, 1440, 30), (1920, 1440, 30)] {
            let m = unsupported_mode(w, h, f).unwrap_or_else(|| panic!("{w}x{h}@{f} should be unsupported"));
            assert!(m.contains(&format!("{w}x{h}@{f}")));
            assert!(is_mode_hint(&m));
        }
    }

    #[test]
    fn a_mode_faster_than_any_proven_one_is_tried_and_blamed_first() {
        assert!(!near_limit(1280, 1024, 60), "the DVR's mode is proven");
        assert!(!near_limit(1920, 1080, 30) && !near_limit(1280, 720, 60));
        assert!(near_limit(1920, 1080, 50) && near_limit(1600, 1200, 60));
        assert!(!near_limit(1920, 1080, 60), "refused outright, not tried");
        let h = no_picture_near_limit(1920, 1080, 50);
        assert!(h.contains("1920x1080@50") && h.contains("1280x720") && !h.contains("HDCP"));
        assert!(!is_mode_hint(&h), "it stays until frames arrive, like the HDCP hint");
    }

    #[test]
    fn a_failed_capture_device_is_not_a_failed_encoder() {
        for why in [
            "ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Cannot identify device '/dev/video7'.",
            "ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Could not open device '/dev/video7' for reading and writing.",
            "ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Could not read from resource.",
            "ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Device '/dev/video7' is busy",
            "ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Failed to allocate required memory.",
        ] {
            assert!(is_capture_failure(&format!("video pipeline exited (exit status: 1): {why} | x")), "{why}");
            assert_eq!(is_unavailable(why), !why.contains("Could not read") && !why.contains("allocate"), "{why}");
        }
        for why in [
            // The source stops with this when the encoder behind it refuses.
            "ERROR: from element /GstPipeline:pipeline0/GstV4l2Src:v4l2src0: Internal data stream error. | streaming stopped, reason not-negotiated (-4)",
            "ERROR: from element /GstPipeline:pipeline0/v4l2h264enc:v4l2h264enc0: Could not open device '/dev/video11'",
            "no video frames within 8 s of start: ",
        ] {
            assert!(!is_capture_failure(why), "{why}");
        }
    }

    #[test]
    fn hdcp_hint_needs_repeated_failures() {
        assert!(is_no_picture_failure("no video frames within 8 s of start: x"));
        assert!(is_no_picture_failure("video stalled: no frames for 3.1 s"));
        assert!(!is_no_picture_failure("video pipeline exited (exit status: 1): x"));
        assert_eq!(no_picture(true, 1, None), None);
        assert!(no_picture(true, 2, None).unwrap().contains("probably HDCP"));
        // The capture board knows it: no guess.
        assert!(no_picture(true, 2, Some(true)).unwrap().starts_with("The source protects its picture with HDCP"));
        assert!(no_picture(true, 2, Some(false)).unwrap().contains("does not use copy protection"));
        assert_eq!(no_picture(true, 1, Some(true)), None);
        assert!(!no_picture(false, 5, None).unwrap().contains("HDCP"));
        assert!(!is_mode_hint(&no_picture(true, 2, None).unwrap()) && !is_mode_hint(NO_SIGNAL));
    }
}
