//! Golden tests (ROADMAP 3.1): the exact GStreamer command for every
//! backend × encoder, and the set of kernel modules that can't be unloaded.
//!
//! They exist so that moving code around (boards into their own directories,
//! `pipeline.rs` into a directory) can be proved to change nothing. A change
//! here is a change in what runs on the device: read the diff, then regenerate:
//!   `TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`

use crate::pipeline::{AudioSource, Backend, Encoder, VideoParams, audio_args, video_args};
use crate::quality::{Level, SourceMode};

const BACKENDS: [Backend; 6] = [Backend::Tc358743, Backend::HdmiRx, Backend::Uvc, Backend::Avf, Backend::Mf, Backend::Test];
const ENCODERS: [Encoder; 13] = {
    use Encoder::*;
    [V4l2, Mpp, Jetson, ImxVpu, Nvenc, Va, VaLp, Qsv, Vulkan, X264, OpenH264, VtEnc, Mf]
};

fn check(name: &str, text: &str) {
    let path = format!("{}/src/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    if std::env::var("TAPKVM_REGEN_GOLDEN").is_ok() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if want != text {
        let (w, t): (Vec<_>, Vec<_>) = (want.lines().collect(), text.lines().collect());
        let first = (0..w.len().max(t.len())).find(|&i| w.get(i) != t.get(i)).unwrap_or(0);
        panic!(
            "{name} changed at line {}:\n  was: {}\n  now: {}\nIf intended: TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden",
            first + 1,
            w.get(first).unwrap_or(&"(nothing)"),
            t.get(first).unwrap_or(&"(nothing)")
        );
    }
}

#[test]
fn golden_video_pipelines() {
    let mut out = String::new();
    // 1080p30 source: native, and scaled down to 720p; plus a 720p60 source.
    let cases = [
        (
            "1080p30 native",
            SourceMode { width: 1920, height: 1080, fps: 30 },
            Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 },
        ),
        (
            "1080p30 to 720p30",
            SourceMode { width: 1920, height: 1080, fps: 30 },
            Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 3000 },
        ),
        (
            "720p60 to 720p30",
            SourceMode { width: 1280, height: 720, fps: 60 },
            Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 2500 },
        ),
    ];
    for b in BACKENDS {
        for e in ENCODERS {
            for (label, src, level) in cases {
                for zero_copy in [true, false] {
                    let p = VideoParams {
                        backend: b,
                        encoder: e,
                        device: "/dev/video0".into(),
                        src,
                        level,
                        keyframe_interval_s: 1,
                        zero_copy,
                        pixel_format: None,
                        colorimetry: None,
                        test_overlay: true,
                        pi_codec: true,
                        ntsc: false,
                    };
                    out.push_str(&format!(
                        "[{} {} | {label} | zero_copy={zero_copy}]\n{}\n",
                        b.as_str(),
                        e.as_str(),
                        video_args(&p).join(" ")
                    ));
                }
            }
        }
    }
    // What the capture device reports at start changes the caps (HdmiRx, D47).
    for (fmt, col) in [(Some("NV12"), Some("bt709")), (Some("BGR"), None), (None, Some("bt601"))] {
        for b in [Backend::Tc358743, Backend::HdmiRx] {
            let p = VideoParams {
                backend: b,
                encoder: if b == Backend::HdmiRx { Encoder::Mpp } else { Encoder::V4l2 },
                device: "/dev/video0".into(),
                src: SourceMode { width: 1920, height: 1080, fps: 60 },
                level: Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 },
                keyframe_interval_s: 2,
                zero_copy: true,
                pixel_format: fmt,
                colorimetry: col,
                test_overlay: false,
                pi_codec: true,
                ntsc: false,
            };
            out.push_str(&format!("[{} | format={fmt:?} colorimetry={col:?}]\n{}\n", b.as_str(), video_args(&p).join(" ")));
        }
    }
    // D134: a V4L2 encoder that isn't the Pi's (standard controls, software scaling).
    for (label, src, level) in cases {
        let p = VideoParams {
            backend: Backend::Uvc,
            encoder: Encoder::V4l2,
            device: "/dev/video0".into(),
            src,
            level,
            keyframe_interval_s: 1,
            zero_copy: false,
            pixel_format: None,
            colorimetry: None,
            test_overlay: false,
            pi_codec: false,
            ntsc: false,
        };
        out.push_str(&format!("[uvc v4l2 (not a Pi) | {label}]\n{}\n", video_args(&p).join(" ")));
    }
    check("video-pipelines.txt", &out);
}

#[test]
fn golden_audio_pipelines() {
    let mut out = String::new();
    for (label, src) in [("test tone", AudioSource::TestTone), ("alsa", AudioSource::Alsa("hw:CARD=tc358743,DEV=0".into()))] {
        for kbps in [64_000, 96_000] {
            out.push_str(&format!("[{label} | {kbps}]\n{}\n", audio_args(&src, kbps).join(" ")));
        }
    }
    check("audio-pipelines.txt", &out);
}

/// Unloading one of these from the System page would take the box off the
/// network or stop the picture (D67). The list is spelled out here so that a
/// board directory can't quietly drop an entry when the list moves.
#[test]
fn golden_protected_modules() {
    let list = crate::modules::protected_list();
    check("protected-modules.txt", &(list.join("\n") + "\n"));
}
