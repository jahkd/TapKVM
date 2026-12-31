//! Golden tests (ROADMAP 3.1): the exact GStreamer command for every
//! backend × encoder, and the set of kernel modules that can't be unloaded.
//!
//! They exist so that moving code around (boards into their own directories,
//! `pipeline.rs` into a directory) can be proved to change nothing. A change
//! here is a change in what runs on the device: read the diff, then regenerate:
//!   `TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`

use crate::pipeline::{AudioSource, Backend, Encoder, VaRate, VideoParams, audio_args, video_args};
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
                        element: None,
                        va_rate: VaRate::Vbr,
                        va_baseline: false,
                        device: "/dev/video0".into(),
                        src,
                        level,
                        keyframe_interval_s: 1,
                        zero_copy,
                        pixel_format: None,
                        colorimetry: None,
                        test_overlay: true,
                        pi_codec: true,
                        milli: None,
                        light: None,
                        pc: false,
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
                element: None,
                va_rate: VaRate::Vbr,
                va_baseline: false,
                device: "/dev/video0".into(),
                src: SourceMode { width: 1920, height: 1080, fps: 60 },
                level: Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 },
                keyframe_interval_s: 2,
                zero_copy: true,
                pixel_format: fmt,
                colorimetry: col,
                test_overlay: false,
                pi_codec: true,
                milli: None,
                light: None,
                pc: false,
            };
            out.push_str(&format!("[{} | format={fmt:?} colorimetry={col:?}]\n{}\n", b.as_str(), video_args(&p).join(" ")));
        }
    }
    // D134: a V4L2 encoder that isn't the Pi's (standard controls, software scaling).
    for (label, src, level) in cases {
        let p = VideoParams {
            backend: Backend::Uvc,
            encoder: Encoder::V4l2,
            element: None,
            va_rate: VaRate::Vbr,
            va_baseline: false,
            device: "/dev/video0".into(),
            src,
            level,
            keyframe_interval_s: 1,
            zero_copy: false,
            pixel_format: None,
            colorimetry: None,
            test_overlay: false,
            pi_codec: false,
            milli: None,
            light: None,
            pc: false,
        };
        out.push_str(&format!("[uvc v4l2 (not a Pi) | {label}]\n{}\n", video_args(&p).join(" ")));
    }
    check("video-pipelines.txt", &out);
}

/// The pipelines of a PC name the colours of the stream. They have a file of their own: the
/// one above shows that nothing changes on a board.
#[test]
fn golden_video_pipelines_of_a_pc() {
    use Encoder::*;
    let mut out = String::new();
    let hd = Level { width: 1920, height: 1080, fps: 60, bitrate_kbps: 12_000 };
    for (b, format, source) in [
        (Backend::Test, None, None),
        (Backend::Uvc, None, None),
        (Backend::Uvc, Some("MJPG"), None),
        (Backend::Uvc, Some("YUY2"), None),
        (Backend::Uvc, Some("BGR"), None),
        (Backend::HdmiRx, Some("NV12"), Some("bt709")),
    ] {
        for e in ENCODERS {
            for light in [None, Some(crate::pipeline::second::LIGHT_MAX)] {
                if light.is_some() && matches!(e, V4l2 | ImxVpu | Vulkan | VtEnc | Mf) {
                    continue;
                }
                let mut p = VideoParams {
                    backend: b,
                    encoder: e,
                    element: None,
                    va_rate: VaRate::Vbr,
                    va_baseline: false,
                    device: "/dev/video0".into(),
                    src: SourceMode { width: 1920, height: 1080, fps: 60 },
                    level: hd,
                    keyframe_interval_s: 1,
                    zero_copy: false,
                    pixel_format: format,
                    colorimetry: source,
                    test_overlay: false,
                    pi_codec: false,
                    milli: None,
                    light,
                    pc: false,
                };
                let board = video_args(&p).join(" ");
                let named = crate::pipeline::colours(&p);
                let silent = b == Backend::HdmiRx && matches!(e, V4l2 | Mpp | OpenH264);
                assert_eq!(named.is_some(), silent, "{e:?}: a board names only what its HDMI receiver reports");
                p.pc = true;
                // What the drivers of AMD and Intel can do.
                p.va_baseline = true;
                let text = video_args(&p).join(" ");
                let c = crate::pipeline::colours(&p);
                let Some(c) = c.filter(|_| !matches!(e, V4l2 | Mpp | Jetson | ImxVpu | VtEnc | Mf)) else {
                    assert_eq!((text, c), (board, named), "{e:?} is not an encoder of a PC with Linux");
                    continue;
                };
                assert_eq!(c.full_range, b == Backend::Uvc && format.is_none_or(|f| f == "MJPG"), "only JPEG has the full range");
                // The colours are new, one time for each stream.
                let name = if c.full_range { ",colorimetry=1:4:7:1" } else { ",colorimetry=2:4:7:1" };
                assert_eq!(text.matches(name).count(), 1 + usize::from(light.is_some()), "{text}");
                // And the profile that each decoder plays, for a VA encoder.
                let baseline = " ! video/x-h264,profile=constrained-baseline";
                let asks = if matches!(e, Va | VaLp) { 1 + usize::from(light.is_some()) } else { 0 };
                assert_eq!(text.matches(baseline).count(), asks, "{text}");
                assert_eq!(text.replace(name, "").replace(baseline, ""), board, "{e:?}");
                out.push_str(&format!("[{} {format:?} {} | light={}]\n{text}\n", b.as_str(), e.as_str(), light.is_some()));
            }
        }
    }
    check("video-pipelines-pc.txt", &out);
}

/// The pipelines with the second, lighter stream. They have a file of their own: the one
/// above shows that nothing changes without it.
#[test]
fn golden_two_streams() {
    use Encoder::*;
    let mut out = String::new();
    let light = Some(Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 2000 });
    for (label, width, height, fps, bitrate_kbps) in
        [("1080p60", 1920, 1080, 60, 12_000), ("1440p60", 2560, 1440, 60, 18_000), ("4K30", 3840, 2160, 30, 20_000)]
    {
        for encoder in [Mpp, Jetson, Nvenc, Va, VaLp, Qsv, X264, OpenH264] {
            for (backend, pixel_format) in
                [(Backend::HdmiRx, Some("NV12")), (Backend::Uvc, None), (Backend::Uvc, Some("BGR")), (Backend::Test, None)]
            {
                let p = VideoParams {
                    backend,
                    encoder,
                    element: None,
                    va_rate: VaRate::Vbr,
                    va_baseline: false,
                    device: "/dev/video0".into(),
                    src: SourceMode { width, height, fps },
                    level: Level { width, height, fps, bitrate_kbps },
                    keyframe_interval_s: 1,
                    zero_copy: false,
                    pixel_format,
                    colorimetry: None,
                    test_overlay: false,
                    pi_codec: false,
                    milli: None,
                    light,
                    pc: false,
                };
                out.push_str(&format!(
                    "[{} {} {pixel_format:?} | {label}]\n{}\n",
                    backend.as_str(),
                    encoder.as_str(),
                    video_args(&p).join(" ")
                ));
            }
        }
    }
    check("video-pipelines-two.txt", &out);
}

#[test]
fn golden_audio_pipelines() {
    let mut out = String::new();
    for (label, src) in [("test tone", AudioSource::TestTone), ("alsa", AudioSource::Alsa("hw:CARD=tc358743,DEV=0".into()))] {
        for kbps in [64_000, 96_000] {
            out.push_str(&format!("[{label} | {kbps}]\n{}\n", audio_args(&src, None, kbps).join(" ")));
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

/// docs/BOARDS.md lists every board profile. It is made from the profiles, so it cannot be out of date.
#[test]
fn golden_board_list() {
    let mut rows: Vec<_> = crate::board::all().iter().filter(|b| !b.id.starts_with("generic/")).collect();
    rows.sort_by_key(|b| b.name.to_lowercase());
    let mut out = format!(
        "# Supported boards\n\nTapKVM has a profile for each of these {} boards. It finds the board by itself. The\nvalues come from the device trees of Linux and from vendor documentation. Another Linux\nboard or a PC uses a general profile and works in the same way.\n\n\
         - **HDMI capture:** *CSI* is a C790 board on the camera connector. *HDMI input* is a\n  connector on the board. All boards with USB can use a USB capture card.\n\
         - **Keyboard and mouse:** a USB port that can act as a keyboard, or *adapter*: a small\n  extra board ([HARDWARE.md](HARDWARE.md)).\n\
         - **1080p:** the most frames a second that TapKVM sends in 1080p. A board with\n  60 needs the encoder of its vendor kernel for it, else it has 30.\n\nThis file is made from [boards/](../boards/README.md). To update it, run\n`TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`.\n\n\
         | Board | HDMI capture | Keyboard and mouse | 1080p | Notes |\n|---|---|---|---|---|\n",
        rows.len()
    );
    for b in rows {
        let capture = match b.capture.backend.as_str() {
            "tc358743" => "CSI or USB card",
            "hdmirx" => "**HDMI input** or USB card",
            _ => "USB card",
        };
        let hid = if b.usb_gadget.supported { b.usb_gadget.port.as_str() } else { "adapter" };
        let fps = match b.video.max_fps_1080 {
            0 => 30,
            // The limit of the best encoder that the board can have (pipeline/limit.rs).
            n => {
                use crate::pipeline::{Backend, Encoder, limit};
                let board = limit::Machine { pc: false, board_fps_1080: n, speed: None };
                n.min(limit::encoder_limit(Backend::Uvc, Encoder::Mpp, &board).auto.p1080)
            }
        };
        out += &format!("| {} | {capture} | {hid} | {fps} | {} |\n", b.name, b.notes.replace('|', "/"));
    }
    check("../../../../../docs/BOARDS.md", &out);
}
