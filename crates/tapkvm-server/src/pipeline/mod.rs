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
pub fn spawn(cfg: &Config, args: &[String]) -> std::io::Result<Child> {
    Command::new(&cfg.video.gst_launch)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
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
