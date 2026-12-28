//! The colours of each encoder of this PC, with the text of the server and its own parser.
//! It writes the streams that the tests of the apps decode (`tapkvm_proto::samples`).

use crate::annexb::AnnexBParser;
use crate::config::Config;
use crate::pipeline::{self, Backend, Encoder, VaRate, VideoParams, second::LIGHT_MAX};
use crate::quality::{Level, SourceMode};
use std::path::{Path, PathBuf};
use tokio::io::AsyncReadExt;

/// The source picture: `PATCHES` of `tapkvm_proto::samples`, which is only for tests of the apps.
const PATCHES: [[u8; 3]; 8] =
    [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255], [0, 0, 0], [128, 128, 128], [200, 120, 40], [40, 90, 200]];
const PICTURES: usize = 3;

fn write_stream(file: &Path, bytes: &[u8], parser: &mut AnnexBParser) -> Option<tapkvm_proto::h264::ColourDescription> {
    let mut units = parser.push(bytes);
    units.extend(parser.flush());
    let mut out = vec![];
    for u in &units {
        // The samples start each picture with a delimiter.
        if !u.data.starts_with(&[0, 0, 0, 1, 9]) {
            out.extend([0, 0, 0, 1, 9, 0xf0]);
        }
        out.extend(&u.data);
    }
    std::fs::write(file, out).unwrap();
    assert!(units.first().is_some_and(|u| u.keyframe), "{}: it starts with a keyframe", file.display());
    tapkvm_proto::h264::described(&units[0].data)
}

/// Both streams name the colours that they have. The apps read the files with
/// `TAPKVM_TEST_COLOURS=/tmp/colours cargo test -p tapkvm-client -p tapkvm-android colours`.
///
/// `TAPKVM_REAL_COLOURS=/tmp/colours cargo test -p tapkvm-server --lib -- --ignored real_encoders_name`
#[tokio::test]
#[ignore = "needs GStreamer and the encoders of a PC"]
async fn real_encoders_name_the_colours_that_they_have() {
    // The full run starts the ignored tests too (scripts/check.sh).
    let Some(dir) = std::env::var_os("TAPKVM_REAL_COLOURS").map(PathBuf::from) else {
        eprintln!("skipped: TAPKVM_REAL_COLOURS names no folder");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let (w, h) = (1920usize, 1080usize);
    let picture: Vec<u8> = (0..w * h).flat_map(|i| PATCHES[i / w * 2 / h * 4 + i % w * 4 / w]).collect();
    let source = dir.join("patches.rgb");
    std::fs::write(&source, picture.repeat(PICTURES)).unwrap();
    let cfg = Config::default();
    let ours = |full_range, transfer, matrix| Some(tapkvm_proto::h264::ColourDescription { full_range, primaries: 1, transfer, matrix });
    let mut seen = 0;
    for e in [Encoder::Nvenc, Encoder::Va, Encoder::X264, Encoder::OpenH264] {
        if !pipeline::element_exists(&cfg, e.element()).await {
            println!("no {}", e.element());
            continue;
        }
        for (name, backend, format, reported, pc, made, want) in [
            ("bgr", Backend::Uvc, "BGR", None, true, "video/x-raw,format=BGR", ours(false, 13, 6)),
            // As the V4L2 driver of most cards reports it, and as one of an HD source can.
            ("card", Backend::Uvc, "YUY2", None, true, "video/x-raw,format=YUY2,colorimetry=2:4:7:1", ours(false, 13, 6)),
            ("hd", Backend::Uvc, "YUY2", None, true, "video/x-raw,format=YUY2,colorimetry=bt709", ours(false, 13, 6)),
            ("jpeg", Backend::Uvc, "MJPG", None, true, "jpegenc quality=98 ! jpegdec", ours(true, 13, 6)),
            // An HDMI receiver of a board: no conversion, the stream says what it has.
            ("board", Backend::HdmiRx, "NV12", Some("bt709"), false, "video/x-raw,format=NV12,colorimetry=bt709", ours(false, 1, 1)),
        ] {
            if !pc && matches!(e, Encoder::Va | Encoder::Nvenc) {
                continue; // boards have others
            }
            let p = VideoParams {
                backend,
                encoder: e,
                element: None,
                va_rate: VaRate::Vbr,
                va_baseline: pipeline::inspect(&cfg, &[e.element()], None).await.is_some_and(|t| pipeline::va_baseline(&t)),
                device: "/dev/video0".into(),
                src: SourceMode { width: w as u32, height: h as u32, fps: 30 },
                level: Level { width: w as u32, height: h as u32, fps: 30, bitrate_kbps: 6000 },
                keyframe_interval_s: 1,
                zero_copy: false,
                pixel_format: Some(format),
                colorimetry: reported,
                test_overlay: false,
                pi_codec: false,
                milli: None,
                light: Some(LIGHT_MAX),
                pc,
            };
            // The source is a file. From the tee on, it is the text of the server.
            let text = pipeline::video_args(&p).join(" ");
            let rest = &text[text.find("! tee name=both").expect("two streams")..];
            let args: Vec<String> = format!(
                "-q filesrc location={} ! rawvideoparse format=rgb width={w} height={h} framerate=30/1 ! videoconvert ! {made} {rest}",
                source.display()
            )
            .split(' ')
            .map(Into::into)
            .collect();
            let (mut child, mut light) = pipeline::spawn_two(&cfg, &args, None).unwrap();
            let (mut a, mut b, mut said) = (vec![], vec![], String::new());
            let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
            let all =
                async { tokio::try_join!(out.read_to_end(&mut a), light.read_to_end(&mut b), err.read_to_string(&mut said), child.wait()) };
            tokio::time::timeout(std::time::Duration::from_secs(60), all)
                .await
                .unwrap_or_else(|_| panic!("{} {name}: it hangs", e.as_str()))
                .unwrap();
            for (stream, bytes) in [("main", a), ("light", b)] {
                let file = |kind: &str| dir.join(format!("{}-{name}-{stream}{kind}.h264", e.as_str()));
                let raw = write_stream(&file("-raw"), &bytes, &mut AnnexBParser::new());
                let named = write_stream(&file(""), &bytes, &mut AnnexBParser::naming(pipeline::colours(&p)));
                println!("{} {name} {stream}: the encoder says {raw:?}", e.as_str());
                assert_eq!(named, want, "{} {name} {stream}: {said}", e.as_str());
                // The stream as the encoder made it stays if a viewer shows the same colours from it.
                if raw.is_some() || want.is_none_or(|c| c.full_range || c.matrix == 1) {
                    std::fs::remove_file(file("-raw")).unwrap();
                }
                seen += 1;
            }
        }
    }
    let _ = std::fs::remove_file(source);
    assert!(seen > 0, "no encoder");
}

/// What a PC with a VA encoder sends to an app of 1.5.1: a profile that OpenH264 plays as it is.
/// The client decodes the file with `TAPKVM_TEST_VA=/tmp/va cargo test -p tapkvm-client an_app_of_1_5_1`.
///
/// `TAPKVM_REAL_VA=/tmp/va cargo test -p tapkvm-server --lib -- --ignored a_real_va_encoder`
#[tokio::test]
#[ignore = "needs GStreamer and a VA encoder"]
async fn a_real_va_encoder_sends_what_an_old_app_plays() {
    let Some(dir) = std::env::var_os("TAPKVM_REAL_VA").map(PathBuf::from) else {
        eprintln!("skipped: TAPKVM_REAL_VA names no folder");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = Config::default();
    let mut seen = 0;
    for e in [Encoder::Va, Encoder::VaLp] {
        let Some(about) = pipeline::inspect(&cfg, &[e.element()], None).await else { continue };
        let p = VideoParams {
            backend: Backend::Test,
            encoder: e,
            element: None,
            va_rate: pipeline::va_rate(&about).expect("a mode that keeps the bitrate"),
            va_baseline: pipeline::va_baseline(&about),
            device: String::new(),
            src: SourceMode { width: 320, height: 240, fps: 30 },
            level: Level { width: 320, height: 240, fps: 30, bitrate_kbps: 200 },
            keyframe_interval_s: 2,
            zero_copy: false,
            pixel_format: None,
            colorimetry: None,
            test_overlay: false,
            pi_codec: false,
            milli: None,
            light: None,
            pc: true,
        };
        let args: Vec<String> =
            pipeline::video_args(&p).join(" ").replace("is-live=true", "num-buffers=90").split(' ').map(Into::into).collect();
        let run = pipeline::spawn(&cfg, &args).unwrap().wait_with_output();
        let out = tokio::time::timeout(std::time::Duration::from_secs(60), run).await.expect("it hangs").unwrap();
        let file = dir.join(format!("{}.h264", e.as_str()));
        write_stream(&file, &out.stdout, &mut AnnexBParser::naming(pipeline::colours(&p)));
        let i = tapkvm_proto::h264::info(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!((i.profile, i.width, i.height), (66, 320, 240), "{}: {}", e.as_str(), String::from_utf8_lossy(&out.stderr));
        seen += 1;
    }
    assert!(seen > 0, "no VA encoder");
}
