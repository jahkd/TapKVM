//! `encoders.rs` against a scripted GStreamer: encoders that crash, hang, fail or send
//! nothing are skipped, and nothing here needs a GPU, `/dev` or `/sys`.

use super::*;

use crate::pipeline::limit::Rates;
use crate::pipeline::{LINUX_ORDER, VaRate};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// One element of the fake GStreamer: its name, what `gst-launch-1.0` does with it (a
/// line of shell), and what `gst-inspect-1.0` prints about it.
type Fake<'a> = (&'a str, &'a str, &'a str);

const WORKS: &str = "cat \"$D/au.bin\"; exit 0";
const CRASHES: &str = "cat \"$D/au.bin\"; kill -SEGV $$";
const HANGS: &str = "cat \"$D/au.bin\"; exec sleep 60";
const FAILS: &str = "echo 'Setting pipeline to PAUSED ...' >&2; echo 'ERROR: from element /GstPipeline:pipeline0/enc: Could not open the device' >&2; exit 1";
const SILENT: &str = "exit 0";

const VBR: &str = "  Long-name                VA-API H.264 Encoder in Fast Graphics
  device-path         : DRM device path
                        flags: readable
                        String. Default: \"/dev/dri/renderD128\"

  rate-control        : The desired rate control mode for the encoder
                        flags: readable, writable
                        Enum \"GstVaEncoderRateControl\" Default: 2, \"cbr\"
                           (2): cbr              - Constant Bitrate
                           (4): vbr              - Variable Bitrate
                           (16): cqp              - Constant Quantizer

  ref-frames          : Number of reference frames
                           (4): vbr              - not a mode
";

fn script(p: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(p, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    // See `with_elements` in pipeline/mod.rs: another thread can hold the file open.
    for _ in 0..200 {
        match std::process::Command::new(p).arg("--warm-up").output() {
            Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(Duration::from_millis(5)),
            _ => break,
        }
    }
}

/// A folder with the fake programs and `root`, which stands in for `/`. `log` gets the
/// element and `LIBVA_DRIVER_NAME` of each encode. With `needs`, the VA elements are
/// there only if this variable has that value ("": only if it is not set, "*": always).
/// `<element>.<driver>.txt` is what `gst-inspect-1.0` prints with that driver.
fn rig(name: &str, elements: &[Fake], needs: &str) -> (Config, Encoders, PathBuf) {
    let dir = crate::testtmp::dir(&format!("enc-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("root")).unwrap();
    let mut au = vec![];
    for (t, body) in [(9u8, &[0xf0u8][..]), (7, &[0x64, 0x00, 0x28, 0xac]), (8, &[0xee, 0x3c, 0x80]), (5, &[0x88, 0x84, 0x00])] {
        au.extend_from_slice(&[0, 0, 0, 1, 0x60 | t]);
        au.extend_from_slice(body);
    }
    std::fs::write(dir.join("au.bin"), au).unwrap();
    let (mut runs, mut list, mut known) = (String::new(), String::new(), String::new());
    for (e, run, about) in elements {
        runs += &format!("  *' {e} '*) echo \"{e} $LIBVA_DRIVER_NAME\" >> \"$D/log\"; {run} ;;\n");
        list += &format!("plugin:  {e}: An encoder\n");
        std::fs::write(dir.join(format!("{e}.txt")), about).unwrap();
        let hidden = e.starts_with("va");
        known += &format!(
            "  {e}) {}cat \"$D/{e}.$LIBVA_DRIVER_NAME.txt\" 2>/dev/null || cat \"$D/{e}.txt\"; exit 0 ;;\n",
            if hidden { "[ \"$N\" = '*' ] || [ \"$LIBVA_DRIVER_NAME\" = \"$N\" ] || exit 1; " } else { "" }
        );
    }
    let d = format!("D='{}'\nN='{needs}'", dir.display());
    script(&dir.join("gst-launch-1.0"), &format!("{d}\ncase \"$*\" in\n{runs}esac\nexit 9"));
    std::fs::write(dir.join("list.txt"), list).unwrap();
    script(
        &dir.join("gst-inspect-1.0"),
        &format!(
            "{d}\n[ $# = 0 ] && {{ cat \"$D/list.txt\"; exit 0; }}\n[ \"$1\" = --exists ] && shift\ncase \"$1\" in\n  --version) echo 'gst-inspect-1.0 version 1.28.2'; exit 0 ;;\n{known}esac\nexit 1"
        ),
    );
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    cfg.video.gst_launch = dir.join("gst-launch-1.0").to_string_lossy().into_owned();
    cfg.video.encoder = "auto".into();
    cfg.server.data_dir = dir.join("data");
    let e = Encoders { root: dir.join("root"), trial_limit: Duration::from_secs(5), ..Default::default() };
    (cfg, e, dir)
}

fn log(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("log")).unwrap_or_default().lines().map(|l| l.trim().to_string()).collect()
}

/// The reason of an element on the admin page.
fn reason(e: &Encoders, element: &str) -> String {
    let v = e.json(Backend::Uvc);
    let row =
        v["encoders"].as_array().unwrap().iter().find(|r| r["element"] == element).unwrap_or_else(|| panic!("{element}: {v}")).clone();
    assert_eq!(row["state"], "failed", "{row}");
    row["reason"].as_str().unwrap().to_string()
}

/// The point of the whole module: a crash, an error, an empty stream and a hang cost
/// some seconds, and the next encoder is used.
#[tokio::test]
async fn encoders_that_crash_fail_hang_or_send_nothing_are_skipped() {
    let all = [
        ("nvh264enc", CRASHES, ""),
        ("vah264enc", FAILS, VBR),
        ("vah264lpenc", SILENT, VBR),
        ("qsvh264enc", HANGS, ""),
        ("x264enc", WORKS, ""),
    ];
    let (cfg, mut e, dir) = rig("skip", &all, "");
    e.trial_limit = Duration::from_secs(4);
    let start = Instant::now();
    assert_eq!(e.choose(&cfg).await, Encoder::X264.into());
    assert!(start.elapsed() < Duration::from_secs(20), "a hang ends at the limit: {:?}", start.elapsed());
    assert!(reason(&e, "nvh264enc").contains("SIGSEGV"), "{}", reason(&e, "nvh264enc"));
    let why = reason(&e, "vah264enc");
    assert!(why.contains("Could not open the device") && !why.contains("PAUSED"), "{why}");
    assert!(reason(&e, "vah264lpenc").contains("no picture"));
    assert!(reason(&e, "qsvh264enc").contains("did not finish"));
    assert_eq!(log(&dir).iter().filter(|l| *l == "qsvh264enc").count(), 1, "a hang is not repeated");
    // A hardware encoder gets a second test: at the start of a board it can be too early.
    assert_eq!(log(&dir).iter().filter(|l| *l == "nvh264enc").count(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The first that works is used and the start does not wait for the others.
#[tokio::test]
async fn the_first_that_works_is_used_and_the_rest_is_tested_later() {
    let all =
        [("nvh264enc", WORKS, "  Long-name                NVENC H.264 Video Encoder"), ("vah264enc", FAILS, VBR), ("x264enc", WORKS, "")];
    let (cfg, e, dir) = rig("first", &all, "");
    assert_eq!(e.choose(&cfg).await, Encoder::Nvenc.into());
    assert_eq!(log(&dir), ["nvh264enc"]);
    e.rest(&cfg).await;
    assert_eq!(log(&dir), ["nvh264enc", "vah264enc", "x264enc"]);
    let v = e.json(Backend::Uvc);
    let states: Vec<_> = v["encoders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["element"].as_str().unwrap(), r["state"].as_str().unwrap(), r["selected"].as_bool().unwrap()))
        .collect();
    assert_eq!(states, [("nvh264enc", "works", true), ("vah264enc", "failed", false), ("x264enc", "works", false)]);
    assert_eq!(v["encoders"][0]["name"], "NVENC H.264 Video Encoder");
    assert_eq!(v["encoders"][1]["device"], "/dev/dri/renderD128");
    assert_eq!(v["testing"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// If each test fails, the test can be wrong (a GStreamer without the test picture).
/// The first encoder is used, as before 1.6.0.
#[tokio::test]
async fn a_test_that_nothing_passes_does_not_take_the_encoder_away() {
    let (cfg, e, dir) = rig("none", &[("v4l2h264enc", FAILS, ""), ("x264enc", FAILS, "")], "");
    assert_eq!(e.choose(&cfg).await.encoder, Encoder::V4l2);
    let _ = std::fs::remove_dir_all(&dir);
    let (cfg, e, dir) = rig("empty", &[], "");
    assert_eq!(e.choose(&cfg).await.encoder, Encoder::X264);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The encoder in use stops working: the next one that works, hardware before software.
#[tokio::test]
async fn the_fallback_takes_the_next_encoder_that_works() {
    let all = [("nvh264enc", WORKS, ""), ("vah264enc", CRASHES, VBR), ("qsvh264enc", WORKS, ""), ("x264enc", WORKS, "")];
    let (cfg, e, dir) = rig("fallback", &all, "");
    let first = e.choose(&cfg).await;
    let second = e.fall_back(&cfg, &first, "video stalled").await.unwrap();
    assert_eq!(second.encoder, Encoder::Qsv, "VA crashes, so it is skipped");
    assert_eq!(e.selected(), Some(second.clone()));
    assert!(reason(&e, "nvh264enc").contains("stopped working while the server used it: video stalled"));
    let third = e.fall_back(&cfg, &second, "again").await.unwrap();
    assert_eq!(third.encoder, Encoder::X264);
    assert_eq!(e.fall_back(&cfg, &third, "again").await, None, "nothing is left");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `encoder =` in the config file: used without a test, also when it does not work.
#[tokio::test]
async fn a_configured_encoder_is_used_and_its_test_is_only_shown() {
    let (mut cfg, e, dir) = rig("config", &[("nvh264enc", WORKS, ""), ("vah264enc", FAILS, VBR), ("x264enc", WORKS, "")], "");
    cfg.video.encoder = "va".into();
    assert_eq!(e.choose(&cfg).await.encoder, Encoder::Va);
    assert!(log(&dir).is_empty(), "no test before the picture");
    e.rest(&cfg).await;
    assert_eq!(e.selected().unwrap().encoder, Encoder::Va);
    assert!(reason(&e, "vah264enc").contains("Could not open"));
    assert!(e.json(Backend::Uvc)["notes"][0].as_str().unwrap().contains("config file selects the encoder va"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The first GPU cannot encode, the second one has its own element.
#[tokio::test]
async fn a_second_gpu_is_found() {
    let second = VBR.replace("renderD128", "renderD129");
    let all = [
        ("nvh264enc", FAILS, ""),
        ("nvh264device1enc", FAILS, ""),
        ("vah264enc", FAILS, VBR),
        ("varenderD129h264enc", WORKS, second.as_str()),
        ("x264enc", WORKS, ""),
    ];
    let (cfg, mut e, dir) = rig("second", &all, "");
    e.again_after = Duration::ZERO;
    let c = e.choose(&cfg).await;
    assert_eq!((c.encoder, c.element.as_str()), (Encoder::Va, "varenderD129h264enc"));
    let mut order = log(&dir);
    order.dedup();
    assert_eq!(order, ["nvh264enc", "nvh264device1enc", "vah264enc", "varenderD129h264enc"], "NVIDIA, then VA");
    assert!(trial::trial_args(&c, true).contains(&"varenderD129h264enc".to_string()));
    for pc in [true, false] {
        let colours = trial::trial_args(&c, pc).iter().any(|a| a.ends_with("format=NV12,colorimetry=2:4:7:1"));
        assert_eq!(colours, pc, "the test has the text of the real pipeline");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `LIBVA_DRIVER_NAME` of the service hides a GPU: the probe and the encoder run without it.
/// Where only that driver works, they run with it.
#[tokio::test]
async fn the_va_driver_variable_does_not_hide_a_gpu() {
    let all = [("vah264enc", WORKS, VBR), ("x264enc", WORKS, "")];
    let (cfg, mut e, dir) = rig("libva", &all, "");
    e.va_driver = Some("nvidia".into());
    let c = e.choose(&cfg).await;
    assert_eq!((c.encoder, c.va_driver.as_deref()), (Encoder::Va, None));
    assert_eq!(log(&dir), ["vah264enc"], "the variable was not set for the encoder");
    let note = e.json(Backend::Uvc)["notes"][0].as_str().unwrap().to_string();
    assert!(note.contains("LIBVA_DRIVER_NAME=nvidia") && note.contains("does not use it"), "{note}");
    let _ = std::fs::remove_dir_all(&dir);

    let (cfg, mut e, dir) = rig("libva-needed", &all, "i965");
    e.va_driver = Some("i965".into());
    let c = e.choose(&cfg).await;
    assert_eq!((c.encoder, c.va_driver.as_deref()), (Encoder::Va, Some("i965")));
    assert_eq!(log(&dir), ["vah264enc i965"]);
    assert!(e.json(Backend::Uvc)["notes"][0].as_str().unwrap().contains("TapKVM uses it"));
    let _ = std::fs::remove_dir_all(&dir);

    // The element is there with each driver, but it encodes only with the one of the variable.
    let only = "[ \"$LIBVA_DRIVER_NAME\" = i965 ] || exit 1; cat \"$D/au.bin\"; exit 0";
    let all = [("vah264enc", only, VBR), ("qsvh264enc", WORKS, ""), ("x264enc", WORKS, "")];
    for configured in ["auto", "va"] {
        let (mut cfg, mut e, dir) = rig("libva-encodes", &all, "*");
        cfg.video.encoder = configured.into();
        e.va_driver = Some("i965".into());
        let c = e.choose(&cfg).await;
        assert_eq!((c.encoder, c.va_driver.as_deref()), (Encoder::Va, Some("i965")), "{configured}");
        assert_eq!(log(&dir), ["vah264enc", "vah264enc", "vah264enc i965"], "{configured}: without it first");
        let v = e.json(Backend::Uvc);
        assert_eq!((&v["encoders"][0]["state"], &v["encoders"][0]["selected"]), (&json!("works"), &json!(true)));
        assert!(v["notes"][0].as_str().unwrap().contains("TapKVM uses it for vah264enc"), "{v}");
        // "Test again" while it makes the picture: it keeps its driver.
        e.again(&cfg, Some(&c)).await;
        assert_eq!(e.selected(), Some(c), "{configured}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Without the variable, the driver has only a constant quality.
    let cqp = VBR.replace("): cbr ", "): x ").replace("): vbr   ", "): y   ");
    assert_eq!(pipeline::va_rate(&cqp), None);
    let (cfg, mut e, dir) = rig("libva-rate", &[("vah264enc", WORKS, &cqp), ("x264enc", WORKS, "")], "*");
    std::fs::write(dir.join("vah264enc.i965.txt"), VBR).unwrap();
    e.va_driver = Some("i965".into());
    let c = e.choose(&cfg).await;
    assert_eq!((c.encoder, c.va_rate, c.va_driver.as_deref()), (Encoder::Va, VaRate::Vbr, Some("i965")));
    assert_eq!(log(&dir), ["vah264enc i965"]);
    let _ = std::fs::remove_dir_all(&dir);

    // It works with neither: the reason names both tries, and the next encoder is used.
    let (cfg, mut e, dir) = rig("libva-neither", &[("vah264enc", FAILS, VBR), ("x264enc", WORKS, "")], "*");
    e.va_driver = Some("i965".into());
    assert_eq!(e.choose(&cfg).await.encoder, Encoder::X264);
    let why = reason(&e, "vah264enc");
    assert!(why.contains("Could not open the device") && why.contains("LIBVA_DRIVER_NAME=i965"), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The apps before 1.6.0 play a VA stream only with the Constrained Baseline profile. A
/// driver that offers it and then refuses it gets the text of 1.5.1.
#[tokio::test]
async fn a_va_encoder_sends_baseline_where_the_driver_can() {
    let offers =
        format!("{VBR}\n      video/x-h264\n                profile: {{ (string)constrained-baseline, (string)main }} (GstValueList)\n");
    assert!(pipeline::va_baseline(&offers) && !pipeline::va_baseline(VBR));
    let refuses = "case \"$*\" in *constrained-baseline*) echo 'ERROR: not negotiated' >&2; exit 1 ;; esac; cat \"$D/au.bin\"; exit 0";
    for (about, run, configured, baseline, starts) in [
        (offers.as_str(), WORKS, "auto", true, 1),
        (VBR, WORKS, "auto", false, 1),
        // The start tests a hardware encoder two times. After the test without the profile, it
        // gets one more with it.
        (offers.as_str(), refuses, "auto", false, 4),
        (offers.as_str(), refuses, "va", false, 4),
    ] {
        let (mut cfg, e, dir) = rig("baseline", &[("vah264enc", run, about), ("x264enc", WORKS, "")], "");
        cfg.video.encoder = configured.into();
        let c = e.choose(&cfg).await;
        assert_eq!((c.encoder, c.va_baseline), (Encoder::Va, baseline), "{configured}: {run}");
        assert_eq!(log(&dir), vec!["vah264enc"; starts], "{run}");
        for (pc, asks) in [(true, baseline), (false, false)] {
            let text = trial::trial_args(&c, pc).join(" ");
            assert_eq!(text.contains(" rate-control=vbr ! video/x-h264,profile=constrained-baseline ! "), asks, "pc {pc}: {text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    // It works in no way: the reason is the one of the text of 1.5.1, and the next one is used.
    let (cfg, e, dir) = rig("baseline-fails", &[("vah264enc", FAILS, &offers), ("x264enc", WORKS, "")], "");
    assert_eq!(e.choose(&cfg).await.encoder, Encoder::X264);
    assert!(reason(&e, "vah264enc").contains("Could not open the device"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// One short failure says nothing about the profile: the first test and the one without the
/// profile are not enough to give it up.
#[tokio::test]
async fn a_busy_device_does_not_take_the_baseline_profile_away() {
    let offers = format!("{VBR}\n                profile: {{ (string)constrained-baseline, (string)main }} (GstValueList)\n");
    let once = "[ -e \"$D/was-busy\" ] || { : > \"$D/was-busy\"; echo 'ERROR: device busy' >&2; exit 1; }; cat \"$D/au.bin\"; exit 0";
    let all = [("nvh264enc", WORKS, ""), ("vah264enc", once, offers.as_str()), ("x264enc", WORKS, "")];
    let (cfg, e, dir) = rig("baseline-busy", &all, "");
    let first = e.choose(&cfg).await;
    e.rest(&cfg).await;
    let second = e.fall_back(&cfg, &first, "video stalled").await.unwrap();
    assert_eq!((second.encoder, second.va_baseline), (Encoder::Va, true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn va_takes_vbr_else_cbr_and_never_a_constant_quality() {
    let without = |mode: &str| {
        VBR.lines()
            .filter(|l| !l.contains(&format!("): {mode} ")) || l.contains("not a mode"))
            .map(|l| format!("{l}\n"))
            .collect::<String>()
    };
    let cbr = without("vbr");
    assert_eq!(pipeline::va_rate(VBR), Some(VaRate::Vbr));
    assert_eq!(pipeline::va_rate(&cbr), Some(VaRate::Cbr));
    assert_eq!(pipeline::va_rate("no such property"), Some(VaRate::Vbr), "an unknown text changes nothing");
    let cqp: String = cbr.lines().filter(|l| !l.contains("): cbr ")).map(|l| format!("{l}\n")).collect();
    assert_eq!(pipeline::va_rate(&cqp), None);

    let (cfg, e, dir) = rig("rate", &[("vah264enc", WORKS, &cqp), ("vah264lpenc", WORKS, &cbr), ("x264enc", WORKS, "")], "");
    let c = e.choose(&cfg).await;
    assert_eq!((c.encoder, c.va_rate), (Encoder::VaLp, VaRate::Cbr));
    assert!(trial::trial_args(&c, true).contains(&"rate-control=cbr".to_string()));
    assert!(reason(&e, "vah264enc").contains("HuC"));
    assert_eq!(log(&dir), ["vah264lpenc"], "the other one is not even started");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_real_names_of_more_gpus_count() {
    let list = "va:  varenderD130h264enc: x\nva:  varenderD129h264enc: x\nva:  varenderD129h264lpenc: x\nva:  varenderD129h265enc: x\n\
                va:  varenderDxh264enc: x\nva:  varenderD1;rmh264enc: x\nnvcodec:  nvh264device1enc: x\nqsv:  qsvh264device1enc: x\ngarbage\n";
    assert_eq!(pipeline::more_elements(list, Encoder::Va), ["varenderD129h264enc", "varenderD130h264enc"]);
    assert_eq!(pipeline::more_elements(list, Encoder::VaLp), ["varenderD129h264lpenc"]);
    assert_eq!(pipeline::more_elements(list, Encoder::Nvenc), ["nvh264device1enc"]);
    assert_eq!(pipeline::more_elements(list, Encoder::Qsv), ["qsvh264device1enc"]);
    assert!(pipeline::more_elements(list, Encoder::X264).is_empty());
}

/// The test runs exactly the options that the stream runs.
#[test]
fn the_test_uses_the_options_of_the_stream() {
    for e in LINUX_ORDER {
        let a = trial::trial_args(&e.into(), true).join(" ");
        assert!(a.starts_with("-q videotestsrc is-live=true num-buffers=5 ! video/x-raw,width=640,height=360,framerate=30/1 ! "), "{a}");
        assert!(a.contains(e.element()) && a.ends_with("fdsink fd=1 sync=false"), "{a}");
        let (level, frames) = trial::SPEED_LEVELS[2];
        let s = trial::speed_args(&e.into(), level, frames).join(" ");
        assert!(s.contains("num-buffers=120") && s.contains("format=YUY2,width=3840,height=2160") && !s.contains("is-live"), "{s}");
    }
    let a = trial::trial_args(&Encoder::Nvenc.into(), true).join(" ");
    assert!(
        a.contains(
            "! videoconvert ! video/x-raw,format=NV12,colorimetry=2:4:7:1 ! nvh264enc bitrate=1000 gop-size=30 zerolatency=true ! h264parse"
        ),
        "{a}"
    );
}

/// A GPU that does not answer: its element is there, without its options.
#[tokio::test]
async fn an_encoder_without_its_options_gets_a_plain_reason() {
    let run = "echo 'WARNING: erroneous pipeline: no property \"bitrate\" in element \"nvh264enc\"' >&2; exit 1";
    let (cfg, e, dir) = rig("options", &[("nvh264enc", run, ""), ("x264enc", WORKS, "")], "");
    assert_eq!(e.choose(&cfg).await.encoder, Encoder::X264);
    let why = reason(&e, "nvh264enc");
    assert!(why.contains("does not offer the options") && why.contains("\"bitrate\""), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Frames in a steady time: `n` pictures with `pause` between them.
fn frames(n: u32, pause: &str) -> String {
    format!("i=0; while [ $i -lt {n} ]; do cat \"$D/au.bin\"; sleep {pause}; i=$((i+1)); done; exit 0")
}

#[tokio::test]
async fn the_speed_counts_pictures_and_a_failure_is_no_result() {
    let slow = frames(60, "0.02");
    // 60 pictures, then one more, and then it hangs.
    let hangs = "cat \"$D/many.bin\"; sleep 0.02; cat \"$D/many.bin\"; exec sleep 600";
    let all = [("nvh264enc", slow.as_str(), ""), ("qsvh264enc", hangs, ""), ("vah264enc", FAILS, VBR), ("x264enc", SILENT, "")];
    let (cfg, _, dir) = rig("speed", &all, "");
    std::fs::write(dir.join("many.bin"), std::fs::read(dir.join("au.bin")).unwrap().repeat(60)).unwrap();
    let (level, n) = trial::SPEED_LEVELS[0];
    // 59 pauses of 20 ms at least, and the whole call needs longer than the pictures.
    let start = Instant::now();
    let fps = trial::speed(&cfg, &Encoder::Nvenc.into(), level, n, Duration::from_secs(60)).await.unwrap();
    let least = (59.0 / start.elapsed().as_secs_f64()) as u32;
    assert!((least..=50).contains(&fps), "{least} to 50: {fps}");
    // It is cut at the limit and counted until then.
    let limit = Duration::from_secs(3);
    let start = Instant::now();
    assert!(trial::speed(&cfg, &Encoder::Qsv.into(), level, n, limit).await.is_some());
    assert!(start.elapsed() >= limit && start.elapsed() < Duration::from_secs(300), "{:?}", start.elapsed());
    assert_eq!(trial::speed(&cfg, &Encoder::Va.into(), level, n, Duration::from_secs(5)).await, None);
    assert_eq!(trial::speed(&cfg, &Encoder::X264.into(), level, n, Duration::from_secs(5)).await, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 240 pictures at once for the sizes in `sizes`, and an error for the others.
fn fast_in(sizes: &str) -> String {
    format!(
        "case \"$*\" in *num-buffers=5*) cat \"$D/au.bin\"; exit 0 ;; {sizes}) for i in 1 2 3 4; do cat \"$D/many.bin\"; sleep 0.02; done; exit 0 ;; esac; exit 1"
    )
}

/// The encoder was busy for two sizes. What failed is not saved as a speed of 0, and only
/// that is measured again, after a wait that grows.
#[tokio::test]
async fn a_failed_measurement_is_no_result_and_comes_again_later() {
    let (cfg, e, dir) = rig("retry", &[("nvh264enc", &fast_in("*height=1080*"), ""), ("x264enc", WORKS, "")], "");
    std::fs::write(dir.join("many.bin"), std::fs::read(dir.join("au.bin")).unwrap().repeat(60)).unwrap();
    let (app, _rx) = app_with(cfg, e);
    let e = &app.encoders;
    e.choose(&app.cfg).await;
    let saved = || -> Vec<Speed> { app.db.setting(KEY_SPEED).unwrap().map_or(vec![], |t| serde_json::from_str(&t).unwrap()) };
    let kept_back = |ago: u64| {
        let mut s = e.state.lock().unwrap();
        let l = s.later.as_mut().expect("a failure");
        l.since = tokio::time::Instant::now() - Duration::from_secs(ago);
        l.wait
    };
    measure_when_idle(&app).await;
    let first = saved().remove(0);
    assert!(first.p1080 > 90 && (first.p1440, first.p2160) == (0, 0), "{first:?}");
    let page = e.json(Backend::Uvc);
    assert_eq!((&page["speed"]["p1440"], page["speed"]["p1080"].as_u64()), (&serde_json::Value::Null, Some(first.p1080.into())));
    let reason = page["limit"]["reason"].as_str().unwrap();
    assert!(reason.contains("in 1080p") && reason.contains("not known") && !reason.contains(" 0 frames"), "{reason}");
    assert_eq!(e.limit(Backend::Uvc).auto.p1080, 60, "what worked counts");

    // Not all the time: the next try is after the wait, then after twice the wait.
    let runs = log(&dir).len();
    measure_when_idle(&app).await;
    assert_eq!(log(&dir).len(), runs, "not at once");
    let wait = kept_back(RETRY_FIRST.as_secs());
    assert_eq!(wait, RETRY_FIRST);
    measure_when_idle(&app).await;
    assert_eq!(log(&dir).len(), runs + 2, "only the two sizes that failed");
    assert_eq!(kept_back(0), RETRY_FIRST * 2);

    // The encoder is free now.
    script(&dir.join("gst-launch-1.0"), &format!("D='{}'\necho x >> \"$D/log\"\n{}", dir.display(), fast_in("*num-buffers=*")));
    kept_back(RETRY_FIRST.as_secs() * 2);
    measure_when_idle(&app).await;
    let now = saved().remove(0);
    assert!(now.p1440 > 90 && now.p2160 > 45 && now.p1080 == first.p1080, "{now:?}");
    assert_eq!((e.unmeasured(), e.state.lock().unwrap().later.is_none()), (None, true));

    // "Test again" while the encoder is busy: the old speed stays.
    script(&dir.join("gst-launch-1.0"), "exit 1");
    let c = e.selected().unwrap();
    e.measure(&app.cfg, &c, true, std::future::pending()).await;
    assert_eq!(e.speed_of(&c), Some(now.clone()));
    // The same while the computer is busy: 12 pictures in 0.2 s or more. The better result of
    // each size stays. A lower one of before does not.
    let busy = "i=0; while [ $i -lt 12 ]; do cat \"$D/au.bin\"; sleep 0.02; i=$((i+1)); done";
    script(&dir.join("gst-launch-1.0"), &format!("D='{}'\n{busy}", dir.display()));
    e.state.lock().unwrap().speeds[0].p1440 = 1;
    e.measure(&app.cfg, &c, true, std::future::pending()).await;
    let after = e.speed_of(&c).unwrap();
    assert_eq!((after.p1080, after.p2160), (now.p1080, now.p2160));
    assert!(after.p1440 > 1 && after.p1440 <= 50, "{after:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nothing works in the measurement: nothing is saved, and the limit stays the basic one.
#[tokio::test]
async fn a_measurement_without_a_result_saves_nothing() {
    let (cfg, e, dir) = rig("no-speed", &[("nvh264enc", &fast_in("nothing"), ""), ("x264enc", WORKS, "")], "");
    let (app, _rx) = app_with(cfg, e);
    app.encoders.choose(&app.cfg).await;
    measure_when_idle(&app).await;
    assert_eq!(app.db.setting(KEY_SPEED).unwrap(), None);
    assert_eq!((app.encoders.limit(Backend::Uvc).auto, app.encoders.json(Backend::Uvc)["speed"].is_null()), (Rates::BASIC, true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The measurement ends at once when a viewer comes, and when the encoder changes: by a
/// person, or because the one in use failed. It saves nothing and comes again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_measurement_makes_way_for_a_viewer_and_another_encoder() {
    use crate::tests::eventually;
    let run = "case \"$*\" in *num-buffers=5*) cat \"$D/au.bin\"; exit 0 ;; esac; echo $$ > \"$D/pid.new\"; mv \"$D/pid.new\" \"$D/pid\"; exec sleep 60";
    for what in ["viewer", "mode", "failure"] {
        let (cfg, e, dir) = rig(&format!("way-{what}"), &[("nvh264enc", run, ""), ("x264enc", WORKS, "")], "");
        let (app, _rx) = app_with(cfg, e);
        let nv = app.encoders.choose(&app.cfg).await;
        let task = tokio::spawn({
            let app = app.clone();
            async move { measure_when_idle(&app).await }
        });
        eventually("the measurement runs", 20, || dir.join("pid").exists()).await;
        let pid: i32 = std::fs::read_to_string(dir.join("pid")).unwrap().trim().parse().unwrap();
        // The measurement itself has 8 seconds for each size.
        let soon = Duration::from_secs(5);
        let viewer = (what == "viewer").then(|| app.hub.register("a".into(), None, "d".into(), "linux".into(), "1.1.1.1".into()));
        match what {
            "mode" => {
                want(&app, "software");
                tokio::time::timeout(soon, follow_mode(app.clone())).await.expect("the new encoder waits for the measurement");
                assert_eq!(app.encoders.selected().unwrap().encoder, Encoder::X264);
            }
            "failure" => {
                let next = tokio::time::timeout(soon, app.encoders.fall_back(&app.cfg, &nv, "it stopped")).await;
                assert_eq!(next.expect("the fallback waits").unwrap().encoder, Encoder::X264);
            }
            _ => {}
        }
        tokio::time::timeout(soon, task).await.unwrap_or_else(|_| panic!("{what}: the measurement goes on")).unwrap();
        // SAFETY: signal 0 only asks if the process is there.
        eventually("its program ended", 5, || unsafe { libc::kill(pid, 0) } != 0).await;
        assert_eq!(app.db.setting(KEY_SPEED).unwrap(), None, "{what}");
        assert!(app.encoders.state.lock().unwrap().later.is_none(), "{what}: to stop is not to fail");
        if let Some(v) = viewer {
            assert_eq!(app.encoders.unmeasured(), Some(nv), "it comes again");
            app.hub.unregister(v.id);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The measurement decides the limit on a PC. It belongs to one encoder and one set of
/// drivers, and an ARM board never measures.
#[tokio::test]
async fn a_measurement_belongs_to_its_hardware_and_never_runs_on_arm() {
    let (cfg, mut e, dir) = rig("key", &[("nvh264enc", WORKS, ""), ("x264enc", WORKS, "")], "");
    let nv = e.choose(&cfg).await;
    e.rest(&cfg).await;
    assert_eq!(e.limit(Backend::Uvc).auto.p1080, 30, "not measured yet");
    assert_eq!(e.unmeasured(), Some(nv.clone()));
    let s = Speed { key: e.speed_key(&nv), p1080: 271, p1440: 141, p2160: 69, at: 1 };
    let kept: Speed = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    e.state.lock().unwrap().speeds = vec![kept];
    assert_eq!(e.unmeasured(), None);
    let l = e.limit(Backend::Uvc);
    assert_eq!(l.auto, Rates { p720: 60, p1080: 60, p1200: 60, p1440: 60, p2160: 30 });
    assert!(l.reason.contains("271 frames"));
    assert_eq!(e.limit(Backend::Tc358743).auto.p1080, 30, "the HDMI board stays the limit");
    assert_eq!(e.json(Backend::Uvc)["speed"]["p1440"], 141);

    // A measurement of another encoder ends after the admin went back to this one.
    e.measure(&cfg, &Encoder::X264.into(), true, std::future::pending()).await;
    assert_eq!((e.limit(Backend::Uvc).auto.p1440, e.unmeasured()), (60, None), "the speed of the encoder in use stays");

    // Another encoder, then another driver.
    e.fall_back(&cfg, &nv, "x").await;
    assert_eq!((e.limit(Backend::Uvc).auto.p1080, e.unmeasured()), (30, None), "x264enc is measured");
    e.select(nv.clone());
    assert_eq!(e.unmeasured(), None);
    e.state.lock().unwrap().versions += "new driver";
    assert_eq!(e.unmeasured(), Some(nv));
    e.pc = false;
    assert_eq!(e.unmeasured(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn app_with(cfg: Config, e: Encoders) -> (Arc<App>, tokio::sync::mpsc::Receiver<SupervisorCmd>) {
    let (mut app, rx) = crate::tests::test_app_with(cfg);
    Arc::get_mut(&mut app).unwrap().encoders = e;
    (app, rx)
}

/// "Test again" after the admin repaired a driver: the better encoder takes over.
#[tokio::test]
async fn a_new_test_finds_a_repaired_encoder_and_restarts_the_video() {
    let run = format!("[ -e \"$D/repaired\" ] || exit 1; {}", fast_in("*num-buffers=*"));
    let (cfg, e, dir) = rig("again", &[("nvh264enc", &run, ""), ("x264enc", WORKS, "")], "");
    std::fs::write(dir.join("many.bin"), std::fs::read(dir.join("au.bin")).unwrap().repeat(60)).unwrap();
    let (app, mut rx) = app_with(cfg, e);
    assert_eq!(app.encoders.choose(&app.cfg).await.encoder, Encoder::X264);
    test_again(app.clone(), app.encoders.try_start().unwrap()).await;
    // The ladder is compared again after each measurement. The video goes on.
    assert!(matches!(rx.try_recv(), Ok(SupervisorCmd::ApplyQuality)));
    assert!(rx.try_recv().is_err(), "the same encoder: no restart");
    std::fs::write(dir.join("repaired"), "").unwrap();
    let one = app.encoders.try_start().unwrap();
    assert!(app.encoders.try_start().is_none(), "one test at a time");
    assert_eq!(app.encoders.json(Backend::Uvc)["testing"], true);
    test_again(app.clone(), one).await;
    assert_eq!(app.encoders.selected().unwrap().encoder, Encoder::Nvenc);
    assert!(matches!(rx.try_recv(), Ok(SupervisorCmd::ApplyQuality)));
    assert!(matches!(rx.try_recv(), Ok(SupervisorCmd::Restart)));
    assert_eq!(app.caps.get(crate::capabilities::Feature::Encoder).reason, "GStreamer nvh264enc");
    // The measurement is kept for the next start.
    let kept: Vec<Speed> = serde_json::from_str(&app.db.setting(KEY_SPEED).unwrap().unwrap()).unwrap();
    assert_eq!(kept[0].key, app.encoders.speed_key(&Encoder::Nvenc.into()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The encoder that makes the picture is not tested: a small board has only one.
#[tokio::test]
async fn the_encoder_in_use_is_left_alone() {
    let (cfg, mut e, dir) = rig("in-use", &[("v4l2h264enc", FAILS, ""), ("x264enc", WORKS, "")], "");
    e.pc = false;
    let (app, mut rx) = app_with(cfg, e);
    app.encoders.select(Encoder::V4l2.into());
    app.hub.update_status(|s| s.input = tapkvm_proto::InputState::Locked);
    test_again(app.clone(), app.encoders.try_start().unwrap()).await;
    assert_eq!(app.encoders.selected().unwrap().encoder, Encoder::V4l2);
    assert_eq!(log(&dir), ["x264enc"]);
    assert!(rx.try_recv().is_err() && app.db.setting(KEY_SPEED).unwrap().is_none(), "no restart, no measurement");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The admin page: everyone with the dashboard sees the list, only `settings.manage` may
/// test, and the test is in the audit trail.
#[tokio::test]
async fn the_page_shows_the_list_and_only_a_settings_manager_tests_again() {
    use crate::tests::Http;
    use axum::http::StatusCode as S;
    let (cfg, e, dir) = rig("api", &[("nvh264enc", FAILS, ""), ("x264enc", WORKS, "")], "");
    gpu::tests::add_gpu(&dir.join("root"), "0000:0c:00.0", 0x1002, 0x164e, "amdgpu", Some("renderD128"));
    let (app, _rx) = app_with(cfg, e);
    app.encoders.choose(&app.cfg).await;
    let nobody = Http::new(&app);
    assert_eq!(nobody.get("/api/system/encoders").await.status, S::UNAUTHORIZED);
    assert_eq!(nobody.post("/api/system/encoders/test", json!({})).await.status, S::UNAUTHORIZED);

    let admin = crate::tests::perms::elevated_admin(&app).await;
    let user = json!({ "username": "looker", "password": "user-password-1", "role": "viewer" });
    let id = admin.post("/api/users", user).await.json["id"].as_i64().unwrap();
    let groups = json!({ "groups": [crate::perm::OPERATOR.id] });
    assert_eq!(admin.post(&format!("/api/users/{id}"), groups).await.status, S::OK);
    let mut looker = Http::new(&app);
    assert_eq!(looker.login_web("looker", "user-password-1", None).await.status, S::OK);
    let r = looker.get("/api/system/encoders").await;
    assert_eq!(r.status, S::OK);
    assert_eq!(r.json["encoders"][0]["state"], "failed");
    assert_eq!(looker.post("/api/system/encoders/test", json!({})).await.status, S::FORBIDDEN);

    let one = app.encoders.try_start().unwrap();
    assert_eq!(admin.post("/api/system/encoders/test", json!({})).await.status, S::CONFLICT, "one runs already");
    drop(one);
    assert_eq!(admin.post("/api/system/encoders/test", json!({})).await.status, S::OK);
    let end = Instant::now() + Duration::from_secs(20);
    let v = loop {
        let v = admin.get("/api/system/encoders").await.json;
        if v["testing"] == false && v["missing"].as_array().is_some_and(|m| !m.is_empty()) {
            break v;
        }
        assert!(Instant::now() < end, "{v}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(v["missing"][0]["reason"].as_str().unwrap().contains("plugin va is missing"), "{v}");
    let rows = app.db.audit_list(50, None, "").unwrap();
    assert_eq!(rows.iter().filter(|r| r.action == "hardware.encoder_test").count(), 1, "the refused ones did nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The short test ends at once, and the video of the server goes on: `pause` between pictures.
fn streams(pause: &str) -> String {
    format!("case \"$*\" in *num-buffers=5*) cat \"$D/au.bin\"; exit 0 ;; esac; while true; do cat \"$D/au.bin\"; sleep {pause}; done")
}

fn want(app: &App, mode: &str) {
    app.db.set_setting(KEY_MODE, mode).unwrap();
}

#[tokio::test]
async fn each_mode_selects_its_encoder_and_a_missing_one_falls_back() {
    let second = VBR.replace("renderD128", "renderD129");
    let all = [
        ("nvh264enc", WORKS, ""),
        ("vah264enc", FAILS, VBR),
        ("varenderD129h264enc", WORKS, second.as_str()),
        ("x264enc", FAILS, ""),
        ("openh264enc", WORKS, ""),
    ];
    let (mut cfg, e, dir) = rig("modes", &all, "");
    cfg.video.encoder = "openh264".into();
    let (app, mut rx) = app_with(cfg, e);
    for (mode, element, why) in [
        ("", "openh264enc", None),
        ("auto", "nvh264enc", None),
        ("software", "openh264enc", None),
        ("varenderD129h264enc", "varenderD129h264enc", None),
        ("vah264enc", "nvh264enc", Some("does not work now")),
        ("qsvh264enc", "nvh264enc", Some("does not have it now")),
        ("auto", "nvh264enc", None),
        // Not a value (a changed database): like no value.
        ("filesink", "openh264enc", None),
    ] {
        want(&app, mode);
        app.encoders.load(&app.db);
        assert_eq!(app.encoders.choose(&app.cfg).await.element, element, "{mode}");
        let said = app.encoders.instead();
        assert_eq!(said.is_some(), why.is_some(), "{mode}: {said:?}");
        if let Some(w) = why {
            let said = said.unwrap();
            assert!(said.contains(w) && said.contains(mode), "{said}");
            assert!(app.encoders.json(Backend::Uvc)["notes"].to_string().contains(w));
        }
    }
    // A change of the running server: a restart of the video only for another encoder.
    want(&app, "auto");
    follow_mode(app.clone()).await;
    assert!(matches!(rx.try_recv(), Ok(SupervisorCmd::Restart)));
    follow_mode(app.clone()).await;
    want(&app, "nvh264enc");
    follow_mode(app.clone()).await;
    assert!(rx.try_recv().is_err(), "the same encoder: the video goes on");
    // The selected encoder stops working later.
    let nv = app.encoders.selected().unwrap();
    assert_eq!(app.encoders.fall_back(&app.cfg, &nv, "GPU is lost").await.unwrap().element, "varenderD129h264enc");
    assert!(app.encoders.instead().unwrap().contains("nvh264enc is selected, but it stopped working"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The change comes while a test runs that began with the old setting.
#[tokio::test]
async fn a_change_during_a_test_wins() {
    let (cfg, e, dir) = rig("mode-busy", &[("nvh264enc", WORKS, ""), ("x264enc", WORKS, "")], "");
    let (app, mut rx) = app_with(cfg, e);
    app.encoders.choose(&app.cfg).await;
    app.encoders.rest(&app.cfg).await;
    let one = app.encoders.try_start().unwrap();
    want(&app, "software");
    let task = tokio::spawn(follow_mode(app.clone()));
    assert!(matches!(tokio::time::timeout(Duration::from_secs(5), rx.recv()).await, Ok(Some(SupervisorCmd::Restart))), "at once");
    assert_eq!(app.encoders.selected().unwrap().encoder, Encoder::X264);
    // The old test ends and selects what it found.
    app.encoders.select(Encoder::Nvenc.into());
    drop(one);
    task.await.unwrap();
    assert_eq!(app.encoders.selected().unwrap().encoder, Encoder::X264);
    assert!(matches!(rx.try_recv(), Ok(SupervisorCmd::Restart)), "the video follows");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn only_an_encoder_that_works_can_be_selected() {
    let (cfg, e, dir) = rig("mode-check", &[("nvh264enc", WORKS, ""), ("vah264enc", FAILS, VBR)], "");
    e.choose(&cfg).await;
    let check = async |v: &str| e.check_mode(&cfg, v).await;
    assert!(!e.is_complete());
    assert!(check("vah264enc").await.unwrap_err().contains("not tested yet. Try again"), "nobody looked for it yet");
    e.rest(&cfg).await;
    assert!(e.is_complete());
    for good in ["", "auto", "nvh264enc"] {
        assert_eq!(check(good).await, Ok(()), "{good}");
    }
    assert!(check("vah264enc").await.unwrap_err().contains("Could not open"));
    assert!(check("qsvh264enc").await.unwrap_err().contains("does not have"));
    let why = check("software").await.unwrap_err();
    assert!(why.contains("no software encoder") && why.contains("Install "), "{why}");
    for bad in ["x264enc ! filesink location=x", "filesink", "vulkanh264enc", "NVH264ENC", "varenderD1 h264enc", "auto "] {
        assert!(Mode::parse(bad).is_none(), "{bad}");
        assert!(check(bad).await.is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Test again" takes a while. Until the new result is there, the page has the old one, and
/// the encoder can be selected.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_old_results_stay_until_the_new_ones_are_there() {
    // The first test of each encoder is fast. Then nvh264enc waits.
    let waits = "[ ! -e \"$D/hold\" ] || : > \"$D/waits\"; while [ -e \"$D/hold\" ]; do sleep 0.02; done; cat \"$D/au.bin\"; exit 0";
    let run = format!("[ ! -e \"$D/broken\" ] || exit 1; {WORKS}");
    let all = [("nvh264enc", waits, ""), ("vah264enc", FAILS, VBR), ("x264enc", run.as_str(), "")];
    let (cfg, e, dir) = rig("old-rows", &all, "");
    let (app, _rx) = app_with(cfg, e);
    let e = &app.encoders;
    e.choose(&app.cfg).await;
    e.rest(&app.cfg).await;
    let names = || e.working().into_iter().map(|(n, _)| n).collect::<Vec<_>>();
    let states = || {
        let v = e.json(Backend::Uvc);
        v["encoders"].as_array().unwrap().iter().map(|r| format!("{} {}", r["element"], r["state"]).replace('"', "")).collect::<Vec<_>>()
    };
    let before = (names(), states());
    assert_eq!(before.0, ["nvh264enc", "x264enc"]);
    std::fs::write(dir.join("hold"), "").unwrap();
    std::fs::write(dir.join("broken"), "").unwrap();
    let task = tokio::spawn(test_again(app.clone(), e.try_start().unwrap()));
    crate::tests::eventually("the test", 20, || dir.join("waits").exists()).await;
    assert_eq!((names(), states()), before);
    assert!(!e.is_complete());
    for good in ["nvh264enc", "x264enc"] {
        assert_eq!(e.check_mode(&app.cfg, good).await, Ok(()), "{good}");
    }
    assert!(e.check_mode(&app.cfg, "vah264enc").await.unwrap_err().contains("Could not open"));
    assert!(e.check_mode(&app.cfg, "qsvh264enc").await.unwrap_err().contains("not tested yet"));
    std::fs::remove_file(dir.join("hold")).unwrap();
    task.await.unwrap();
    assert_eq!((names(), e.is_complete()), (vec!["nvh264enc".to_string()], true), "the new results");
    assert!(e.check_mode(&app.cfg, "qsvh264enc").await.unwrap_err().contains("does not have"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The background task: it tests what the start left out. On a PC, it then measures as soon as
/// nobody watches, and the supervisor gets to know it. On an ARM board, it ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_background_task_tests_and_measures_only_on_a_pc() {
    use crate::tests::eventually;
    for pc in [true, false] {
        let (cfg, mut e, dir) = rig("task", &[("nvh264enc", &fast_in("*num-buffers=*"), ""), ("x264enc", WORKS, "")], "");
        std::fs::write(dir.join("many.bin"), std::fs::read(dir.join("au.bin")).unwrap().repeat(60)).unwrap();
        e.pc = pc;
        let (app, mut rx) = app_with(cfg, e);
        let viewer = app.hub.register("a".into(), None, "d".into(), "linux".into(), "1.1.1.1".into());
        let task = tokio::spawn(run_with(app.clone(), Duration::ZERO, Duration::from_millis(10)));
        // It waits for the first choice.
        app.encoders.choose(&app.cfg).await;
        eventually("the other encoder", 20, || app.encoders.is_complete()).await;
        let saved = || app.db.setting(KEY_SPEED).unwrap();
        if pc {
            eventually("the capabilities", 20, || app.caps.get(crate::capabilities::Feature::Encoder).reason.contains("nvh264enc")).await;
            assert_eq!((saved(), task.is_finished()), (None, false), "somebody watches");
            app.hub.unregister(viewer.id);
            let told = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await;
            assert!(matches!(told, Ok(Some(SupervisorCmd::ApplyQuality))));
            assert!(saved().is_some() && !task.is_finished());
            task.abort();
        } else {
            app.hub.unregister(viewer.id);
            tokio::time::timeout(Duration::from_secs(20), task).await.expect("it ends").unwrap();
            assert!(app.caps.get(crate::capabilities::Feature::Encoder).reason.contains("nvh264enc"));
            assert!(saved().is_none() && rx.try_recv().is_err());
            assert_eq!(log(&dir), ["nvh264enc", "x264enc"], "one short test of each");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The page: both settings, who may change them, and what the audit trail keeps.
#[tokio::test]
async fn the_settings_page_changes_the_encoder_and_the_largest_video() {
    use crate::tests::Http;
    use axum::http::StatusCode as S;
    let (cfg, e, dir) =
        rig("mode-api", &[("nvh264enc", WORKS, "  Long-name                NVENC H.264 Video Encoder"), ("vah264enc", FAILS, VBR)], "");
    let (app, mut rx) = app_with(cfg, e);
    app.encoders.choose(&app.cfg).await;
    app.encoders.rest(&app.cfg).await;
    let a = crate::tests::perms::elevated_admin(&app).await;
    let v = a.get("/api/settings").await.json;
    assert_eq!((v["max_mode"].as_str(), v["encoder_mode"].as_str()), (Some("auto"), Some("")), "an old database has neither");
    assert_eq!(v["encoder_choices"], json!([{ "value": "nvh264enc", "label": "NVENC H.264 Video Encoder" }]));
    for bad in [
        json!({ "max_mode": "8k" }),
        json!({ "max_mode": "" }),
        json!({ "encoder_mode": "vah264enc" }),
        json!({ "encoder_mode": "software" }),
        json!({ "encoder_mode": "a ! b" }),
    ] {
        let mut b = bad.clone();
        b["audio_enabled"] = json!(false);
        assert_eq!(a.post("/api/settings", b).await.status, S::BAD_REQUEST, "{bad}");
    }
    assert_ne!(app.db.setting("audio.enabled").unwrap().as_deref(), Some("0"), "a bad value changes nothing at all");
    let commands = |rx: &mut tokio::sync::mpsc::Receiver<SupervisorCmd>| {
        std::iter::from_fn(|| rx.try_recv().ok()).map(|c| format!("{c:?}")).collect::<Vec<_>>()
    };
    commands(&mut rx);
    assert_eq!(a.post("/api/settings", json!({ "max_mode": "1080p60", "encoder_mode": "nvh264enc" })).await.status, S::OK);
    assert_eq!(commands(&mut rx), ["ApplyQuality", "Encoder"]);
    assert_eq!(a.post("/api/settings", json!({ "max_mode": "auto", "encoder_mode": "nvh264enc" })).await.status, S::OK);
    assert_eq!(commands(&mut rx), ["ApplyQuality"], "the encoder did not change");
    let rows = app.db.audit_list(50, None, "").unwrap();
    let said = |t: &str| rows.iter().any(|r| r.action == "settings.change" && r.target.contains(t));
    assert!(said("video.max_mode=1080p60 (was not set)") && said("video.max_mode=auto (was 1080p60)"));
    assert!(said("video.encoder_mode=nvh264enc (was not set)"));
    // `admin config` has the same rule and the same effect.
    use crate::control::{Ctl, execute};
    let commit = |v: &str| Ctl::ConfigCommit { changes: vec![(KEY_MODE.into(), Some(v.into()))] };
    let why = execute(&app.db, Some(&app), commit("vah264enc")).await.unwrap_err().to_string();
    assert!(why.contains("Could not open"), "{why}");
    execute(&app.db, Some(&app), commit("nvh264enc")).await.unwrap();
    commands(&mut rx);
    crate::settings_apply::apply(&app, &[KEY_MODE.into()]).await.unwrap();
    assert!(commands(&mut rx).contains(&"Encoder".to_string()));

    let user = json!({ "username": "looker", "password": "user-password-1", "role": "viewer" });
    let id = a.post("/api/users", user).await.json["id"].as_i64().unwrap();
    assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "groups": [crate::perm::OPERATOR.id] })).await.status, S::OK);
    let mut looker = Http::new(&app);
    assert_eq!(looker.login_web("looker", "user-password-1", None).await.status, S::OK);
    for b in [json!({ "max_mode": "2160p30" }), json!({ "encoder_mode": "auto" })] {
        assert_eq!(looker.post("/api/settings", b).await.status, S::FORBIDDEN);
    }
    assert_eq!(app.db.setting(KEY_MODE).unwrap().as_deref(), Some("nvh264enc"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The setting of the second stream: who may change it, what the audit log keeps, and that
/// "on" is refused with the reason where the encoder cannot make two streams.
#[tokio::test]
async fn the_second_stream_is_a_setting() {
    use crate::app::SupervisorCmd;
    use crate::control::{Ctl, execute};
    use crate::tests::Http;
    use axum::http::StatusCode as S;
    let (cfg, e, dir) = rig("second-api", &[("nvh264enc", WORKS, "  Long-name                NVENC H.264 Video Encoder")], "");
    let (app, mut rx) = app_with(cfg, e);
    const KEY: &str = "video.second_stream";
    let commit = |v: &str| Ctl::ConfigCommit { changes: vec![(KEY.into(), Some(v.into()))] };
    let a = crate::tests::perms::elevated_admin(&app).await;
    let set = |v: &str| a.post("/api/settings", json!({ "second_stream": v }));
    assert_eq!(a.get("/api/settings").await.json["second_stream"], "auto", "an old database and an old backup have no value");
    // No encoder is selected yet, then it is not measured, then it is too slow.
    let refused = |r: crate::tests::Resp, why: &str| {
        assert_eq!(r.status, S::BAD_REQUEST);
        assert!(r.json["error"].as_str().unwrap().contains(why), "{}", r.json);
    };
    refused(set("on").await, "not selected yet");
    app.encoders.choose(&app.cfg).await;
    refused(set("on").await, "not measured yet. TapKVM measures it when nobody watches. Or press Test again on System → Hardware");
    app.encoders.pretend_speed(40);
    refused(set("on").await, "too slow for 1920x1080 at 30 and 1280x720 at 30 together");
    let why = execute(&app.db, Some(&app), commit("on")).await.unwrap_err().to_string();
    assert!(why.contains("too slow"), "{why}");
    for bad in ["", "ON", "yes", "on ! filesink"] {
        assert_eq!(set(bad).await.status, S::BAD_REQUEST, "{bad}");
        assert!(execute(&app.db, Some(&app), commit(bad)).await.is_err(), "{bad}");
    }
    assert_eq!(app.db.setting(KEY).unwrap(), None);
    // "auto" and "off" never need the encoder.
    assert_eq!(set("off").await.status, S::OK);
    app.encoders.pretend_speed(900);
    while rx.try_recv().is_ok() {}
    assert_eq!(set("on").await.status, S::OK);
    assert!(matches!(rx.try_recv(), Ok(SupervisorCmd::ApplyQuality)), "the video follows");
    assert_eq!(a.get("/api/settings").await.json["second_stream"], "on");
    let rows = app.db.audit_list(50, None, "").unwrap();
    let said = |t: &str| rows.iter().any(|r| r.action == "settings.change" && r.target.contains(t));
    assert!(said("video.second_stream=off (was not set)") && said("video.second_stream=on (was off)"));
    execute(&app.db, Some(&app), commit("auto")).await.unwrap();
    assert_eq!(app.db.setting(KEY).unwrap().as_deref(), Some("auto"));

    let user = json!({ "username": "looker", "password": "user-password-1", "role": "viewer" });
    let id = a.post("/api/users", user).await.json["id"].as_i64().unwrap();
    assert_eq!(a.post(&format!("/api/users/{id}"), json!({ "groups": [crate::perm::OPERATOR.id] })).await.status, S::OK);
    let mut looker = Http::new(&app);
    assert_eq!(looker.login_web("looker", "user-password-1", None).await.status, S::OK);
    assert_eq!(looker.post("/api/settings", json!({ "second_stream": "off" })).await.status, S::FORBIDDEN);
    assert_eq!(app.db.setting(KEY).unwrap().as_deref(), Some("auto"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The whole way: a measured encoder gives 1080p60, one viewer that does not say that it
/// can play it brings 1080p30, and the largest video is a setting. Then the encoder is
/// slower than it was in the measurement: 1080p30 until the setting changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_picture_follows_the_viewers_the_setting_and_the_real_speed() {
    let (mut cfg, e, dir) = rig("full", &[("nvh264enc", &streams("0.012"), ""), ("x264enc", WORKS, "")], "");
    cfg.video.backend = "test".into();
    (cfg.video.width, cfg.video.height, cfg.video.fps) = (1920, 1080, 60);
    let (app, rx) = app_with(cfg, e);
    // From the run before.
    app.encoders.read_versions(&app.cfg).await;
    let speed = Speed { key: app.encoders.speed_key(&Encoder::Nvenc.into()), p1080: 271, p1440: 141, p2160: 69, at: 1 };
    app.db.set_setting(KEY_SPEED, &serde_json::to_string(&[speed]).unwrap()).unwrap();
    app.encoders.state.lock().unwrap().versions.clear();
    tokio::spawn(crate::input::run(app.clone(), rx));
    let output = || app.input.lock().unwrap().output.map(|(_, h, fps, kbps)| (h, fps, kbps));
    let locked = || app.hub.status().input == tapkvm_proto::InputState::Locked;
    use crate::tests::eventually;
    eventually("1080p60 from the first picture on", 20, || locked() && output() == Some((1080, 60, 12_000))).await;
    assert_eq!(app.input.lock().unwrap().restarts, 1, "no start with the wrong size");

    let old_app = app.hub.register("old".into(), None, "d".into(), "linux".into(), "1.1.1.1".into());
    eventually("the old picture for the old app", 10, || output() == Some((1080, 30, 6000))).await;
    assert_eq!(app.hub.status().level, 1);
    app.hub.unregister(old_app.id);
    eventually("1080p60 again", 20, || output() == Some((1080, 60, 12_000))).await;

    app.db.set_setting("video.max_mode", "1080p30").unwrap();
    app.sup_tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
    eventually("the setting", 10, || output() == Some((1080, 30, 6000)) && app.hub.status().level == 0).await;

    // 20 pictures a second.
    let launch = dir.join("gst-launch-1.0");
    let text = std::fs::read_to_string(&launch).unwrap().replace("sleep 0.012", "sleep 0.05");
    std::fs::write(dir.join("new"), text).unwrap();
    std::fs::set_permissions(dir.join("new"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::rename(dir.join("new"), &launch).unwrap();
    app.db.set_setting("video.max_mode", "auto").unwrap();
    app.sup_tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
    eventually("1080p60 with the slow encoder", 10, || output() == Some((1080, 60, 12_000))).await;
    let slow = || app.input.lock().unwrap().slow.clone();
    eventually("too slow", 25, || slow().is_some() && output() == Some((1080, 30, 6000))).await;
    assert!(slow().unwrap().contains("of 60 frames a second"), "{slow:?}", slow = slow());
    // Not again by itself, also after a restart of the video.
    let restarts = app.input.lock().unwrap().restarts;
    app.sup_tx.send(SupervisorCmd::Restart).await.unwrap();
    eventually("the restart", 10, || app.input.lock().unwrap().restarts > restarts && locked()).await;
    assert_eq!(output(), Some((1080, 30, 6000)));
    // Another setting is a new try.
    app.db.set_setting("video.max_mode", "1080p60").unwrap();
    app.sup_tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
    eventually("a new try", 10, || output() == Some((1080, 60, 12_000)) && slow().is_none()).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server that streams 1080p60 from the first picture on: the speed of `c` is known.
async fn streams_1080p60(mut cfg: Config, e: Encoders, c: &Candidate) -> Arc<App> {
    cfg.video.backend = "test".into();
    (cfg.video.width, cfg.video.height, cfg.video.fps) = (1920, 1080, 60);
    let (app, rx) = app_with(cfg, e);
    app.encoders.read_versions(&app.cfg).await;
    let speed = Speed { key: app.encoders.speed_key(c), p1080: 271, p1440: 141, p2160: 69, at: 1 };
    app.db.set_setting(KEY_SPEED, &serde_json::to_string(&[speed]).unwrap()).unwrap();
    app.encoders.state.lock().unwrap().versions.clear();
    tokio::spawn(crate::input::run(app.clone(), rx));
    crate::tests::eventually("1080p60", 20, || {
        app.hub.status().input == tapkvm_proto::InputState::Locked && output(&app) == Some((1080, 60, 12_000))
    })
    .await;
    app
}

fn output(app: &App) -> Option<(u32, u32, u32)> {
    app.input.lock().unwrap().output.map(|(_, h, fps, kbps)| (h, fps, kbps))
}

/// Two viewers of 1080p60 need more than the uplink budget. With another largest video, the
/// video starts one time, and at once with the level that fits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_largest_video_starts_the_video_one_time() {
    let (cfg, e, dir) = rig("one-start", &[("nvh264enc", &streams("0.012"), ""), ("x264enc", WORKS, "")], "");
    let app = streams_1080p60(cfg, e, &Encoder::Nvenc.into()).await;
    let set = async |mode: &str| {
        app.db.set_setting("video.max_mode", mode).unwrap();
        app.sup_tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
    };
    let levels = || (output(&app), app.hub.status().level);
    set("1080p30").await;
    crate::tests::eventually("the setting", 10, || levels() == (Some((1080, 30, 6000)), 0)).await;
    for n in ["a", "b"] {
        let wait = Some(Duration::from_secs(60));
        let h = app.hub.register_as(n.into(), None, n.into(), "linux".into(), "1.1.1.1".into(), wait);
        app.hub.note_decoder(h.id, &crate::quality::Decoder::new("d", true, 3840, 2160, 60));
    }
    let starts = || app.input.lock().unwrap().restarts;
    let before = starts();
    set("auto").await;
    crate::tests::eventually("1080p30 is level 1 now", 10, || levels() == (Some((1080, 30, 6000)), 1)).await;
    let frames = app.hub.frames.load(Ordering::Relaxed);
    crate::tests::eventually("the video runs", 10, || app.hub.frames.load(Ordering::Relaxed) > frames + 100).await;
    assert_eq!((starts() - before, levels().1), (1, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Test again" while 1080p60 runs, and somebody saves the settings during the measurement.
/// The video stays. With a new driver the old speed says nothing: 1080p30 until the
/// measurement ends, then 1080p60 again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_during_the_measurement_does_not_keep_the_video_small() {
    use crate::tests::eventually;
    // The measurement waits for "go". 240 pictures in groups, so that each PC is fast enough.
    let run = "case \"$*\" in *num-buffers=5*) cat \"$D/au.bin\"; exit 0 ;; *num-buffers=*) : > \"$D/measures\"
        while [ ! -e \"$D/go\" ]; do sleep 0.02; done
        for i in 1 2 3 4 5 6 7 8 9 10; do cat \"$D/many.bin\"; sleep 0.01; done; exit 0 ;; esac
        while true; do cat \"$D/au.bin\"; sleep 0.012; done";
    let (cfg, e, dir) = rig("save-in-test", &[("nvh264enc", run, ""), ("x264enc", WORKS, "")], "");
    std::fs::write(dir.join("many.bin"), std::fs::read(dir.join("au.bin")).unwrap().repeat(24)).unwrap();
    let from = crate::db::unix_now();
    let app = streams_1080p60(cfg, e, &Encoder::Nvenc.into()).await;
    let restarts = || app.input.lock().unwrap().restarts;
    for (driver, during, starts) in [("1.28.2", (1080, 60, 12_000), 1), ("1.28.3", (1080, 30, 6000), 3)] {
        for f in ["go", "measures"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        let inspect = dir.join("gst-inspect-1.0");
        let text = std::fs::read_to_string(&inspect).unwrap().replace("version 1.28.2", &format!("version {driver}"));
        script(&dir.join("new"), text.trim_start_matches("#!/bin/sh\n"));
        std::fs::rename(dir.join("new"), &inspect).unwrap();
        let one = loop {
            match app.encoders.try_start() {
                Some(one) => break one,
                None => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let task = tokio::spawn(test_again(app.clone(), one));
        eventually("the measurement", 20, || dir.join("measures").exists()).await;
        // The page saves the settings. The supervisor shows that it read them.
        let auto = !app.hub.status().auto_quality;
        app.db.set_setting("quality.auto", if auto { "1" } else { "0" }).unwrap();
        app.sup_tx.send(SupervisorCmd::ApplyQuality).await.unwrap();
        eventually("the settings are read", 5, || app.hub.status().auto_quality == auto).await;
        eventually(driver, 5, || output(&app) == Some(during)).await;
        std::fs::write(dir.join("go"), "").unwrap();
        task.await.unwrap();
        assert_eq!(app.encoders.limit(Backend::Test).auto.p1080, 60, "{driver}");
        eventually("1080p60 after the test", 10, || output(&app) == Some((1080, 60, 12_000))).await;
        assert_eq!(restarts(), starts, "{driver}");
        let kept: Vec<Speed> = serde_json::from_str(&app.db.setting(KEY_SPEED).unwrap().unwrap()).unwrap();
        // The test starts with a time of 1. The speed itself says nothing: with the same driver,
        // a slow result of a busy computer keeps the old one.
        assert!(kept[0].at >= from, "{driver}: the new result is saved: {:?}", kept[0]);
        assert_eq!(kept.len(), if driver == "1.28.2" { 1 } else { 2 }, "{driver}: a new driver has its own result");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The stream itself runs with everything that the test found: the element of the second
/// GPU, its bitrate mode and its driver. And without the variable where it is not needed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_stream_uses_the_selected_encoder_with_its_driver() {
    let cbr: String = VBR.lines().filter(|l| !l.contains("): vbr   ")).map(|l| format!("{l}\n")).collect();
    assert_eq!(pipeline::va_rate(&cbr), Some(VaRate::Cbr));
    for needed in [true, false] {
        // Only the video of the server has no "num-buffers".
        let only = if needed { "[ \"$LIBVA_DRIVER_NAME\" = i965 ] || exit 1" } else { ":" };
        let run = format!(
            "{only}; case \"$*\" in *num-buffers=*) ;; *) echo \"driver=$LIBVA_DRIVER_NAME\" >> \"$D/stream\" ;; esac; {}",
            streams("0.03")
        );
        let all = [("vah264enc", FAILS, VBR), ("varenderD129h264enc", run.as_str(), cbr.as_str()), ("x264enc", WORKS, "")];
        let (mut cfg, mut e, dir) = rig("stream", &all, "*");
        cfg.video.backend = "test".into();
        e.va_driver = Some("i965".into());
        let (app, rx) = app_with(cfg, e);
        let task = tokio::spawn(crate::input::run(app.clone(), rx));
        crate::tests::eventually("the picture", 20, || app.hub.status().input == tapkvm_proto::InputState::Locked).await;
        let line = app.input.lock().unwrap().pipeline.clone();
        assert!(line.contains(" varenderD129h264enc ") && !line.contains(" vah264enc "), "{line}");
        assert!(line.contains("rate-control=cbr"), "{line}");
        let driver = if needed { "driver=i965\n" } else { "driver=\n" };
        assert_eq!(std::fs::read_to_string(dir.join("stream")).unwrap(), driver);
        task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Two encoders do not name the colours. On a PC the server writes them into each stream,
/// as its pipeline makes them. A board sends what its encoder wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_streams_of_a_pc_name_their_colours() {
    use crate::viewer_stream::StreamId;
    use tapkvm_proto::h264::{ColourDescription, described};
    // The SPS of vah264enc on an AMD GPU.
    let sps = "2764002aac72301e0089f97ff000100011000003000100000300789f08846480";
    let sps: Vec<u8> = (0..sps.len()).step_by(2).map(|i| u8::from_str_radix(&sps[i..i + 2], 16).unwrap()).collect();
    let au = [&[0, 0, 0, 1, 9, 0xf0, 0, 0, 0, 1][..], &sps, &[0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84]].concat();
    let run = "case \"$*\" in *num-buffers=5*) cat \"$D/au.bin\"; exit 0 ;; esac
        while true; do cat \"$D/au.bin\"; case \"$*\" in *fd=0*) cat \"$D/au.bin\" >&0 ;; esac; sleep 0.03; done";
    for pc in [true, false] {
        let (mut cfg, mut e, dir) = rig("colours", &[("vah264enc", run, VBR), ("x264enc", WORKS, "")], "");
        std::fs::write(dir.join("au.bin"), &au).unwrap();
        e.pc = pc;
        cfg.video.backend = "test".into();
        let (app, rx) = app_with(cfg, e);
        if pc {
            app.encoders.pretend_speed(500);
        }
        let app_of =
            |n: &str| app.hub.register_as(n.into(), None, n.into(), "linux".into(), "1.1.1.1".into(), Some(Duration::from_secs(60)));
        let viewers = ["a", "b"].map(app_of);
        if pc {
            app.hub.note_need(viewers[1].id, Some(crate::viewer_stream::Why::Slow));
        }
        let task = tokio::spawn(crate::input::run(app.clone(), rx));
        let keyframe = |s: StreamId| app.hub.subscribe_to(s).0.iter().find(|m| m.keyframe).map(|m| m.msg.slice(tapkvm_proto::HEADER_LEN..));
        for s in if pc { vec![StreamId::Main, StreamId::Light] } else { vec![StreamId::Main] } {
            crate::tests::eventually(&format!("a keyframe, pc {pc} {s:?}"), 20, || keyframe(s).is_some()).await;
            let want = ColourDescription { full_range: false, primaries: 1, transfer: 13, matrix: 6 };
            assert_eq!(described(&keyframe(s).unwrap()), pc.then_some(want), "pc {pc}");
        }
        task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A measurement takes a part of the encoder, so it waits until nobody watches.
#[tokio::test]
async fn nothing_is_measured_while_somebody_watches() {
    let (cfg, e, dir) = rig("watched", &[("nvh264enc", WORKS, ""), ("x264enc", WORKS, "")], "");
    let (app, _rx) = app_with(cfg, e);
    app.encoders.choose(&app.cfg).await;
    let tests = log(&dir).len();
    let viewer = app.hub.register("a".into(), None, "d".into(), "linux".into(), "1.1.1.1".into());
    measure_when_idle(&app).await;
    assert_eq!((log(&dir).len(), app.encoders.unmeasured().is_some()), (tests, true));
    // The viewer comes while the measurement waits for a test.
    app.hub.unregister(viewer.id);
    let one = app.encoders.try_start().unwrap();
    let (viewer, ()) = tokio::join!(
        async {
            tokio::task::yield_now().await;
            let v = app.hub.register("a".into(), None, "d".into(), "linux".into(), "1.1.1.1".into());
            drop(one);
            v
        },
        measure_when_idle(&app)
    );
    assert_eq!(log(&dir).len(), tests, "it looks again when it is its turn");
    app.hub.unregister(viewer.id);
    measure_when_idle(&app).await;
    assert_eq!((log(&dir).len(), app.encoders.unmeasured()), (tests + 3, None));
    measure_when_idle(&app).await;
    assert_eq!(log(&dir).len(), tests + 3, "once");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A test takes a part of the encoder: few pictures then say nothing about its speed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_video_is_not_too_slow_while_a_test_runs() {
    let (cfg, e, dir) = rig("busy-slow", &[("nvh264enc", &streams("0.05"), ""), ("x264enc", WORKS, "")], "");
    let app = streams_1080p60(cfg, e, &Encoder::Nvenc.into()).await;
    let one = app.encoders.try_start().unwrap();
    let from = app.hub.frames.load(std::sync::atomic::Ordering::Relaxed);
    // At most 20 pictures a second: at least 14 seconds, and the check needs 10.
    crate::tests::eventually("280 pictures", 90, || app.hub.frames.load(std::sync::atomic::Ordering::Relaxed) >= from + 280).await;
    assert_eq!((output(&app), app.input.lock().unwrap().slow.clone()), (Some((1080, 60, 12_000)), None));
    drop(one);
    crate::tests::eventually("too slow", 25, || app.input.lock().unwrap().slow.is_some() && output(&app) == Some((1080, 30, 6000))).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two capture sources of a console: a login prompt is not black, whatever the encoder is.
#[test]
fn a_keyframe_tells_a_black_picture_from_a_login_prompt() {
    let black = |unit: &[u8], len: usize| unit.iter().copied().cycle().take(len).collect::<Vec<_>>();
    assert!(crate::diagnose::is_flat(&black(&[0x88, 0x84, 0, 0xff], 200)));
    assert!(crate::diagnose::is_flat(&black(&[0x5a], 36_000)), "4K");
    assert!(crate::diagnose::is_flat(&[]));
    // 2300 bytes that do not repeat: a login prompt of vah264enc in 720p.
    let mut x = 1u32;
    let mut text = black(&[0x5a], 4000);
    text.extend((0..1900).map(|_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    }));
    assert!(!crate::diagnose::is_flat(&text));
    assert!(!crate::diagnose::is_flat(&black(&[0x5a], 100_001)), "too large to be black, and not worth the work");
}

/// One list of encoders: the scripts have copies, because they also run without the server.
#[test]
fn every_list_of_encoders_is_this_one() {
    let elements: Vec<&str> = LINUX_ORDER.iter().map(|e| e.element()).collect();
    let check = include_str!("../../../../scripts/device/check.sh");
    let line = check.lines().find_map(|l| l.trim().strip_prefix("for e in v4l2h264enc")).expect("the loop over the encoders");
    assert_eq!(format!("v4l2h264enc{}", line.split(';').next().unwrap()).split_whitespace().collect::<Vec<_>>(), elements);
    let test = include_str!("../../../../scripts/device/encoder-test.sh");
    for e in LINUX_ORDER.into_iter().chain([Encoder::Vulkan]) {
        assert!(test.contains(&format!("[{}]={}", e.as_str(), e.element())), "encoder-test.sh: {e:?}");
    }
    let order = test.lines().find_map(|l| l.strip_prefix("ORDER=(")).unwrap().trim_end_matches(')');
    let names: Vec<&str> = order.split_whitespace().filter(|n| *n != "vulkan").collect();
    assert_eq!(names, LINUX_ORDER.iter().map(|e| e.as_str()).collect::<Vec<_>>());
    if cfg!(target_os = "linux") {
        assert_eq!(pipeline::auto_order(), LINUX_ORDER);
    }
}
