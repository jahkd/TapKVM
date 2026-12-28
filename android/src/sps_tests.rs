//! SPS bytes made by the encoders that a box uses, and wrong ones.

use super::*;

/// (encoder, SPS, size, common, colours). Made with GStreamer 1.28 from a test picture.
const REAL: [(&str, &str, (u32, u32), Colours); 5] = [
    ("nvh264enc", SEEDS[0], (1920, 1080), Colours { bt709: true, full: false }),
    ("nvh264enc, High", SEEDS[1], (1920, 1200), Colours { bt709: true, full: false }),
    ("vah264enc", SEEDS[2], (1920, 1080), Colours { bt709: false, full: false }),
    ("x264enc", SEEDS[3], (1920, 1080), Colours { bt709: true, full: false }),
    ("x264enc 640x480", SEEDS[4], (640, 480), Colours { bt709: false, full: false }),
];

pub fn unit(sps: &[u8]) -> Vec<u8> {
    let mut u = vec![0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1];
    u.extend_from_slice(sps);
    u.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, 0, 0, 1, 0x65, 0x88]);
    u
}

#[test]
fn the_size_and_the_colours_of_each_encoder() {
    for (name, hex, (w, h), colours) in REAL {
        let got = find(&unit(&hex::decode(hex).unwrap()));
        assert_eq!(got, Some(Sps { w, h, common: true, colours }), "{name}");
    }
}

/// OpenH264 writes no colours: the SPS ends after the crop.
#[test]
fn the_encoder_of_the_tests() {
    let rgba = vec![90u8; 66 * 50 * 4];
    let src = openh264::formats::RgbaSliceU8::new(&rgba, (66, 50));
    let yuv = openh264::formats::YUVBuffer::from_rgb_source(src);
    let data = openh264::encoder::Encoder::new().unwrap().encode(&yuv).unwrap().to_vec();
    let s = find(&data).expect("an SPS");
    assert_eq!((s.w, s.h, s.common), (66, 50, true), "with the crop");
}

/// Each cut and each changed bit is read or refused, and never ends the app.
#[test]
fn wrong_bytes_are_refused() {
    assert_eq!(find(&[]), None);
    assert_eq!(find(&[0, 0, 1]), None);
    assert_eq!(find(&[0, 0, 1, 0x67]), None);
    assert_eq!(find(&unit(&[0x67])), None);
    assert_eq!(find(&unit(&[0x67, 0x64, 0, 0x28, 0, 0, 3, 0, 0, 3, 0, 0, 3])), None, "a number with too many zeros");
    for (_, hex, ..) in REAL {
        let sps = hex::decode(hex).unwrap();
        for n in 0..sps.len() {
            let _ = find(&unit(&sps[..n]));
            let _ = in_order(&unit(&sps[..n]));
            for bit in 0..8 {
                let mut s = sps.clone();
                s[n] ^= 1 << bit;
                if let Some(u) = in_order(&unit(&s)) {
                    assert_eq!(find(&u), find(&unit(&s)));
                }
                if let Some(s) = find(&unit(&s)) {
                    assert!((16..=16384).contains(&s.w) && (16..=16384).contains(&s.h), "{s:?}");
                }
            }
        }
    }
}

/// High 4:4:4 and 10 bits: the picture can be right, but not for the video hardware.
#[test]
fn uncommon_formats_are_not_for_hardware() {
    let mut sps = hex::decode(REAL[1].1).unwrap();
    sps[1] = 110; // High 10
    assert_eq!(find(&unit(&sps)).map(|s| s.common), Some(false));
}

/// Android's own decoder kept five pictures back for a stream of nvh264enc, and two for one of
/// x264enc (measured in the emulator, 2026-12-28). Of these encoders, only nvh264enc does not
/// say that no picture is out of order. FFmpeg (trace_headers) reads the same from them.
#[test]
fn the_decoder_is_told_that_no_picture_is_out_of_order() {
    for (name, hex, ..) in REAL {
        let before = unit(&hex::decode(hex).unwrap());
        let changed = in_order(&before);
        assert_eq!(changed.is_some(), name.starts_with("nvh264enc"), "{name}");
        let Some(after) = changed else { continue };
        assert_eq!(find(&after), find(&before), "{name}: the same picture");
        assert_eq!(in_order(&after), None, "{name}: it is there now");
        let rest = |u: &[u8]| u[u.windows(4).position(|w| w == [0, 1, 0x68, 0xce]).unwrap()..].to_vec();
        assert_eq!(rest(&after), rest(&before), "{name}: the bytes after the SPS stay");
        assert!(after.starts_with(&before[..10]), "{name}: and the ones before it");
    }
}

/// The changed SPS is a correct one: OpenH264 decodes the same picture with it.
#[test]
fn a_changed_sps_gives_the_same_picture() {
    let rgba: Vec<u8> = (0..66 * 50).flat_map(|i| [(i % 251) as u8, 90, 200, 255]).collect();
    let src = openh264::formats::RgbaSliceU8::new(&rgba, (66, 50));
    let yuv = openh264::formats::YUVBuffer::from_rgb_source(src);
    let data = openh264::encoder::Encoder::new().unwrap().encode(&yuv).unwrap().to_vec();
    assert_eq!(in_order(&data), None, "OpenH264 says it");
    // The same without the optional part, as some encoders of boards send it.
    let at = place(&data).unwrap();
    let mut b = Bits::new(&data[at.clone()]);
    parse(&mut b).unwrap();
    let mut plain = Writer::default();
    plain.copy(&b, b.vui);
    plain.bits(1, 2);
    let data = [&data[..at.start], &plain.nal(), &data[at.end..]].concat();
    let picture = |data: &[u8]| {
        let mut out = vec![0; 66 * 50 * 4];
        openh264::decoder::Decoder::new().unwrap().decode(data).unwrap().expect("a picture").write_rgba8(&mut out);
        out
    };
    let changed = in_order(&data).expect("a changed SPS");
    assert!(picture(&changed) == picture(&data));
}

/// xorshift64*: the same numbers in each run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: u64) -> u32 {
        (self.next() % n) as u32
    }
    /// Mostly small, at times as large as a number can be.
    fn number(&mut self) -> u32 {
        let n = if self.below(8) == 0 { u64::from(u32::MAX) - 1 } else { 40 };
        self.below(n)
    }
}

/// An SPS with each optional part at random: scaling lists, a list of picture orders, a crop,
/// and a VUI with the buffers of both kinds, up to more than an SPS can have.
fn made(r: &mut Rng) -> Vec<u8> {
    let mut o = Writer::default();
    let high = r.below(2) == 1;
    o.bits(if high { 100 } else { 66 }, 8);
    o.bits(r.below(1 << 16), 16);
    o.ue(0);
    if high {
        for v in [1, 0, 0] {
            o.ue(v);
        }
        o.bits(0, 1);
        let lists = r.below(2);
        o.bits(lists, 1);
        for i in 0..lists * 8 {
            let there = r.below(2);
            o.bits(there, 1);
            for _ in 0..there * if i < 6 { 16 } else { 64 } {
                o.ue(1 + r.below(2)); // never to zero for long: the list goes on
            }
        }
    }
    o.ue(r.below(13));
    let order = r.below(3);
    o.ue(order);
    if order == 0 {
        o.ue(r.below(13));
    } else if order == 1 {
        o.bits(0, 1);
        o.ue(r.number());
        o.ue(r.number());
        let n = [0, 3, 255, 256][r.below(4) as usize];
        o.ue(n);
        for _ in 0..n {
            o.ue(r.number());
        }
    }
    o.ue(r.below(18));
    o.bits(0, 1);
    o.ue(r.below(130));
    o.ue(r.below(80));
    o.bits(0b11, 2);
    let crop = r.below(2);
    o.bits(crop, 1);
    for _ in 0..crop * 4 {
        o.ue(r.below(5));
    }
    let vui = r.below(4) > 0;
    o.bits(u32::from(vui), 1);
    if vui {
        o.bits(0, 2);
        o.bits(0b11_0101, 6); // a video signal, unspecified, limited, with colours
        for _ in 0..3 {
            o.bits(1 + r.below(8), 8);
        }
        o.bits(0, 2);
        for _ in 0..2 {
            let there = r.below(2);
            o.bits(there, 1);
            if there == 1 {
                let n = [0, 1, 31, 32][r.below(4) as usize];
                o.ue(n);
                o.bits(0, 8);
                for _ in 0..=n {
                    o.ue(r.number());
                    o.ue(r.number());
                    o.bits(0, 1);
                }
                o.bits(r.below(1 << 20), 20);
            }
        }
        // The low delay bit can be there or not: both are read or refused.
        o.bits(r.below(8), 3);
        o.bits(0, 1);
    }
    o.bits(1, 1);
    [&[0x67], &o.nal()[..]].concat()
}

/// The checks of the fuzz target with many inputs: whole SPS, damaged ones, several changes
/// in one, and bytes that look like start codes.
#[test]
fn no_input_ends_the_app_or_changes_the_picture() {
    let mut r = Rng(0x1600_1600);
    let (mut read, mut changed) = (0, 0);
    for _ in 0..6000 {
        let whole = unit(&made(&mut r));
        read += u32::from(find(&whole).is_some());
        changed += u32::from(in_order(&whole).is_some());
        examine(&[&[255], &whole[..]].concat());
        let mut damaged = whole.clone();
        for _ in 0..1 + r.below(6) {
            let at = r.below(damaged.len() as u64) as usize;
            damaged[at] = r.next() as u8;
        }
        damaged.truncate(1 + r.below(2 * damaged.len() as u64) as usize);
        examine(&[&[255], &damaged[..]].concat());
        let few: Vec<u8> = (0..1 + 2 * r.below(8)).map(|i| if i == 0 { (r.next() % 5) as u8 } else { r.next() as u8 }).collect();
        examine(&few);
        let zeros: Vec<u8> = (0..r.below(80)).map(|_| [0, 0, 1, 3, 0x67, r.next() as u8][r.below(6) as usize]).collect();
        examine(&[&[255], &zeros[..]].concat());
    }
    assert!(read > 2000 && changed > 1000, "most are correct ones: {read}, {changed}");
}

/// Zeros that no encoder leaves in an SPS make the changed one longer than what is read of it.
#[test]
fn an_sps_that_gets_too_long_is_not_changed() {
    let mut o = Writer::default();
    o.bits(66, 8);
    o.bits(0, 16);
    o.ue(0);
    o.ue(0);
    o.ue(1);
    o.bits(0, 1);
    o.ue(0);
    o.ue(0);
    o.ue(240);
    for _ in 0..120 {
        o.ue(u32::MAX >> 1); // 31 zeros, a one, 31 zeros
        o.ue(0); // a one
    }
    o.ue(1);
    o.bits(0, 1);
    o.ue(39);
    o.ue(29);
    o.bits(0b1_1001, 5);
    // The bytes as they are, without the ones that keep start codes out.
    let whole = unit(&[&[0x67], &o.data[..]].concat());
    assert!(find(&whole).is_some());
    assert_eq!(in_order(&whole), None);
    examine(&[&[255], &whole[..]].concat());
}
