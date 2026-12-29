//! SPS bytes made by the encoders that a box uses, and wrong ones.

use super::*;

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect()
}
// Written by the encoders with the options of the server (GStreamer 1.28), 1920x1080.
const X264_HIGH: &str = "67640028acb403c0113f2e02d40404050000030001000003003c8f1832a0";
const VA_AMD: &str = "2764002aac72301e0089f97ff000100011000003000100000300789f08846480";
const NVENC: &str = "6742c02a95900780227e5c05a808080a000007d00003a98108";
const OPENH264: &str = "6742c02a8c680780227e5807844235";
/// `X264_HIGH` without its VUI.
const NO_VUI: &str = "67640028acb403c0113f2a";

fn au(sps: &str) -> Vec<u8> {
    [&[0, 0, 0, 1, 9, 0xf0, 0, 0, 0, 1][..], &hex(sps), &[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, 0, 0, 1, 0x65, 0x88, 0, 0, 3, 1]].concat()
}
/// `bt709`: x264enc and nvh264enc name their colours.
fn said_as(bt709: bool, reorder: Option<u32>, profile: u8, level: u8) -> Info {
    Info { colours: Colours { bt709, full: false }, ..said(reorder, profile, level) }
}
fn said(reorder: Option<u32>, profile: u8, level: u8) -> Info {
    Info { width: 1920, height: 1080, profile, level, reorder, colours: Colours::default(), common: matches!(profile, 66 | 77 | 100) }
}

#[test]
fn the_size_and_the_sorting_are_read() {
    assert_eq!(info(&au(X264_HIGH)), Some(said_as(true, Some(0), 100, 40)));
    assert_eq!(info(&au(VA_AMD)), Some(said(Some(0), 100, 42)));
    assert_eq!(info(&au(NVENC)), Some(said_as(true, None, 66, 42)));
    assert_eq!(info(&au(OPENH264)), Some(said(Some(0), 66, 42)));
    assert_eq!(info(&au(NO_VUI)), Some(said(None, 100, 40)));
    assert_eq!(info(&[0, 0, 1, 0x65, 1, 2]), None);
    assert_eq!(info(&[]), None);
}

/// A decoder goes on with another profile, level or order. It does not with another size,
/// kind of picture or other colours.
#[test]
fn what_an_open_decoder_can_go_on_with() {
    let a = said(None, 66, 40);
    assert!(a.same_picture(&Info { reorder: Some(0), profile: 100, level: 42, ..a }));
    for (what, b) in [
        ("width", Info { width: 1280, ..a }),
        ("height", Info { height: 1088, ..a }),
        ("4:4:4", Info { common: false, ..a }),
        ("BT.709", Info { colours: Colours { bt709: true, full: false }, ..a }),
        ("the full range", Info { colours: Colours { bt709: false, full: true }, ..a }),
    ] {
        assert!(!a.same_picture(&b) && !b.same_picture(&a), "{what}");
    }
}

/// A stream that does not say "no sorting" held 4 pictures back in the graphics hardware.
#[test]
fn a_missing_statement_is_written_and_the_rest_stays() {
    for (sps, profile, level) in [(NVENC, 66, 42), (NO_VUI, 100, 40)] {
        let old = au(sps);
        let new = low_delay(&old, Reader::Standard);
        assert_eq!(info(&new), Some(said_as(sps == NVENC, Some(0), profile, level)), "{sps}");
        assert!(new.starts_with(&old[..10]) && new.ends_with(&old[10 + sps.len() / 2..]), "the other units are the same");
        assert!(matches!(low_delay(&new, Reader::Standard), Cow::Borrowed(_)), "right now");
    }
    for sps in [X264_HIGH, VA_AMD, OPENH264] {
        assert!(matches!(low_delay(&au(sps), Reader::Standard), Cow::Borrowed(_)), "{sps}");
    }
}

#[test]
fn openh264_gets_a_profile_that_it_does_not_sort() {
    for (sps, level) in [(X264_HIGH, 40), (VA_AMD, 42), (NO_VUI, 40)] {
        let new = low_delay(&au(sps), Reader::OpenH264).into_owned();
        assert_eq!(info(&new), Some(said_as(sps == X264_HIGH, Some(0), 83, level)), "{sps}");
    }
    // Main: the fields of High are put in.
    let mut main = Writer(vec![]);
    main.copy(&hex(NO_VUI), 0..8);
    main.u(77, 8);
    main.copy(&hex(NO_VUI), 16..33);
    let high = unescape(&hex(NO_VUI));
    let s = Sps::parse(&high).unwrap();
    main.copy(&high, s.after_id + 7..s.vui + 1);
    let main = [&[0, 0, 1][..], &escape(&main.finish())].concat();
    assert_eq!(info(&main), Some(said(None, 77, 40)));
    assert_eq!(info(&low_delay(&main, Reader::OpenH264)), Some(said(Some(0), 83, 40)));
    for sps in [NVENC, OPENH264] {
        assert!(matches!(low_delay(&au(sps), Reader::OpenH264), Cow::Borrowed(_)), "{sps}: Baseline is right as it is");
    }
}

#[test]
fn a_stream_that_needs_sorting_is_not_changed() {
    let high = unescape(&hex(NO_VUI));
    let s = Sps::parse(&high).unwrap();
    let mut w = Writer(vec![]);
    w.copy(&high, 0..s.vui);
    w.u(1, 1);
    w.u(0, 8);
    w.u(3, 2);
    for v in [0, 0, 15, 15, 2, 4] {
        w.ue(v);
    }
    let au = [&[0, 0, 1][..], &escape(&w.finish())].concat();
    assert_eq!(info(&au).unwrap().reorder, Some(2));
    for r in [Reader::Standard, Reader::OpenH264] {
        assert!(matches!(low_delay(&au, r), Cow::Borrowed(_)));
    }
}

/// The encoders of TapKVM send limited range. A stream that says full range is read so.
#[test]
fn the_range_of_the_values_is_read() {
    let high = unescape(&hex(NO_VUI));
    let s = Sps::parse(&high).unwrap();
    for (full, colours) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
        let mut w = Writer(vec![]);
        w.copy(&high, 0..s.vui);
        w.u(0b1001, 4); // a VUI, no aspect ratio, no overscan, a signal type
        w.u(5, 3);
        w.u(full, 1);
        w.u(colours, 1);
        if colours == 1 {
            w.u(0x010101, 24);
        }
        w.u(0, 6);
        let au = [&[0, 0, 1][..], &escape(&w.finish())].concat();
        assert_eq!(info(&au), Some(Info { colours: Colours { bt709: colours == 1, full: full == 1 }, ..said(None, 100, 40) }));
        assert_eq!(info(&low_delay(&au, Reader::Standard)).map(|i| (i.colours.full, i.reorder)), Some((full == 1, Some(0))));
    }
}

/// The input comes from the network: a damaged unit must not end the viewer.
#[test]
fn damaged_parameter_sets_are_harmless() {
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for i in 0..60_000 {
        let mut b = au([X264_HIGH, VA_AMD, NVENC, OPENH264, NO_VUI][i % 5]);
        for _ in 0..1 + rnd() % 4 {
            let at = 10 + (rnd() as usize) % (b.len() - 10);
            b[at] = rnd() as u8;
        }
        b.truncate(b.len() - (rnd() as usize) % 24);
        for r in [Reader::Standard, Reader::OpenH264] {
            let new = low_delay(&b, r);
            assert!(new.len() <= b.len() + 64);
            if let (Some(a), Some(n)) = (info(&b), info(&new)) {
                assert_eq!((a.width, a.height), (n.width, n.height));
            }
        }
    }
    let zeros = vec![0; 1000];
    assert_eq!(low_delay(&zeros, Reader::Standard).len(), 1000);
}

#[test]
fn emulation_bytes_come_and_go() {
    for raw in [&[0u8, 0, 0, 0, 0, 1][..], &[0, 0, 3, 0, 0, 2], &[7, 0, 0], &[]] {
        let e = escape(raw);
        assert_eq!(unescape(&e), raw);
        assert!(!e.windows(3).any(|w| w[..2] == [0, 0] && w[2] < 3));
    }
}

// ================================================================ the encoders, and random input

/// (encoder, SPS, size, BT.709). Made with GStreamer 1.28 from a test picture.
const REAL: [(&str, &str, (u32, u32), bool); 5] = [
    ("nvh264enc", SEEDS[0], (1920, 1080), true),
    ("nvh264enc, High", SEEDS[1], (1920, 1200), true),
    ("vah264enc", SEEDS[2], (1920, 1080), false),
    ("x264enc", SEEDS[3], (1920, 1080), true),
    ("x264enc 640x480", SEEDS[4], (640, 480), false),
];

fn unit(sps: &[u8]) -> Vec<u8> {
    let mut u = vec![0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1];
    u.extend_from_slice(sps);
    u.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, 0, 0, 1, 0x65, 0x88]);
    u
}

/// The access unit for the video hardware, if it is not right as it is.
fn in_order(unit: &[u8]) -> Option<Vec<u8>> {
    match low_delay(unit, Reader::Standard) {
        Cow::Owned(u) => Some(u),
        Cow::Borrowed(_) => None,
    }
}

/// Everything that a decoder must not see change: all but the statement about sorting.
fn picture(au: &[u8]) -> Option<Info> {
    info(au).map(|i| Info { reorder: None, ..i })
}

#[test]
fn the_size_and_the_colours_of_each_encoder() {
    for (name, sps, (w, h), bt709) in REAL {
        let i = info(&unit(&hex(sps))).unwrap();
        assert_eq!((i.width, i.height, i.common, i.colours), (w, h, true, Colours { bt709, full: false }), "{name}");
    }
}

/// Each cut and each changed bit is read or refused, and never ends the app.
#[test]
fn wrong_bytes_are_refused() {
    assert_eq!(info(&[]), None);
    assert_eq!(info(&[0, 0, 1]), None);
    assert_eq!(info(&[0, 0, 1, 0x67]), None);
    assert_eq!(info(&unit(&[0x67])), None);
    assert_eq!(info(&unit(&[0x67, 0x64, 0, 0x28, 0, 0, 3, 0, 0, 3, 0, 0, 3])), None, "a number with too many zeros");
    for (_, sps, ..) in REAL {
        let sps = hex(sps);
        for n in 0..sps.len() {
            let _ = info(&unit(&sps[..n]));
            let _ = low_delay(&unit(&sps[..n]), Reader::OpenH264);
            let _ = in_order(&unit(&sps[..n]));
            for bit in 0..8 {
                let mut s = sps.clone();
                s[n] ^= 1 << bit;
                if let Some(u) = in_order(&unit(&s)) {
                    assert_eq!(picture(&u), picture(&unit(&s)));
                }
                if let Some(s) = info(&unit(&s)) {
                    assert!((16..=16384).contains(&s.width) && (16..=16384).contains(&s.height), "{s:?}");
                }
            }
        }
    }
}

const BT709: ColourDescription = ColourDescription { full_range: false, primaries: 1, transfer: 1, matrix: 1 };
/// What a PC sends: sRGB, as BT.601. And the same from a card with JPEG.
const PC: ColourDescription = ColourDescription { full_range: false, primaries: 1, transfer: 13, matrix: 6 };
const PC_JPEG: ColourDescription = ColourDescription { full_range: true, ..PC };

#[test]
fn the_colours_that_an_sps_names_are_read() {
    for (sps, want) in [(NVENC, Some(BT709)), (X264_HIGH, Some(BT709)), (VA_AMD, None), (OPENH264, None), (NO_VUI, None)] {
        assert_eq!(described(&au(sps)), want, "{sps}");
    }
    assert_eq!(described(&[0, 0, 1, 0x65, 1, 2]), None);
}

/// The server names the colours of an encoder that does not do it. All the rest stays.
#[test]
fn an_sps_without_colours_gets_them() {
    for c in [BT709, PC, PC_JPEG] {
        for sps in [VA_AMD, OPENH264, NO_VUI, SEEDS[2]] {
            let old = hex(sps);
            let new = with_colours(&old, c).into_owned();
            let (a, b) = (info(&unit(&old)).unwrap(), info(&unit(&new)).unwrap());
            assert_eq!((a.colours, b.colours), (Colours::default(), Colours { bt709: c == BT709, full: c.full_range }), "{sps}");
            assert_eq!(b, Info { colours: b.colours, ..a }, "{sps}");
            assert_eq!(described(&unit(&new)), Some(c), "{sps}");
            assert!(matches!(with_colours(&new, c), Cow::Borrowed(_)), "{sps}: it is there now");
            assert_eq!(described(&low_delay(&unit(&new), Reader::OpenH264)), Some(c), "{sps}: the change for low delay keeps them");
        }
    }
    // The rest of the VUI after the colours is the same, bit for bit: the time and the limits.
    for sps in [VA_AMD, OPENH264] {
        let raw = unescape(&hex(sps));
        let old = Sps::parse(&raw).unwrap();
        let Some(Unnamed::Signal(at)) = old.unnamed else { panic!("{sps}: it says nothing about its colours") };
        let new = old.with_colours(&raw, PC_JPEG).unwrap();
        let bits = |b: &[u8]| -> String { b.iter().map(|b| format!("{b:08b}")).collect::<String>().trim_end_matches('0').into() };
        assert_eq!(bits(&raw)[..at], bits(&new)[..at], "{sps}");
        assert_eq!(bits(&raw)[at + 1..], bits(&new)[at + 6 + 24..], "{sps}");
    }
    // Only the range is there: it stays.
    let mut full = Writer(vec![]);
    let raw = hex(NO_VUI);
    full.copy(&raw, 0..Sps::parse(&raw).unwrap().vui);
    full.u(0b100, 3); // a VUI
    full.u(0b11_0110, 6); // the range is full, no colours
    full.u(0, 6);
    let full = escape(&full.finish());
    for c in [BT709, PC] {
        let new = with_colours(&full, c).into_owned();
        assert_eq!(info(&unit(&new)).unwrap().colours, Colours { bt709: c == BT709, full: true });
    }
    // The encoder names them, BT.601 too. And what is no whole SPS.
    let whole = hex(SEEDS[0]);
    for sps in [&hex(X264_HIGH)[..], &hex(NVENC), &hex(SEEDS[4]), &whole[..whole.len() - 8], &[0x68, 0xce, 0x3c, 0x80], &[0x67], &[]] {
        for c in [BT709, PC_JPEG] {
            assert!(matches!(with_colours(sps, c), Cow::Borrowed(s) if s == sps), "{sps:x?}");
        }
    }
}

/// A wrong end is no reason to refuse the size, but such an SPS is not changed.
#[test]
fn a_damaged_end_keeps_the_size_and_the_colours() {
    let whole = hex(SEEDS[0]);
    let cut = unit(&whole[..whole.len() - 8]);
    let i = info(&cut).expect("the size comes before the damage");
    assert_eq!((i.width, i.height, i.reorder, i.colours.bt709), (1920, 1080, None, true));
    for reader in [Reader::Standard, Reader::OpenH264] {
        assert!(matches!(low_delay(&cut, reader), Cow::Borrowed(_)));
    }
}

/// High 4:4:4 and 10 bits: the picture can be right, but not for the video hardware.
#[test]
fn uncommon_formats_are_not_for_hardware() {
    let mut sps = hex(REAL[1].1);
    sps[1] = 110; // High 10
    assert_eq!(info(&unit(&sps)).map(|s| s.common), Some(false));
}

/// Android's own decoder kept five pictures back for a stream of nvh264enc, and two for one of
/// x264enc (measured in the emulator, 2026-12-28). Of these encoders, only nvh264enc does not
/// say that no picture is out of order. FFmpeg (trace_headers) reads the same from them.
#[test]
fn the_decoder_is_told_that_no_picture_is_out_of_order() {
    for (name, sps, ..) in REAL {
        let before = unit(&hex(sps));
        let changed = in_order(&before);
        assert_eq!(changed.is_some(), name.starts_with("nvh264enc"), "{name}");
        let Some(after) = changed else { continue };
        assert_eq!(picture(&after), picture(&before), "{name}: the same picture");
        assert_eq!(info(&after).unwrap().reorder, Some(0));
        assert_eq!(in_order(&after), None, "{name}: it is there now");
        let rest = |u: &[u8]| u[u.windows(4).position(|w| w == [0, 1, 0x68, 0xce]).unwrap()..].to_vec();
        assert_eq!(rest(&after), rest(&before), "{name}: the bytes after the SPS stay");
        assert!(after.starts_with(&before[..10]), "{name}: and the ones before it");
    }
}

/// H.264 has sizes up to 16384 here: one block more is refused, and less than one block too.
#[test]
fn the_limits_of_the_size() {
    let sized = |w: u32, h: u32, progressive: u32, crop: [u32; 4]| {
        let mut o = Writer(vec![]);
        o.u(0x67, 8);
        o.u(66 << 16 | 40, 24);
        for v in [0, 0, 2, 1] {
            o.ue(v);
        }
        o.u(0, 1);
        o.ue(w - 1);
        o.ue(h - 1);
        o.u(progressive, 1);
        if progressive == 0 {
            o.u(0, 1);
        }
        o.u(0b11, 2);
        crop.iter().for_each(|c| o.ue(*c));
        o.u(0, 1);
        info(&unit(&escape(&o.finish()))).map(|i| (i.width, i.height))
    };
    assert_eq!(sized(1, 1, 1, [0; 4]), Some((16, 16)));
    assert_eq!(sized(1024, 1024, 1, [0; 4]), Some((16384, 16384)));
    assert_eq!(sized(1025, 1, 1, [0; 4]), None);
    assert_eq!(sized(1, 1025, 1, [0; 4]), None);
    assert_eq!(sized(1, 512, 0, [0; 4]), Some((16, 16384)));
    assert_eq!(sized(1, 513, 0, [0; 4]), None, "fields are half as high");
    assert_eq!(sized(1, 1, 1, [1, 0, 0, 0]), None);
    assert_eq!(sized(2, 2, 1, [0, 1, 0, 1]), Some((30, 30)));
    assert_eq!(sized(2, 2, 0, [0, 0, 0, 2]), Some((32, 56)), "with fields, a cut counts twice");
    assert_eq!(sized(2, 2, 1, [16, 1, 0, 0]), None, "more cut off than there is");
    assert_eq!(sized(2, 2, 1, [u32::MAX - 1, 9, 0, 0]), None);
    assert_eq!(sized(2, 2, 1, [1 << 31, 0, 0, 0]), None);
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
    let mut o = Writer(vec![]);
    let high = r.below(2) == 1;
    o.u(if high { 100 } else { 66 }, 8);
    o.u(r.below(1 << 16), 16);
    o.ue(0);
    if high {
        for v in [1, 0, 0] {
            o.ue(v);
        }
        o.u(0, 1);
        let lists = r.below(2);
        o.u(lists, 1);
        for i in 0..lists * 8 {
            let there = r.below(2);
            o.u(there, 1);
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
        o.u(0, 1);
        o.ue(r.number());
        o.ue(r.number());
        let n = [0, 3, 255, 256][r.below(4) as usize];
        o.ue(n);
        for _ in 0..n {
            o.ue(r.number());
        }
    }
    o.ue(r.below(18));
    o.u(0, 1);
    o.ue(r.below(130));
    o.ue(r.below(80));
    o.u(0b11, 2);
    let crop = r.below(2);
    o.u(crop, 1);
    for _ in 0..crop * 4 {
        o.ue(r.below(5));
    }
    let vui = r.below(4) > 0;
    o.u(u32::from(vui), 1);
    if vui {
        o.u(0, 2);
        o.u(0b11_0101, 6); // a video signal, unspecified, limited, with colours
        for _ in 0..3 {
            o.u(1 + r.below(8), 8);
        }
        o.u(0, 2);
        for _ in 0..2 {
            let there = r.below(2);
            o.u(there, 1);
            if there == 1 {
                let n = [0, 1, 31, 32][r.below(4) as usize];
                o.ue(n);
                o.u(0, 8);
                for _ in 0..=n {
                    o.ue(r.number());
                    o.ue(r.number());
                    o.u(0, 1);
                }
                o.u(r.below(1 << 20), 20);
            }
        }
        // The low delay bit can be there or not: both are read or refused.
        o.u(r.below(8), 3);
        o.u(0, 1);
    }
    [&[0x67], &escape(&o.finish())[..]].concat()
}

/// The checks of the fuzz target with many inputs: whole SPS, damaged ones, several changes
/// in one, and bytes that look like start codes.
#[test]
fn no_input_ends_the_app_or_changes_the_picture() {
    let mut r = Rng(0x1600_1600);
    let (mut read, mut changed) = (0, 0);
    for _ in 0..6000 {
        let whole = unit(&made(&mut r));
        read += u32::from(info(&whole).is_some());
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
    let mut o = Writer(vec![]);
    o.u(66, 8);
    o.u(0, 16);
    o.ue(0);
    o.ue(0);
    o.ue(1);
    o.u(0, 1);
    o.ue(0);
    o.ue(0);
    o.ue(240);
    for _ in 0..120 {
        o.ue(u32::MAX >> 1); // 31 zeros, a one, 31 zeros
        o.ue(0); // a one
    }
    o.ue(1);
    o.u(0, 1);
    o.ue(39);
    o.ue(29);
    o.u(0b1_100, 4);
    // The bytes as they are, without the ones that keep start codes out.
    let whole = unit(&[&[0x67], &o.finish()[..]].concat());
    assert!(info(&whole).is_some());
    assert_eq!(in_order(&whole), None);
    examine(&[&[255], &whole[..]].concat());
}

/// Bytes after the limit are not read. The size before it counts, and the SPS stays as it is.
#[test]
fn a_long_sps_is_read_up_to_the_limit() {
    let sps = hex(NO_VUI);
    for (space, changed) in [(LONGEST - sps.len(), true), (LONGEST - sps.len() + 1, false)] {
        // Junk after the end of the SPS: a reader that takes all of it would find another end.
        let au = unit(&[&sps[..], &vec![0xAA; space]].concat());
        assert_eq!(info(&au).map(|i| (i.width, i.height)), Some((1920, 1080)));
        assert_eq!(in_order(&au).is_some(), changed, "{space}");
    }
}

/// The last value of this VUI goes over the end of the data. It was right by chance, with the
/// zeros of the last byte, and not after a change before it. (Found by the fuzz target.)
#[test]
fn a_statement_that_goes_over_the_end_is_damaged() {
    let sps = hex("0700bdbdee07bd81818181818181000e20");
    let read = Sps::parse(&sps).unwrap();
    assert!(read.broken_vui);
    assert_eq!((read.info.width, read.info.height, read.info.reorder), (976, 16, None));
    let c = ColourDescription { full_range: false, primaries: 1, transfer: 1, matrix: 1 };
    assert!(matches!(with_colours(&sps, c), Cow::Borrowed(_)));
    examine(&[&[61, 0, 0, 1], &sps[..], &[0, 0, 1, 0x65, 0x88]].concat());
}
