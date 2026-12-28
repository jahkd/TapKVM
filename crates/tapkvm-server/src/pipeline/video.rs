//! The video pipeline text: capture → (scale/rate) → encoder → byte stream.

use super::encoder::h264_level;
use super::{Backend, Encoder, VaRate};
use crate::quality::{Level, SourceMode};

/// Everything needed to build one video pipeline.
#[derive(Debug, Clone)]
pub struct VideoParams {
    pub backend: Backend,
    pub encoder: Encoder,
    /// The element of another GPU than the first one, else `None` ([`super::Candidate`]).
    pub element: Option<String>,
    /// How a VA encoder keeps the bitrate.
    pub va_rate: VaRate,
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
}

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
            add(&format!("! videoconvert ! video/x-raw,format=NV12 ! {element} bitrate={kbps} gop-size={kf} zerolatency=true"))
        }
        Encoder::Va | Encoder::VaLp => add(&format!(
            "! videoconvert ! video/x-raw,format=NV12 ! {element} bitrate={kbps} key-int-max={kf} b-frames=0 rate-control={}",
            p.va_rate.as_str()
        )),
        Encoder::Qsv => add(&format!("! videoconvert ! video/x-raw,format=NV12 ! {element} bitrate={kbps} gop-size={kf}")),
        Encoder::Vulkan => add(&format!(
            "! videoconvert ! video/x-raw,format=NV12 ! vulkanupload ! vulkanh264enc bitrate={kbps} idr-period={kf} b-frames=0 rate-control=vbr"
        )),
        // Jetson: nvvidconv copies into NVMM (GPU) memory, which the encoder needs.
        Encoder::Jetson => add(&format!(
            "! nvvidconv ! video/x-raw(memory:NVMM),format=NV12 ! nvv4l2h264enc bitrate={} iframeinterval={kf} insert-sps-pps=true",
            kbps * 1000
        )),
        Encoder::ImxVpu => add(&format!("! videoconvert ! vpuenc_h264 bitrate={kbps} gop-size={kf}")),
        Encoder::X264 => add(&format!(
            "! videoconvert ! video/x-raw,format=I420 ! x264enc tune=zerolatency speed-preset=ultrafast bitrate={kbps} vbv-buf-capacity=500 key-int-max={kf} bframes=0 byte-stream=true aud=true"
        )),
        Encoder::OpenH264 => add(&format!(
            "! videoconvert ! video/x-raw,format=I420 ! openh264enc bitrate={} gop-size={kf} rate-control=bitrate complexity=low",
            kbps * 1000
        )),
        Encoder::VtEnc => add(&format!(
            "! videoconvert ! vtenc_h264 realtime=true allow-frame-reordering=false bitrate={kbps} max-keyframe-interval={kf}"
        )),
        Encoder::Mf => add(&format!("! videoconvert ! mfh264enc low-latency=true bitrate={kbps} gop-size={kf}")),
    }

    add("! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au ! fdsink fd=1 sync=false");
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(backend: Backend, encoder: Encoder, level: Level) -> VideoParams {
        VideoParams {
            backend,
            encoder,
            element: None,
            va_rate: VaRate::Vbr,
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
