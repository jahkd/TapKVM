//! GStreamer pipeline templates (DECISIONS.md D5).
//!
//! The server never links GStreamer. It runs `gst-launch-1.0 -q <pipeline>` and
//! reads the encoded output from the child's stdout:
//! * video: H.264 Annex-B byte stream (one access unit per buffer),
//! * audio: Opus in Ogg.
//!
//! This keeps `tapkvm-server` a single static binary on every platform; what
//! differs per platform is just the pipeline text built here. Run
//! `tapkvm-server pipeline` to see the exact command for your machine.

//!
//! Layout (ROADMAP 3.2): `backend` = where the picture comes from, `encoder` =
//! what compresses it, `video` and `audio` = the pipeline text itself. The
//! exact text for every combination is pinned by `tests/golden.rs`.

mod audio;
mod backend;
mod encoder;
pub mod limit;
pub mod second;
pub mod trial;
mod video;

pub use audio::{AudioSource, audio_args, find_hdmi_alsa_card, is_receiver_card, usb_grabber_card};
pub use backend::{Backend, detect_backend, no_device};
#[cfg(test)]
pub use encoder::LINUX_ORDER;
pub use encoder::{Candidate, Encoder, VaRate, auto_order, encoder_of, more_elements, va_baseline, va_rate};
pub use video::{VideoParams, colours, is_light_failure, video_args};

use crate::config::Config;
use std::process::Stdio;
use tokio::process::{Child, Command};

pub fn gst_inspect_path(cfg: &Config) -> String {
    cfg.video.gst_launch.replace("gst-launch-1.0", "gst-inspect-1.0")
}

/// The variable that forces one VA driver on every GPU.
pub const VA_DRIVER_VAR: &str = "LIBVA_DRIVER_NAME";

/// A GStreamer program with its environment. With [`VA_DRIVER_VAR`] set, libva uses this
/// one driver for each GPU, and the encoder of another GPU is not found. So the variable
/// is taken away, unless `va_driver` names the driver that works.
fn gst_command(program: &str, va_driver: Option<&str>) -> Command {
    let mut c = Command::new(program);
    match va_driver {
        Some(d) => c.env(VA_DRIVER_VAR, d),
        None => c.env_remove(VA_DRIVER_VAR),
    };
    c.stdin(Stdio::null()).kill_on_drop(true);
    c
}

/// What `gst-inspect-1.0` prints. `None`: it failed, or it needed too long.
pub async fn inspect(cfg: &Config, args: &[&str], va_driver: Option<&str>) -> Option<String> {
    let mut c = gst_command(&gst_inspect_path(cfg), va_driver);
    let run = c.args(args).env("LC_ALL", "C").stderr(Stdio::null()).output();
    // The first run after an installation looks at each plugin: a minute on a slow board.
    let out = tokio::time::timeout(std::time::Duration::from_secs(120), run).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Is a GStreamer element installed?
pub async fn element_exists(cfg: &Config, element: &str) -> bool {
    inspect(cfg, &["--exists", element], None).await.is_some()
}

/// Spawn `gst-launch-1.0` with stdout (media) and stderr (diagnostics) piped.
///
/// No core dumps (D136): an encoder plugin that crashes (Vulkan Video does,
/// at the end of a stream) must not write the picture it held to disk, nor
/// fill a small SD card. The crash is reported by [`describe_exit`] and counts
/// as one failure towards the software fallback like any other.
pub fn spawn(cfg: &Config, args: &[String]) -> std::io::Result<Child> {
    spawn_with(cfg, args, None, false)
}

/// [`spawn`] with a VA driver ([`Candidate::va_driver`]). `background`: behind the
/// other programs, so that a measurement does not take the processor from the video.
pub fn spawn_with(cfg: &Config, args: &[String], va_driver: Option<&str>, background: bool) -> std::io::Result<Child> {
    start(gst_command(&cfg.video.gst_launch, va_driver), args, background)
}

/// What the light stream sends.
#[cfg(unix)]
pub type LightOut = tokio::net::unix::pipe::Receiver;
#[cfg(not(unix))]
pub type LightOut = tokio::io::Empty;

/// [`spawn_with`] for a pipeline with two streams: the light one comes out of the second
/// value. The child writes to it through its standard input (`LIGHT_FD` in `video.rs`).
pub fn spawn_two(cfg: &Config, args: &[String], va_driver: Option<&str>) -> std::io::Result<(Child, LightOut)> {
    #[cfg(unix)]
    {
        let (tx, rx) = tokio::net::unix::pipe::pipe()?;
        let mut c = gst_command(&cfg.video.gst_launch, va_driver);
        // The command owns the write end and closes it here after the start.
        c.stdin(Stdio::from(tx.into_blocking_fd()?));
        Ok((start(c, args, false)?, rx))
    }
    #[cfg(not(unix))]
    {
        let _ = (cfg, args, va_driver);
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

fn start(mut c: Command, args: &[String], background: bool) -> std::io::Result<Child> {
    c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    // SAFETY: setrlimit and nice are async-signal-safe; nothing else runs in the child before exec.
    unsafe {
        c.pre_exec(move || {
            let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            libc::setrlimit(libc::RLIMIT_CORE, &none);
            if background {
                libc::nice(10);
            }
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

/// Shell-quoted command line, for logs and `tapkvm-server pipeline`.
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

    /// The two streams of one process do not mix, and both end with it.
    #[tokio::test]
    async fn a_child_with_two_streams() {
        use tokio::io::AsyncReadExt;
        let mut cfg = crate::config::Config::default();
        cfg.video.gst_launch = "/bin/sh".into();
        let (child, mut light) = spawn_two(&cfg, &["-c".into(), "echo main; echo light >&0".into()], None).unwrap();
        let mut text = String::new();
        light.read_to_string(&mut text).await.unwrap();
        assert_eq!(text, "light\n");
        assert_eq!(String::from_utf8_lossy(&child.wait_with_output().await.unwrap().stdout), "main\n");
        cfg.video.gst_launch = "/nonexistent/gst-launch-1.0".into();
        assert!(spawn_two(&cfg, &[], None).is_err());
    }
}

#[cfg(all(test, unix))]
mod detect_tests {
    use super::*;

    async fn detect_encoder(cfg: &Config) -> Encoder {
        crate::encoders::Encoders::default().choose(cfg).await.encoder
    }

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
