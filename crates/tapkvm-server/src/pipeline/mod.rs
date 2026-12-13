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
pub use backend::{Backend, detect_backend};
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
        if a.contains(['(', ')', ' ', ';', '&']) {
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
