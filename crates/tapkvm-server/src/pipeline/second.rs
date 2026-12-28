//! Whether the encoder has room for a second, lighter stream (1.6.0).
//!
//! The light stream is for the viewers that cannot follow the main one. It is never larger
//! than 720p30 with 2 Mbit/s. The automatic setting uses it only where a measurement (a PC)
//! or a source for the chip (a board profile) shows that the encoder has room for both.

use super::Encoder;
use super::limit::Speed;
use crate::quality::Level;

/// The light stream is never more than this.
pub const LIGHT_MAX: Level = Level { width: 1280, height: 720, fps: 30, bitrate_kbps: 2000 };

/// The setting `video.second_stream`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SecondStream {
    #[default]
    Auto,
    On,
    Off,
}

impl SecondStream {
    pub const KEY: &str = "video.second_stream";
    pub const NAMES: &[&str] = &["auto", "on", "off"];

    /// An unknown value counts as automatic.
    pub fn parse(s: &str) -> Self {
        match s {
            "on" => Self::On,
            "off" => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// The machine, as far as this decision needs it.
#[derive(Default)]
pub struct Room<'a> {
    pub pc: bool,
    /// `second_stream` of the board profile.
    pub board: bool,
    pub speed: Option<&'a Speed>,
}

/// The light stream of a ladder: its last level, within [`LIGHT_MAX`].
pub fn light_of(ladder: &[Level]) -> Level {
    let l = ladder.last().copied().unwrap_or(LIGHT_MAX);
    Level { fps: l.fps.min(LIGHT_MAX.fps), bitrate_kbps: l.bitrate_kbps.min(LIGHT_MAX.bitrate_kbps), ..l }
}

/// Does the light stream help next to this main stream? It must need at most half of the bitrate.
pub fn helps(main: Level, light: Level) -> bool {
    main.bitrate_kbps >= light.bitrate_kbps.saturating_mul(2)
}

/// Can the encoder make both streams at the same time? `Err`: why not, for the admin page.
pub fn room(mode: SecondStream, encoder: Encoder, m: &Room, main: Level, light: Level) -> Result<(), String> {
    use Encoder::*;
    let element = encoder.element();
    let sized = |l: Level| format!("{}x{} at {}", l.width, l.height, l.fps);
    if mode == SecondStream::Off {
        return Err("the second stream is off".into());
    }
    if cfg!(not(unix)) {
        return Err("TapKVM makes a second stream only on Linux and macOS".into());
    }
    match encoder {
        V4l2 | ImxVpu => return Err(format!("TapKVM uses the encoder {element} for one stream only")),
        Vulkan | VtEnc | Mf => return Err(format!("TapKVM does not measure the encoder {element}, so it uses it for one stream only")),
        _ => {}
    }
    if !m.pc {
        let known = m.board && matches!(encoder, Mpp | Jetson);
        return if known || mode == SecondStream::On {
            Ok(())
        } else {
            Err("nothing shows that this board has room for two streams".into())
        };
    }
    let Some(s) = m.speed else { return Err(format!("the speed of the encoder is not measured yet. {}", super::limit::HOW_TO_MEASURE)) };
    // The speed for the size of the main stream, and the pixels of a picture in that test.
    let (speed, pixels) = match (main.width, main.height) {
        (w, h) if w <= 1920 && h <= 1200 => (s.p1080, 1920 * 1080),
        (w, h) if w <= 2560 && h <= 1440 => (s.p1440, 2560 * 1440),
        _ => (s.p2160, 3840 * 2160),
    };
    if speed == 0 || s.p1080 == 0 {
        return Err(format!("the speed of the encoder is not measured for this size. {}", super::limit::HOW_TO_MEASURE));
    }
    let rate = |l: Level| u128::from(crate::diagnose::pixel_rate(l.width, l.height, l.fps));
    let (can, can_light) = (u128::from(speed) * pixels, u128::from(s.p1080) * 1920 * 1080);
    // The part of its time that the encoder needs for each stream. With the reserve, both
    // together are at most 1 / 1.5 of it.
    let reserve = if mode == SecondStream::Auto { u128::from(super::limit::MARGIN) } else { 100 };
    if (rate(main) * can_light + rate(light) * can) * reserve <= 100 * can * can_light {
        return Ok(());
    }
    let what = if mode == SecondStream::Auto { "does not have enough reserve" } else { "is too slow" };
    Err(format!("the encoder {what} for {} and {} together: it makes {speed} frames a second in the large size", sized(main), sized(light)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::LINUX_ORDER;

    const fn level(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> Level {
        Level { width, height, fps, bitrate_kbps }
    }
    const FHD60: Level = level(1920, 1080, 60, 12_000);
    const QHD60: Level = level(2560, 1440, 60, 18_000);
    const UHD30: Level = level(3840, 2160, 30, 20_000);
    const FHD30: Level = level(1920, 1080, 30, 6000);

    fn speed(p1080: u32, p1440: u32, p2160: u32) -> Speed {
        Speed { p1080, p1440, p2160, ..Default::default() }
    }
    fn pc(mode: SecondStream, e: Encoder, s: &Speed, main: Level) -> Result<(), String> {
        room(mode, e, &Room { pc: true, board: false, speed: Some(s) }, main, LIGHT_MAX)
    }

    /// 1080p60 is 60 of the frames that the encoder can do, and 720p30 is 13.3 more.
    #[test]
    fn a_pc_needs_the_measured_speed_for_both() {
        use SecondStream::*;
        let ok = |mode, p1080, main| pc(mode, Encoder::Va, &speed(p1080, p1080, p1080), main).is_ok();
        assert!(ok(Auto, 110, FHD60) && !ok(Auto, 109, FHD60), "with the reserve of 1.5");
        assert!(ok(On, 74, FHD60) && !ok(On, 73, FHD60), "On: without the reserve, but never more than it can do");
        assert!(ok(Auto, 65, FHD30) && !ok(Auto, 64, FHD30));
        // The speed of its own class counts for a large picture.
        let s = speed(400, 80, 20);
        assert!(pc(Auto, Encoder::Va, &s, FHD60).is_ok());
        assert!(pc(Auto, Encoder::Va, &s, QHD60).is_err() && pc(On, Encoder::Va, &s, QHD60).is_ok());
        let why = pc(On, Encoder::Va, &s, UHD30).unwrap_err();
        assert!(why.contains("too slow") && why.contains("3840x2160"), "{why}");
        // 1920x1200 is in the class of 1080p, and the light stream has the speed of 1080p.
        assert_eq!(pc(Auto, Encoder::Va, &speed(200, 60, 20), level(1920, 1200, 60, 14_000)), Ok(()));
        assert_eq!(pc(Auto, Encoder::Va, &speed(400, 100, 20), QHD60), Ok(()));
        // The NVIDIA card of a PC (measured) has room for all.
        for main in [FHD60, QHD60, UHD30] {
            assert_eq!(pc(Auto, Encoder::Nvenc, &speed(560, 350, 165), main), Ok(()));
        }
    }

    #[test]
    fn no_measurement_is_no_room() {
        let r = |mode, speed: Option<&Speed>| room(mode, Encoder::Nvenc, &Room { pc: true, board: false, speed }, FHD60, LIGHT_MAX);
        for mode in [SecondStream::Auto, SecondStream::On] {
            assert!(r(mode, None).unwrap_err().contains("not measured"));
            assert!(r(mode, Some(&speed(0, 0, 0))).unwrap_err().contains("not measured"), "a measurement that failed");
        }
        assert!(r(SecondStream::Off, Some(&speed(900, 900, 900))).unwrap_err().contains("off"));
        assert_eq!(r(SecondStream::Auto, Some(&speed(u32::MAX, u32::MAX, u32::MAX))), Ok(()));
    }

    /// Never by itself on a Raspberry Pi. Of the boards, only those with a source for the chip.
    #[test]
    fn boards_need_a_source_for_the_chip() {
        let fast = speed(900, 900, 900);
        let mut with = 0;
        for b in crate::board::all() {
            let known = ["RK3588", "AGX Orin", "Orin NX"].iter().any(|c| b.name.contains(c));
            assert_eq!(b.video.second_stream, known, "{}", b.id);
            with += usize::from(known);
            for e in LINUX_ORDER {
                let r = |mode| {
                    let m = Room { pc: false, board: b.video.second_stream, speed: Some(&fast) };
                    room(mode, e, &m, FHD30, LIGHT_MAX)
                };
                assert_eq!(r(SecondStream::Auto).is_ok(), known && matches!(e, Encoder::Mpp | Encoder::Jetson), "{} {e:?}", b.id);
                if e == Encoder::V4l2 {
                    assert!(r(SecondStream::On).unwrap_err().contains("v4l2h264enc"), "{}: one stream only", b.id);
                }
            }
        }
        assert_eq!(with, 21);
        assert!(crate::board::all().iter().any(|b| b.id.starts_with("raspberrypi/")));
    }

    /// "On" is for an admin who tries it. These encoders make one stream only, also then.
    #[test]
    fn on_is_refused_where_two_streams_cannot_work() {
        use Encoder::*;
        for m in [Room { pc: true, board: true, speed: Some(&speed(900, 900, 900)) }, Room::default()] {
            for e in [V4l2, ImxVpu, Vulkan, VtEnc, Mf] {
                let why = room(SecondStream::On, e, &m, FHD30, LIGHT_MAX).unwrap_err();
                assert!(why.contains(e.element()), "{why}");
            }
        }
        for e in [Mpp, Jetson, X264, OpenH264] {
            assert_eq!(room(SecondStream::On, e, &Room::default(), FHD30, LIGHT_MAX), Ok(()), "{e:?}");
        }
    }

    #[test]
    fn the_light_stream_is_at_most_720p30_and_helps_only_a_heavy_main_stream() {
        use crate::quality::{SourceMode, ladder};
        for (w, h, fps) in [(1920, 1080, 60), (3840, 2160, 30), (1280, 1024, 60), (640, 480, 60), (1080, 1920, 24), (1280, 720, 60)] {
            let l = light_of(&ladder(SourceMode { width: w, height: h, fps }, 30));
            assert!(l.width <= 1280 && l.height <= 720 && l.fps <= 30 && l.bitrate_kbps <= 2000, "{l:?}");
        }
        assert_eq!(light_of(&[FHD60]).bitrate_kbps, 2000);
        assert!(helps(FHD30, LIGHT_MAX) && helps(level(1920, 1080, 30, 4000), LIGHT_MAX));
        assert!(!helps(level(1280, 720, 30, 3000), LIGHT_MAX) && !helps(LIGHT_MAX, LIGHT_MAX));
    }

    #[test]
    fn unknown_values_are_automatic() {
        for (s, v) in [
            ("auto", SecondStream::Auto),
            ("on", SecondStream::On),
            ("off", SecondStream::Off),
            ("", SecondStream::Auto),
            ("ON", SecondStream::Auto),
        ] {
            assert_eq!(SecondStream::parse(s), v, "{s}");
        }
    }
}
