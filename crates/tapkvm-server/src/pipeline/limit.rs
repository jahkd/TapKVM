//! What the selected encoder can do: the largest picture, and the frame rate for
//! each size. The quality ladder stays within it (`quality.rs`).
//!
//! The limit belongs to the encoder and its chip. An admin who accepts video beyond
//! the board's recommendation (`video.board_limit`) does not change it.
//!
//! More than 1080p30 needs a reason: a measurement on a PC, or a source for the chip
//! on an ARM board. Everything else keeps [`EncoderLimit::basic`].

use super::{Backend, Encoder};
use serde::{Deserialize, Serialize};

/// H.264 hardware stops at this width. The height is the largest that level 5.1 has with it.
pub const MAX_SIZE: (u32, u32) = (4096, 2304);
/// An encoder must be this many percent as fast as the video.
pub const MARGIN: u32 = 150;

/// The highest frame rate for each size class. 0: pictures of this size are scaled down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rates {
    /// At most 720 lines.
    pub p720: u32,
    /// At most 1920x1080.
    pub p1080: u32,
    /// At most 1920x1200.
    pub p1200: u32,
    /// At most 2560x1440.
    pub p1440: u32,
    /// At most 4096x2304.
    pub p2160: u32,
}

impl Rates {
    pub const BASIC: Rates = Rates { p720: 60, p1080: 30, p1200: 0, p1440: 0, p2160: 0 };

    /// The highest frame rate for a picture of this size. 0: it is too large.
    pub fn fps(&self, width: u32, height: u32) -> u32 {
        let within = |w, h| width <= w && height <= h;
        match () {
            _ if within(1920, 720) => self.p720,
            _ if within(1920, 1080) => self.p1080,
            _ if within(1920, 1200) => self.p1200,
            _ if within(2560, 1440) => self.p1440,
            _ if within(MAX_SIZE.0, MAX_SIZE.1) => self.p2160,
            _ => 0,
        }
    }

    /// The smaller of both for each size.
    fn min(self, o: Rates) -> Rates {
        Rates {
            p720: self.p720.min(o.p720),
            p1080: self.p1080.min(o.p1080),
            p1200: self.p1200.min(o.p1200),
            p1440: self.p1440.min(o.p1440),
            p2160: self.p2160.min(o.p2160),
        }
    }

    /// The largest picture (width, height). A larger source is scaled down to it.
    pub fn max_size(&self) -> (u32, u32) {
        match () {
            _ if self.p2160 > 0 => MAX_SIZE,
            _ if self.p1440 > 0 => (2560, 1440),
            _ if self.p1200 > 0 => (1920, 1200),
            _ => (1920, 1080),
        }
    }
}

/// The limit of the encoder in use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EncoderLimit {
    /// What the server selects by itself.
    pub auto: Rates,
    /// What an admin can select. Never less than `auto`.
    pub on_request: Rates,
    /// Where these values come from, for the admin page.
    pub reason: String,
}

impl EncoderLimit {
    /// 1080p30 or 720p60, the limit of every encoder before 1.6.0.
    pub fn basic(reason: &str) -> Self {
        Self { auto: Rates::BASIC, on_request: Rates::BASIC, reason: reason.into() }
    }
}

/// The largest video that the admin wants (`video.max_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaxMode {
    #[default]
    Auto,
    P1080p30,
    P1080p60,
    P1440p60,
    P2160p30,
}

impl MaxMode {
    pub const NAMES: &[&str] = &["auto", "1080p30", "1080p60", "1440p60", "2160p30"];

    /// An unknown value counts as automatic.
    pub fn parse(s: &str) -> Self {
        match s {
            "1080p30" => Self::P1080p30,
            "1080p60" => Self::P1080p60,
            "1440p60" => Self::P1440p60,
            "2160p30" => Self::P2160p30,
            _ => Self::Auto,
        }
    }

    /// What the ladder can use. Never more than the encoder can do.
    pub fn rates(self, l: &EncoderLimit) -> Rates {
        let p1080p60 = Rates { p1080: 60, ..Rates::BASIC };
        let p1440p60 = Rates { p1200: 60, p1440: 60, ..p1080p60 };
        let wanted = match self {
            Self::Auto => return l.auto,
            Self::P1080p30 => Rates::BASIC,
            Self::P1080p60 => p1080p60,
            Self::P1440p60 => p1440p60,
            Self::P2160p30 => Rates { p2160: 30, ..p1440p60 },
        };
        wanted.min(l.on_request)
    }
}

/// How fast an encoder is on this PC, in frames a second. Kept in the database. 0: not
/// known, because the measurement of this size failed. It comes again later.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Speed {
    /// The GPU, its driver, the processor, GStreamer and the options. Another key: measure again.
    pub key: String,
    pub p1080: u32,
    pub p1440: u32,
    pub p2160: u32,
    /// When it was measured (Unix time).
    pub at: i64,
}

/// What a person can do about a missing measurement.
pub const HOW_TO_MEASURE: &str = "TapKVM measures it when nobody watches. Or press Test again on System → Hardware";

impl Speed {
    pub fn is_complete(&self) -> bool {
        self.p1080 > 0 && self.p1440 > 0 && self.p2160 > 0
    }
}

/// The machine, as far as the limit needs it.
pub struct Machine<'a> {
    pub pc: bool,
    /// `max_fps_1080` of the board profile. 60 stands only in the profiles of boards
    /// with a source for it: RK3588, RK3576, Orin NX and AGX Orin.
    pub board_fps_1080: u32,
    pub speed: Option<&'a Speed>,
}

pub fn encoder_limit(backend: Backend, encoder: Encoder, m: &Machine) -> EncoderLimit {
    use Encoder::*;
    if backend == Backend::Tc358743 {
        return EncoderLimit::basic("the HDMI board on the camera connector sends at most 1080p30");
    }
    match encoder {
        V4l2 | ImxVpu => EncoderLimit::basic("nothing shows that this encoder can do more than 1080p30"),
        Vulkan | VtEnc | Mf => EncoderLimit::basic("TapKVM does not measure this encoder"),
        _ if m.pc => match m.speed {
            Some(s) => measured(s),
            None => EncoderLimit::basic(&format!("the speed is not measured yet. {HOW_TO_MEASURE}")),
        },
        Mpp | Jetson if m.board_fps_1080 >= 60 => {
            let auto = Rates { p1080: 60, ..Rates::BASIC };
            EncoderLimit {
                auto,
                on_request: Rates { p1200: 60, p1440: 60, p2160: 30, ..auto },
                reason: "the maker of this chip states 1080p60 and more".into(),
            }
        }
        _ => EncoderLimit::basic("nothing shows that this board can do more than 1080p30"),
    }
}

fn measured(s: &Speed) -> EncoderLimit {
    let rate = |speed: u32| [60, 30].into_iter().find(|fps| speed.saturating_mul(100) >= fps * MARGIN).unwrap_or(0);
    let frames = |speed: u32| if speed > 0 { format!("{speed} frames a second") } else { "not known".into() };
    let p1440 = rate(s.p1440);
    let auto = Rates {
        p1080: rate(s.p1080).max(Rates::BASIC.p1080),
        // Not measured: 1200 lines have 1.11 times the pixels of 1080.
        p1200: rate(s.p1080 / 10 * 9).max(p1440),
        p1440,
        p2160: rate(s.p2160).min(30),
        ..Rates::BASIC
    };
    EncoderLimit {
        auto,
        on_request: auto,
        reason: format!(
            "measured on this computer: {} in 1080p, {} in 1440p and {} in 4K. TapKVM uses a size only if the encoder is 1.5 times as fast as the video",
            frames(s.p1080),
            frames(s.p1440),
            frames(s.p2160)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(speed: Option<&Speed>) -> Machine<'_> {
        Machine { pc: true, board_fps_1080: 0, speed }
    }
    fn speed(p1080: u32, p1440: u32, p2160: u32) -> Speed {
        Speed { p1080, p1440, p2160, ..Default::default() }
    }

    #[test]
    fn a_size_counts_only_with_the_margin() {
        let of = |a, b, c| encoder_limit(Backend::Uvc, Encoder::Va, &pc(Some(&speed(a, b, c)))).auto;
        assert_eq!(of(90, 90, 45), Rates { p720: 60, p1080: 60, p1200: 60, p1440: 60, p2160: 30 });
        assert_eq!(of(89, 89, 44), Rates { p720: 60, p1080: 30, p1200: 30, p1440: 30, p2160: 0 });
        assert_eq!(of(90, 44, 200), Rates { p720: 60, p1080: 60, p1200: 30, p1440: 0, p2160: 30 }, "4K at most 30");
        // The AMD graphics of a Ryzen 5 7600 (measured: 70, 40 and 18).
        assert_eq!(of(70, 40, 18), Rates { p720: 60, p1080: 30, p1200: 30, p1440: 0, p2160: 0 });
        assert_eq!(of(0, 0, 0), Rates::BASIC, "a failed measurement takes nothing away");
        assert_eq!(of(u32::MAX, u32::MAX, u32::MAX).p1440, 60);
    }

    #[test]
    fn sizes_are_classes_and_never_wider_than_4096() {
        let r = Rates { p720: 60, p1080: 50, p1200: 40, p1440: 35, p2160: 30 };
        for (w, h, fps) in [
            (1280, 720, 60),
            (1920, 720, 60),
            (1024, 768, 50),
            (1920, 1080, 50),
            (1600, 1200, 40),
            (2560, 1080, 35),
            (2560, 1440, 35),
            (2560, 1600, 30),
            (3840, 2160, 30),
            (4096, 2160, 30),
            (5120, 1440, 0),
            (4098, 720, 0),
        ] {
            assert_eq!(r.fps(w, h), fps, "{w}x{h}");
        }
        assert_eq!(r.max_size(), (4096, 2304));
        assert_eq!(Rates { p2160: 0, ..r }.max_size(), (2560, 1440));
        assert_eq!(Rates { p2160: 0, p1440: 0, ..r }.max_size(), (1920, 1200));
        assert_eq!(Rates::BASIC.max_size(), (1920, 1080));
    }

    /// The fixed rule of 1.6.0: these keep exactly the limit of 1.5.1.
    #[test]
    fn a_pi_a_weak_board_and_an_unknown_board_keep_the_old_limit() {
        let fast = speed(900, 900, 900);
        for b in crate::board::all().iter().filter(|b| b.id.starts_with("raspberrypi/")) {
            for backend in [Backend::Tc358743, Backend::Uvc, Backend::HdmiRx, Backend::Test] {
                for e in super::super::LINUX_ORDER {
                    let m = Machine { pc: false, board_fps_1080: b.video.max_fps_1080, speed: Some(&fast) };
                    let l = encoder_limit(backend, e, &m);
                    assert_eq!((l.auto, l.on_request), (Rates::BASIC, Rates::BASIC), "{} {e:?}", b.id);
                }
            }
        }
        // The HDMI board on the camera connector limits every machine.
        assert_eq!(
            encoder_limit(Backend::Tc358743, Encoder::Mpp, &Machine { pc: false, board_fps_1080: 60, speed: None }).auto,
            Rates::BASIC
        );
        // An unknown board, also with a Rockchip encoder. A measurement does not count there.
        let unknown = crate::board::by_id(crate::board::GENERIC).unwrap().video.max_fps_1080;
        for e in [Encoder::Mpp, Encoder::Jetson, Encoder::X264, Encoder::V4l2] {
            let m = Machine { pc: false, board_fps_1080: unknown, speed: Some(&fast) };
            assert_eq!(encoder_limit(Backend::Uvc, e, &m).on_request, Rates::BASIC, "{e:?}");
        }
        // Not measured, or never measured.
        assert_eq!(encoder_limit(Backend::Uvc, Encoder::Nvenc, &pc(None)).auto, Rates::BASIC);
        for e in [Encoder::Vulkan, Encoder::V4l2] {
            assert_eq!(encoder_limit(Backend::Uvc, e, &pc(Some(&fast))).on_request, Rates::BASIC, "{e:?}");
        }
    }

    /// Only chips with a source get more: RK3588, RK3576 and the Orin modules with an encoder.
    #[test]
    fn arm_chips_with_a_source_get_1080p60_and_the_rest_on_request() {
        let mut with_more = 0;
        for b in crate::board::all() {
            let fps = b.video.max_fps_1080;
            let known = ["RK3588", "RK3576", "AGX Orin", "Orin NX"].iter().any(|c| b.name.contains(c));
            assert_eq!(fps >= 60, known, "{}: 60 in a profile needs a source for the chip", b.id);
            let encoder = if b.id.starts_with("nvidia/") { Encoder::Jetson } else { Encoder::Mpp };
            let l = encoder_limit(Backend::Uvc, encoder, &Machine { pc: false, board_fps_1080: fps, speed: None });
            if known {
                with_more += 1;
                assert_eq!(l.auto, Rates { p1080: 60, ..Rates::BASIC });
                assert_eq!((l.on_request.p1440, l.on_request.p2160), (60, 30));
            } else {
                assert_eq!(l.on_request, Rates::BASIC, "{}", b.id);
            }
            // The software encoder of the same board stays as it was.
            let sw = encoder_limit(Backend::Uvc, Encoder::X264, &Machine { pc: false, board_fps_1080: fps, speed: None });
            assert_eq!(sw.on_request, Rates::BASIC);
        }
        assert!(with_more > 20);
    }
}
