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

//!
//! Layout (ROADMAP 3.2): `backend` = where the picture comes from, `encoder` =
//! what compresses it, `video` and `audio` = the pipeline text itself. The
//! exact text for every combination is pinned by `tests/golden.rs`.

mod audio;
mod backend;
mod encoder;
mod video;

pub use audio::{AudioSource, audio_args, find_hdmi_alsa_card, usb_grabber_card};
pub use backend::{Backend, detect_backend, no_device};
pub use encoder::{Encoder, detect_encoder};
pub use video::{VideoParams, video_args};

use crate::config::Config;
use std::process::Stdio;
use tokio::process::{Child, Command};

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

/// Spawn `gst-launch-1.0` with stdout (media) and stderr (diagnostics) piped.
///
/// No core dumps (D136): an encoder plugin that crashes (Vulkan Video does,
/// at the end of a stream) must not write the picture it held to disk, nor
/// fill a small SD card. The crash is reported by [`describe_exit`] and counts
/// as one failure towards the software fallback like any other.
pub fn spawn(cfg: &Config, args: &[String]) -> std::io::Result<Child> {
    let mut c = Command::new(&cfg.video.gst_launch);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    // SAFETY: setrlimit is async-signal-safe; nothing else runs in the child before exec.
    unsafe {
        c.pre_exec(|| {
            let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            libc::setrlimit(libc::RLIMIT_CORE, &none);
            Ok(())
        });
    }
    c.spawn()
}

/// How a pipeline process ended, in words: a crash says which signal.
pub fn describe_exit(status: &std::process::ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            let name = match sig {
                libc::SIGSEGV => "SIGSEGV",
                libc::SIGABRT => "SIGABRT (often a double free in a plugin)",
                libc::SIGBUS => "SIGBUS",
                libc::SIGILL => "SIGILL",
                libc::SIGKILL => "SIGKILL",
                libc::SIGTERM => "SIGTERM",
                _ => "a signal",
            };
            return format!("crashed: {name}, signal {sig}");
        }
    }
    status.to_string()
}

/// Shell-quoted command line, for logs and `tapkvm-server pipeline --print`.
pub fn command_line(cfg: &Config, args: &[String]) -> String {
    let mut s = cfg.video.gst_launch.clone();
    for a in args {
        s.push(' ');
        if a.contains(['(', ')', ' ', ';', '&', '[', ']']) {
            s.push_str(&format!("'{a}'"));
        } else {
            s.push_str(a);
        }
    }
    s
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pipeline_children_dump_no_core_and_crashes_are_named() {
        // A stand-in for gst-launch that reports its core limit, then aborts.
        let mut cfg = crate::config::Config::default();
        cfg.video.gst_launch = "/bin/sh".into();
        let out = spawn(&cfg, &["-c".into(), "ulimit -c; kill -ABRT $$".into()]).unwrap().wait_with_output().await.unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0", "no core dumps");
        assert!(describe_exit(&out.status).contains("SIGABRT"), "{}", describe_exit(&out.status));
        let ok = spawn(&cfg, &["-c".into(), "exit 3".into()]).unwrap().wait().await.unwrap();
        assert!(describe_exit(&ok).contains('3'));
    }
}

#[cfg(all(test, unix))]
mod detect_tests {
    use super::*;

    /// A config whose `gst-inspect-1.0` knows only `elements`.
    fn with_elements(name: &str, elements: &[&str]) -> Config {
        let dir = crate::testtmp::dir(&format!("gstdetect-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cases: String = elements.iter().map(|e| format!("  {e}) exit 0 ;;\n")).collect();
        let inspect = dir.join("gst-inspect-1.0");
        std::fs::write(&inspect, format!("#!/bin/sh\n# fake: --exists <element>\ncase \"$2\" in\n{cases}esac\nexit 1\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&inspect, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Another test thread that forks while this file is open for writing keeps it
        // open until its child runs its program: running the script then fails with
        // "text file busy" (ETXTBSY) and every element looks missing. Wait it out.
        for _ in 0..200 {
            match std::process::Command::new(&inspect).output() {
                Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(std::time::Duration::from_millis(5)),
                _ => break,
            }
        }
        let mut cfg = Config::default();
        cfg.video.gst_launch = dir.join("gst-launch-1.0").to_string_lossy().into_owned();
        cfg.video.encoder = "auto".into();
        cfg
    }

    /// `auto` takes the first installed encoder, hardware first; with none
    /// at all it still tries x264.
    #[tokio::test]
    async fn encoders_are_detected_hardware_first() {
        assert_eq!(detect_encoder(&with_elements("sw", &["openh264enc"])).await, Encoder::OpenH264);
        assert_eq!(detect_encoder(&with_elements("hw", &["x264enc", "vah264enc", "nvh264enc"])).await, Encoder::Nvenc);
        assert_eq!(detect_encoder(&with_elements("none", &[])).await, Encoder::X264, "nothing found: x264 anyway");
        let mut cfg = with_elements("set", &[]);
        cfg.video.encoder = "mpp".into();
        assert_eq!(detect_encoder(&cfg).await, Encoder::Mpp, "a configured encoder is used as it is");
        assert!(element_exists(&with_elements("one", &["timeoverlay"]), "timeoverlay").await);
        let mut gone = Config::default();
        gone.video.gst_launch = "/nonexistent/gst-launch-1.0".into();
        assert!(!element_exists(&gone, "x264enc").await, "no GStreamer: nothing exists");
    }

    #[tokio::test]
    async fn backends_are_configured_or_fall_back_to_the_test_pattern() {
        let mut cfg = Config::default();
        for b in [Backend::Tc358743, Backend::HdmiRx, Backend::Uvc, Backend::Avf, Backend::Mf, Backend::Test] {
            assert_eq!(Backend::parse(b.as_str()), Some(b));
            cfg.video.backend = b.as_str().into();
            assert_eq!(detect_backend(&cfg).await, b);
        }
        assert!(Backend::Tc358743.uses_dv_timings() && Backend::HdmiRx.uses_dv_timings() && !Backend::Uvc.uses_dv_timings());
        cfg.video.backend = "auto".into();
        cfg.video.device = "/nonexistent/video0".into();
        assert_eq!(detect_backend(&cfg).await, Backend::Test, "no capture device");
    }

    #[test]
    fn encoder_names() {
        let all = [
            Encoder::V4l2,
            Encoder::Mpp,
            Encoder::Jetson,
            Encoder::ImxVpu,
            Encoder::Nvenc,
            Encoder::Va,
            Encoder::VaLp,
            Encoder::Qsv,
            Encoder::Vulkan,
            Encoder::X264,
            Encoder::OpenH264,
            Encoder::VtEnc,
            Encoder::Mf,
        ];
        let mut elements = std::collections::HashSet::new();
        for e in all {
            assert_eq!(Encoder::parse(e.as_str()), Some(e), "{e:?}");
            assert!(elements.insert(e.element()), "one element each");
        }
        assert!(Encoder::Nvenc.does_1080p60() && !Encoder::V4l2.does_1080p60() && !Encoder::X264.does_1080p60());
        assert_eq!(Encoder::parse("nonsense"), None);
    }

    /// Crashes say which signal; the command line quotes what a shell would split.
    #[tokio::test]
    async fn exits_and_command_lines() {
        let mut cfg = Config::default();
        cfg.video.gst_launch = "/bin/sh".into();
        for (sig, name) in
            [("SEGV", "SIGSEGV"), ("BUS", "SIGBUS"), ("ILL", "SIGILL"), ("KILL", "SIGKILL"), ("TERM", "SIGTERM"), ("USR1", "a signal")]
        {
            let st = spawn(&cfg, &["-c".into(), format!("kill -{sig} $$")]).unwrap().wait().await.unwrap();
            assert!(describe_exit(&st).starts_with(&format!("crashed: {name}")), "{sig}: {}", describe_exit(&st));
        }
        let line = command_line(
            &cfg,
            &["-q".into(), "video/x-raw,framerate=(fraction)30/1".into(), "a b".into(), "x;y".into(), "r=[1/2,3/4]".into(), "!".into()],
        );
        assert_eq!(line, "/bin/sh -q 'video/x-raw,framerate=(fraction)30/1' 'a b' 'x;y' 'r=[1/2,3/4]' !");
        assert_eq!(gst_inspect_path(&cfg), "/bin/sh");
    }
}
