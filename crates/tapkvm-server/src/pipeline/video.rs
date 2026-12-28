//! The video pipeline text: capture → (scale/rate) → encoder → byte stream.

use super::encoder::h264_level;
use super::{Backend, Encoder, VaRate};
use crate::quality::{Level, SourceMode};
use tapkvm_proto::h264::ColourDescription;

/// Everything needed to build one video pipeline.
#[derive(Debug, Clone)]
pub struct VideoParams {
    pub backend: Backend,
    pub encoder: Encoder,
    /// The element of another GPU than the first one, else `None` ([`super::Candidate`]).
    pub element: Option<String>,
    /// How a VA encoder keeps the bitrate.
    pub va_rate: VaRate,
    /// On a PC, ask the VA encoder for Constrained Baseline ([`super::Candidate::va_baseline`]).
    pub va_baseline: bool,
    pub device: String,
    pub src: SourceMode,
    pub level: Level,
    pub keyframe_interval_s: u32,
    pub zero_copy: bool,
    /// GStreamer pixel format the capture device delivers (`UYVY`, `NV12`…),
    /// read from it at each start for `HdmiRx`; `None` = the backend default.
    pub pixel_format: Option<&'static str>,
    /// GStreamer colorimetry the capture device insists on (`bt601`, `bt709`),
    /// read from it at each start; `None` leaves it to negotiation.
    pub colorimetry: Option<&'static str>,
    /// Test backend: draw a running clock (needs GStreamer's pango plugin, which
    /// minimal installs lack; detected at startup with `element_exists("timeoverlay")`).
    pub test_overlay: bool,
    /// The V4L2 encoder is the Raspberry Pi's (bcm2835-codec), which has the
    /// ISP scaler (`v4l2convert`) and the tuning below. Other SoCs' V4L2
    /// encoders get the standard controls only and software scaling (D134).
    pub pi_codec: bool,
    /// The rate of the source when it is not a whole number, see `v4l2::CardMode`.
    pub milli: Option<u32>,
    /// The second, lighter stream. `None`: the text is the one without it, byte for byte.
    pub light: Option<Level>,
    /// A PC: the caps fix the colours of the stream ([`colours`]). A board has its text of 1.5.1.
    pub pc: bool,
}

/// A PC, and an encoder that a PC with Linux can have: `videoconvert` makes these colours for it.
///
/// They are the colours that the V4L2 driver of a USB capture card reports, and that a
/// computer sends: sRGB, as Y'CbCr of BT.601. So a card needs no conversion. A decoder that
/// does not read the SPS uses BT.601 too. JPEG has the full range of values, and it stays:
/// `videoconvert` of GStreamer 1.28 does not change the range if the matrix is the same.
fn fixed(p: &VideoParams) -> Option<ColourDescription> {
    use Encoder::*;
    let jpeg = p.backend == Backend::Uvc && p.pixel_format.is_none_or(|f| f == "MJPG");
    let ours = p.pc && matches!(p.encoder, Nvenc | Va | VaLp | Qsv | Vulkan | X264 | OpenH264);
    ours.then_some(ColourDescription { full_range: jpeg, primaries: 1, transfer: 13, matrix: 6 })
}

/// The colours that the server writes into the SPS of both streams, if the encoder does not
/// do it. `None`: they are not known, and a viewer uses BT.601.
///
/// A board has no conversion, because it can cost too much there: the picture of an HDMI
/// receiver goes to the encoder with its own colours. Some encoders keep quiet about them.
/// The encoder of the Raspberry Pi does too, and its stream stays as it is.
pub fn colours(p: &VideoParams) -> Option<ColourDescription> {
    let quiet = match p.encoder {
        Encoder::Mpp | Encoder::OpenH264 => true,
        Encoder::V4l2 => !p.pi_codec,
        _ => false,
    };
    // From RGB, the encoder makes the colours itself.
    let rgb = p.pixel_format.is_some_and(|f| f.contains("BGR") || f.contains("RGB"));
    let bt709 = quiet && !rgb && p.colorimetry == Some("bt709");
    fixed(p).or(bt709.then_some(ColourDescription { full_range: false, primaries: 1, transfer: 1, matrix: 1 }))
}

/// The light stream goes to this file descriptor of `gst-launch-1.0`. It is its standard
/// input, which it never reads: so [`super::spawn_two`] can give it a pipe with no code of
/// its own in the child process.
const LIGHT_FD: u32 = 0;

/// Build `gst-launch-1.0` arguments for the video pipeline.
pub fn video_args(p: &VideoParams) -> Vec<String> {
    let mut a: Vec<String> = vec!["-q".into()];
    let mut add = |s: &str| a.extend(s.split(' ').filter(|x| !x.is_empty()).map(String::from));
    let l = p.level;
    let src = p.src;
    let pi_hw = p.encoder == Encoder::V4l2 && p.pi_codec;
    // A narrow range takes the fraction that the driver has (60000/1001 and 7013/117 are both 59.94).
    let rate = p.milli.map_or(format!("{}/1", src.fps), |m| format!("[{}/1000,{}/1000]", m - 10, m + 10));
    // Drop frames before the JPEG decoder: a slow board decodes only what it sends.
    let jpeg_drop = p.backend == Backend::Uvc && l.fps < src.fps && p.pixel_format.is_none_or(|f| f == "MJPG");

    // ---- source
    match p.backend {
        Backend::Test => {
            // Produced directly at the level's size/rate: nothing to scale.
            add(&format!(
                "videotestsrc is-live=true pattern=ball background-color=0xff202040 ! video/x-raw,width={},height={},framerate={}/1",
                l.width, l.height, l.fps
            ));
            if p.test_overlay {
                add("! timeoverlay halignment=left valignment=top shaded-background=true");
            }
        }
        Backend::Tc358743 | Backend::HdmiRx => {
            let io = if p.zero_copy { "io-mode=dmabuf" } else { "io-mode=auto" };
            // The TC358743 reports a fixed colorimetry (BT.601 for 720p on the
            // Zero W); left open, GStreamer may pick the encoder's preference and
            // v4l2src fails with "Device wants bt601 colorimetry".
            let color = p.colorimetry.map(|c| format!(",colorimetry={c}")).unwrap_or_default();
            add(&format!(
                "v4l2src device={} {io} ! video/x-raw,format={},width={},height={},framerate={}/1{color}",
                p.device,
                p.pixel_format.unwrap_or("UYVY"),
                src.width,
                src.height,
                src.fps
            ));
        }
        // D134: MJPEG (the default) or raw YUYV/NV12, as the grabber offers the
        // mode (`pixel_format`, read with --list-formats-ext at each start).
        Backend::Uvc => match p.pixel_format {
            Some(raw) if raw != "MJPG" => add(&format!(
                "v4l2src device={} ! video/x-raw,format={raw},width={},height={},framerate={rate}",
                p.device, src.width, src.height
            )),
            _ => add(&format!(
                "v4l2src device={} ! image/jpeg,width={},height={},framerate={rate}{} ! jpegdec",
                p.device,
                src.width,
                src.height,
                if jpeg_drop { format!(" ! videorate drop-only=true ! image/jpeg,framerate={}/1", l.fps) } else { String::new() }
            )),
        },
        Backend::Avf => add(&format!(
            "avfvideosrc device-index={} ! video/x-raw,width={},height={},framerate={}/1",
            p.device.parse::<u32>().unwrap_or(0),
            src.width,
            src.height,
            src.fps
        )),
        Backend::Mf => add(&format!(
            "mfvideosrc device-index={} ! video/x-raw,width={},height={},framerate={}/1",
            p.device.parse::<u32>().unwrap_or(0),
            src.width,
            src.height,
            src.fps
        )),
    }

    if p.light.is_some() {
        add("! tee name=both");
    }
    if p.backend != Backend::Test {
        // ---- frame rate reduction (cheap: just drops buffers)
        if l.fps < src.fps && !jpeg_drop {
            add(&format!("! videorate drop-only=true ! video/x-raw,framerate={}/1", l.fps));
        }
        // ---- scaling
        if (l.width, l.height) != (src.width, src.height) {
            if pi_hw {
                // ISP hardware scaler on the Pi.
                add(&format!("! v4l2convert ! video/x-raw,width={},height={}", l.width, l.height));
            } else {
                add(&format!("! videoscale ! video/x-raw,width={},height={}", l.width, l.height));
            }
        }
    }

    add(&encoder_text(p, l));
    add("! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au ! fdsink fd=1 sync=false");

    if let Some(light) = p.light {
        // What reaches the tee: the test picture has the size of the main stream, and a
        // card with JPEG has lost frames before its decoder.
        let (width, height) = if p.backend == Backend::Test { (l.width, l.height) } else { (src.width, src.height) };
        let fps = if p.backend == Backend::Test || jpeg_drop { l.fps } else { src.fps };
        add("both.");
        if light.fps < fps {
            add(&format!("! videorate drop-only=true ! video/x-raw,framerate={}/1", light.fps));
        }
        // The queue gives this stream a thread of its own. It drops pictures when the light
        // stream is late, so the main stream never waits for it.
        add("! queue name=light-queue leaky=downstream max-size-buffers=1 max-size-bytes=0 max-size-time=0");
        let mut text = encoder_text(p, light);
        let element = p.element.as_deref().unwrap_or(p.encoder.element());
        // An error message has the name of its element: see `is_light_failure`.
        text = text.replacen(&format!(" {element} "), &format!(" {element} name=light "), 1);
        if (light.width, light.height) != (width, height) {
            let size = format!("width={},height={}", light.width, light.height);
            if p.encoder == Encoder::Jetson {
                // The converter of the Jetson scales in its hardware.
                text = text.replacen("format=NV12", &format!("format=NV12,{size}"), 1);
            } else {
                add(&format!("! videoscale ! video/x-raw,{size}"));
            }
        }
        add(&text);
        add(&format!(
            "! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au ! fdsink fd={LIGHT_FD} sync=false async=false"
        ));
    }
    a
}

/// Is this error message about the light stream only?
pub fn is_light_failure(text: &str) -> bool {
    [":light:", ":light-queue:"].iter().any(|n| text.contains(n))
}

/// The conversion for the encoder of `p` and the encoder itself, for one stream.
fn encoder_text(p: &VideoParams, l: Level) -> String {
    let mut text = String::new();
    let mut add = |s: &str| {
        text.push_str(s);
        text.push(' ');
    };
    let pi_hw = p.encoder == Encoder::V4l2 && p.pi_codec;
    // These two encoders have no conversion of their own below. The formats that
    // they take come first in the list, the others of a capture card do not.
    let plain = |f: &str| ["MJPG", "NV12", "I420", "YUY2", "UYVY"].contains(&f);
    if p.backend == Backend::Uvc && (p.encoder == Encoder::Mpp || pi_hw) && !p.pixel_format.is_none_or(plain) {
        add("! videoconvert ! video/x-raw,format=NV12");
    }

    // ---- encoder
    let kf = (p.keyframe_interval_s.max(1) * l.fps.max(1)).max(1);
    let kbps = l.bitrate_kbps;
    let element = p.element.as_deref().unwrap_or(p.encoder.element());
    // GStreamer has other numbers for the same colours: range, matrix, transfer, primaries.
    let fixed = fixed(p).map_or("", |c| if c.full_range { ",colorimetry=1:4:7:1" } else { ",colorimetry=2:4:7:1" });
    match p.encoder {
        // Another SoC's V4L2 stateful encoder (i.MX 8M Plus, Amlogic/Allwinner
        // vendor kernels…): only standard controls, no Pi caps; h264parse
        // below repeats SPS/PPS (D134).
        Encoder::V4l2 if !p.pi_codec => add(&format!(
            "! videoconvert ! video/x-raw,format=NV12 ! v4l2h264enc extra-controls=controls,video_bitrate={},h264_i_frame_period={kf} ! video/x-h264,profile=main",
            kbps * 1000
        )),
        Encoder::V4l2 => {
            // Profile and level go only in the output caps: GStreamer 1.26 sets them
            // from there, and without a level it picks one the Pi firmware rejects.
            // No `video_bitrate_mode=1` (CBR): on the Zero W (Trixie, kernel 6.18)
            // the encoder refuses to start with it ("Failed enabling i/p port, ret
            // -3"); the default VBR still targets `video_bitrate`. Found on hardware.
            let oio = if p.zero_copy && p.backend == Backend::Tc358743 { "output-io-mode=dmabuf-import" } else { "" };
            add(&format!(
                "! v4l2h264enc {oio} extra-controls=controls,video_bitrate={},h264_i_frame_period={kf},repeat_sequence_header=1 ! video/x-h264,level=(string)4,profile=high",
                kbps * 1000
            ));
        }
        // Only the essentials, so older gstreamer-rockchip builds accept it:
        // `bps` target, `gop` keyframe interval. h264parse below repeats SPS/PPS.
        // An older plugin marks each stream as level 4.0, and a decoder can refuse a
        // larger one. So the level is explicit where 4.0 is not enough.
        Encoder::Mpp => {
            add(&format!("! mpph264enc bps={} gop={kf}", kbps * 1000));
            let level = h264_level(l.width, l.height, l.fps);
            if level > 40 {
                add(&format!("level={level}"));
            }
        }
        // PC GPU encoders take NV12; videoconvert turns UYVY/I420 into it on the CPU
        // (cheap next to the encode). Options are the ones verified on real
        // hardware or documented for the element; an unknown one would make
        // gst-launch fail, so nothing optional is set.
        Encoder::Nvenc => {
            add(&format!("! videoconvert ! video/x-raw,format=NV12{fixed} ! {element} bitrate={kbps} gop-size={kf} zerolatency=true"))
        }
        Encoder::Va | Encoder::VaLp => add(&format!(
            "! videoconvert ! video/x-raw,format=NV12{fixed} ! {element} bitrate={kbps} key-int-max={kf} b-frames=0 rate-control={}{}",
            p.va_rate.as_str(),
            if p.pc && p.va_baseline { " ! video/x-h264,profile=constrained-baseline" } else { "" }
        )),
        Encoder::Qsv => add(&format!("! videoconvert ! video/x-raw,format=NV12{fixed} ! {element} bitrate={kbps} gop-size={kf}")),
        Encoder::Vulkan => add(&format!(
            "! videoconvert ! video/x-raw,format=NV12{fixed} ! vulkanupload ! vulkanh264enc bitrate={kbps} idr-period={kf} b-frames=0 rate-control=vbr"
        )),
        // Jetson: nvvidconv copies into NVMM (GPU) memory, which the encoder needs.
        Encoder::Jetson => add(&format!(
            "! nvvidconv ! video/x-raw(memory:NVMM),format=NV12 ! nvv4l2h264enc bitrate={} iframeinterval={kf} insert-sps-pps=true",
            kbps * 1000
        )),
        Encoder::ImxVpu => add(&format!("! videoconvert ! vpuenc_h264 bitrate={kbps} gop-size={kf}")),
        Encoder::X264 => add(&format!(
            "! videoconvert ! video/x-raw,format=I420{fixed} ! x264enc tune=zerolatency speed-preset=ultrafast bitrate={kbps} vbv-buf-capacity=500 key-int-max={kf} bframes=0 byte-stream=true aud=true"
        )),
        Encoder::OpenH264 => add(&format!(
            "! videoconvert ! video/x-raw,format=I420{fixed} ! openh264enc bitrate={} gop-size={kf} rate-control=bitrate complexity=low",
            kbps * 1000
        )),
        Encoder::VtEnc => add(&format!(
            "! videoconvert ! vtenc_h264 realtime=true allow-frame-reordering=false bitrate={kbps} max-keyframe-interval={kf}"
        )),
        Encoder::Mf => add(&format!("! videoconvert ! mfh264enc low-latency=true bitrate={kbps} gop-size={kf}")),
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: Level = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 2000 };

    /// The text of the main stream stays the same with a second stream, apart from the tee.
    #[test]
    fn a_second_stream_changes_nothing_in_the_first() {
        use Encoder::*;
        for encoder in [Mpp, Jetson, Nvenc, Va, VaLp, Qsv, X264, OpenH264] {
            for (src_fps, fps) in [(60, 60), (60, 30), (30, 30)] {
                let l = Level { width: 1920, height: 1080, fps, bitrate_kbps: 12_000 };
                let mut p = params(Backend::Uvc, encoder, l);
                (p.src.fps, p.pi_codec) = (src_fps, false);
                let one = video_args(&p).join(" ");
                p.light = Some(LIGHT);
                let two = video_args(&p).join(" ");
                let (main, light) = two.split_once(" both. ! ").unwrap_or_else(|| panic!("{two}"));
                assert_eq!(main.replacen(" ! tee name=both", "", 1), one, "{encoder:?}");
                assert_eq!(two.matches("v4l2src").count(), 1, "one capture");
                assert!(light.ends_with("! fdsink fd=0 sync=false async=false"), "{light}");
                assert_eq!(light.contains("videorate drop-only=true ! video/x-raw,framerate=30/1"), fps == 60, "{src_fps} {fps}: {light}");
                assert!(light.contains("width=1280,height=720"), "{light}");
                assert!(light.contains(" name=light ") && light.contains("leaky=downstream max-size-buffers=1"), "{light}");
            }
        }
    }

    /// The test picture is made in the size of the main stream, and a source of 720p30
    /// needs no scaler and no other frame rate.
    #[test]
    fn the_light_stream_scales_only_what_it_must() {
        let l = Level { width: 3840, height: 2160, fps: 60, bitrate_kbps: 20_000 };
        let mut p = params(Backend::Test, Encoder::Nvenc, l);
        p.light = Some(LIGHT);
        let a = video_args(&p).join(" ");
        assert!(a.contains("both. ! videorate drop-only=true ! video/x-raw,framerate=30/1 ! queue"), "{a}");
        assert!(a.contains("! videoscale ! video/x-raw,width=1280,height=720 ! videoconvert"), "{a}");
        let mut p = params(Backend::Uvc, Encoder::Nvenc, Level { bitrate_kbps: 6000, ..LIGHT });
        (p.src, p.light) = (SourceMode { width: 1280, height: 720, fps: 30 }, Some(LIGHT));
        let a = video_args(&p).join(" ");
        assert!(!a.contains("videorate") && !a.contains("videoscale"), "{a}");
        assert!(a.contains("nvh264enc name=light bitrate=2000 gop-size=30"), "{a}");
    }

    fn params(backend: Backend, encoder: Encoder, level: Level) -> VideoParams {
        VideoParams {
            backend,
            encoder,
            element: None,
            va_rate: VaRate::Vbr,
            va_baseline: false,
            device: "/dev/video0".into(),
            src: SourceMode { width: 1920, height: 1080, fps: 30 },
            level,
            keyframe_interval_s: 1,
            zero_copy: true,
            pixel_format: None,
            colorimetry: None,
            test_overlay: true,
            pi_codec: true,
            milli: None,
            light: None,
            pc: false,
        }
    }

    /// D134: a raw-video USB grabber skips the JPEG decoder.
    #[test]
    fn raw_usb_grabbers_need_no_jpeg_decoder() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 2000 };
        let mut p = params(Backend::Uvc, Encoder::X264, l);
        p.pixel_format = Some("YUY2");
        let a = video_args(&p).join(" ");
        assert!(a.contains("video/x-raw,format=YUY2,width=") && !a.contains("jpegdec"), "{a}");
        p.pixel_format = Some("MJPG");
        assert!(video_args(&p).join(" ").contains("image/jpeg"));
        p.pixel_format = None;
        assert!(video_args(&p).join(" ").contains("! jpegdec"));
    }

    /// D211: frames are dropped before the JPEG decoder. A slow board decodes only what it sends.
    #[test]
    fn jpeg_frames_are_dropped_before_the_decoder() {
        let slow = Level { width: 1920, height: 1080, fps: 5, bitrate_kbps: 2000 };
        let mut p = params(Backend::Uvc, Encoder::X264, slow);
        let a = video_args(&p).join(" ");
        assert!(a.contains("framerate=30/1 ! videorate drop-only=true ! image/jpeg,framerate=5/1 ! jpegdec !"), "{a}");
        assert_eq!(a.matches("videorate").count(), 1, "{a}");
        // Raw video has no decoder: as before.
        p.pixel_format = Some("YUY2");
        let a = video_args(&p).join(" ");
        assert!(a.contains("framerate=30/1 ! videorate drop-only=true ! video/x-raw,framerate=5/1"), "{a}");
        p.pixel_format = None;
        p.level.fps = 30;
        assert!(!video_args(&p).join(" ").contains("videorate"));
    }

    /// D211: 59.94 as the driver lists it, and a conversion where the encoder takes few formats.
    #[test]
    fn capture_cards_with_other_rates_and_formats() {
        let l = Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 4000 };
        let mut p = params(Backend::Uvc, Encoder::Mpp, l);
        (p.src.fps, p.milli, p.pixel_format) = (60, Some(59940), Some("NV12"));
        let a = video_args(&p).join(" ");
        assert!(a.contains("height=1080,framerate=[59930/1000,59950/1000] !") && !a.contains("videoconvert"), "{a}");
        for (e, pi) in [(Encoder::Mpp, false), (Encoder::V4l2, true)] {
            (p.encoder, p.pi_codec, p.pixel_format) = (e, pi, Some("BGR"));
            let a = video_args(&p).join(" ");
            assert!(a.contains("! videoconvert ! video/x-raw,format=NV12 !"), "{e:?}: {a}");
        }
    }

    /// A PC: the same colours for each encoder and each source. A board: BT.709, if the
    /// receiver reports it and the encoder does not write it.
    #[test]
    fn the_server_names_the_colours_that_the_encoder_does_not() {
        use Encoder::*;
        let l = Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 };
        let c = |full_range, transfer, matrix| Some(ColourDescription { full_range, primaries: 1, transfer, matrix });
        let (bt709, pc_colours, jpeg) = (c(false, 1, 1), c(false, 13, 6), c(true, 13, 6));
        for (backend, e, pi, pc, pixel, source, want) in [
            (Backend::HdmiRx, Mpp, false, false, Some("NV12"), Some("bt709"), bt709),
            (Backend::HdmiRx, V4l2, false, false, Some("UYVY"), Some("bt709"), bt709),
            (Backend::HdmiRx, OpenH264, false, false, None, Some("bt709"), bt709),
            (Backend::HdmiRx, Mpp, false, false, Some("NV12"), Some("bt601"), None),
            (Backend::HdmiRx, Mpp, false, false, Some("NV12"), None, None),
            (Backend::HdmiRx, Mpp, false, false, Some("BGR"), Some("bt709"), None),
            (Backend::HdmiRx, V4l2, true, false, Some("UYVY"), Some("bt709"), None),
            (Backend::Tc358743, V4l2, true, false, None, Some("bt709"), None),
            (Backend::HdmiRx, X264, false, false, None, Some("bt709"), None), // it writes them
            (Backend::Uvc, OpenH264, false, false, None, None, None),
            (Backend::HdmiRx, OpenH264, false, true, None, Some("bt709"), pc_colours), // converted
            (Backend::HdmiRx, Nvenc, false, true, None, Some("bt709"), pc_colours),
            (Backend::Uvc, Va, false, true, Some("YUY2"), None, pc_colours),
            (Backend::Uvc, Va, false, true, Some("BGR"), None, pc_colours),
            (Backend::Uvc, Va, false, true, Some("MJPG"), None, jpeg),
            (Backend::Uvc, X264, false, true, None, None, jpeg),
        ] {
            let mut p = params(backend, e, l);
            (p.pi_codec, p.pc, p.pixel_format, p.colorimetry) = (pi, pc, pixel, source);
            assert_eq!(colours(&p), want, "{backend:?} {e:?} pi={pi} pc={pc} {pixel:?} {source:?}");
            p.light = Some(LIGHT);
            assert_eq!(colours(&p), want, "the light stream has the same");
        }
    }

    #[test]
    fn colorimetry_is_pinned_on_the_source_caps_only_when_known() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 3000 };
        let mut p = params(Backend::Tc358743, Encoder::V4l2, l);
        assert!(!video_args(&p).join(" ").contains("colorimetry"));
        p.colorimetry = Some("bt601");
        assert!(video_args(&p).join(" ").contains("framerate=30/1,colorimetry=bt601 !"), "{}", video_args(&p).join(" "));
    }

    #[test]
    fn pi_encoder_settings_the_zero_w_accepts() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 3000 };
        let a = video_args(&params(Backend::Tc358743, Encoder::V4l2, l)).join(" ");
        // Tested on the Pi Zero W (Trixie): CBR makes the encoder refuse to start,
        // and the level must be in the caps.
        assert!(!a.contains("video_bitrate_mode"), "{a}");
        assert!(!a.contains("h264_level") && !a.contains("h264_profile"), "{a}");
        assert!(a.contains("video_bitrate=3000000,h264_i_frame_period=30,repeat_sequence_header=1"), "{a}");
        assert!(a.contains("video/x-h264,level=(string)4,profile=high"), "{a}");
    }

    #[test]
    fn pi_native_pipeline() {
        let l = Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 };
        let a = video_args(&params(Backend::Tc358743, Encoder::V4l2, l)).join(" ");
        assert!(a.contains("v4l2src device=/dev/video0 io-mode=dmabuf"));
        assert!(a.contains("video_bitrate=6000000"));
        assert!(a.contains("h264_i_frame_period=30"));
        assert!(!a.contains("v4l2convert"), "no scaling at native size");
        assert!(a.ends_with("fdsink fd=1 sync=false"));
    }

    #[test]
    fn pi_720p_uses_hw_scaler() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 3000 };
        let a = video_args(&params(Backend::Tc358743, Encoder::V4l2, l)).join(" ");
        assert!(a.contains("v4l2convert ! video/x-raw,width=1280,height=720"));
    }

    #[test]
    fn pc_test_pipeline_and_fps_drop() {
        let l = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 2000 };
        let a = video_args(&params(Backend::Test, Encoder::X264, l)).join(" ");
        assert!(a.contains("videotestsrc"));
        assert!(a.contains("x264enc"));
        assert!(a.contains("bitrate=2000"));
        let mut p = params(Backend::Uvc, Encoder::X264, l);
        p.src.fps = 60;
        let a = video_args(&p).join(" ");
        assert!(a.contains("videorate drop-only=true ! image/jpeg,framerate=30/1 ! jpegdec"), "dropped before the decoder (D211): {a}");
        assert!(a.contains("videoscale"));
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    fn args(e: Encoder) -> String {
        let l = Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 };
        let p = VideoParams {
            backend: Backend::Uvc,
            encoder: e,
            element: None,
            va_rate: VaRate::Vbr,
            va_baseline: false,
            device: "/dev/video0".into(),
            src: SourceMode { width: 1920, height: 1080, fps: 30 },
            level: l,
            keyframe_interval_s: 1,
            zero_copy: false,
            pixel_format: None,
            colorimetry: None,
            test_overlay: false,
            pi_codec: true,
            milli: None,
            light: None,
            pc: false,
        };
        video_args(&p).join(" ")
    }

    #[test]
    fn every_encoder_name_round_trips() {
        use Encoder::*;
        for e in [V4l2, Mpp, Jetson, ImxVpu, Nvenc, Va, VaLp, Qsv, Vulkan, X264, OpenH264, VtEnc, Mf] {
            assert_eq!(Encoder::parse(e.as_str()), Some(e), "{e:?}");
        }
    }

    /// The exact options verified on real hardware (D48: RTX 4070 SUPER,
    /// AMD Raphael via Mesa radeonsi, GStreamer 1.28). Changing them needs a
    /// new hardware test: unknown options make gst-launch fail.
    #[test]
    fn gpu_encoder_options_are_the_verified_ones() {
        let a = args(Encoder::Nvenc);
        assert!(a.contains("videoconvert ! video/x-raw,format=NV12 ! nvh264enc bitrate=6000 gop-size=30 zerolatency=true !"), "{a}");
        let a = args(Encoder::Va);
        assert!(a.contains("! vah264enc bitrate=6000 key-int-max=30 b-frames=0 rate-control=vbr !"), "{a}");
        assert!(args(Encoder::VaLp).contains("! vah264lpenc bitrate=6000 key-int-max=30"));
        assert!(args(Encoder::Vulkan).contains("! vulkanupload ! vulkanh264enc bitrate=6000"));
        // Jetson needs NVMM memory and takes bit/s.
        assert!(
            args(Encoder::Jetson)
                .contains("nvvidconv ! video/x-raw(memory:NVMM),format=NV12 ! nvv4l2h264enc bitrate=6000000 iframeinterval=30")
        );
        assert!(args(Encoder::Mpp).contains("mpph264enc bps=6000000 gop=30"));
    }

    /// Up to level 4.0 the text is that of 1.5.1. Above it, the level is explicit for MPP.
    #[test]
    fn a_large_picture_gets_its_level_and_another_gpu_its_element() {
        use super::super::encoder::h264_level;
        for (w, h, fps, level) in [
            (1920, 1080, 30, 40),
            (1280, 720, 60, 40),
            (1920, 1080, 50, 42),
            (1920, 1080, 60, 42),
            (1920, 1200, 60, 50),
            (2560, 1440, 60, 51),
            (3840, 2160, 30, 51),
            (4096, 2160, 60, 52),
            (8192, 8192, 240, 52),
        ] {
            assert_eq!(h264_level(w, h, fps), level, "{w}x{h}@{fps}");
        }
        let text = |encoder, element: Option<&str>, fps| {
            let l = Level { width: 1920, height: 1080, fps, bitrate_kbps: 6000 };
            video_args(&VideoParams {
                backend: Backend::Test,
                encoder,
                element: element.map(String::from),
                va_rate: VaRate::Cbr,
                va_baseline: false,
                device: String::new(),
                src: SourceMode { width: 1920, height: 1080, fps },
                level: l,
                keyframe_interval_s: 1,
                zero_copy: false,
                pixel_format: None,
                colorimetry: None,
                test_overlay: false,
                pi_codec: false,
                milli: None,
                light: None,
                pc: false,
            })
            .join(" ")
        };
        assert!(text(Encoder::Mpp, None, 30).contains("! mpph264enc bps=6000000 gop=30 ! h264parse"));
        assert!(text(Encoder::Mpp, None, 60).contains("! mpph264enc bps=6000000 gop=60 level=42 ! h264parse"));
        assert!(
            text(Encoder::Va, Some("varenderD129h264enc"), 30)
                .contains("! varenderD129h264enc bitrate=6000 key-int-max=30 b-frames=0 rate-control=cbr")
        );
        assert!(text(Encoder::Nvenc, Some("nvh264device1enc"), 30).contains("! nvh264device1enc bitrate=6000"));
    }

    #[test]
    fn hardware_classes() {
        use Encoder::*;
        for e in [V4l2, Mpp, Jetson, ImxVpu, Nvenc, Va, VaLp, Qsv, Vulkan] {
            assert!(e.is_hardware(), "{e:?}");
        }
        // The Pi's VideoCore is the one hardware encoder limited to 1080p30.
        assert!(!V4l2.does_1080p60());
        assert!(Nvenc.does_1080p60() && Va.does_1080p60() && Mpp.does_1080p60());
        assert!(!X264.does_1080p60() && !X264.is_hardware());
    }
}
