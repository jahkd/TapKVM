//! H.264 sequence parameter sets (SPS), for the decoders of the viewers.
//!
//! The stream has no B-frames, so each picture is complete when its access unit
//! is. Some encoders do not say so in the SPS, and a decoder then keeps pictures
//! back to sort them. Some do not name their colours either. The functions here read
//! what an SPS says, and write the missing statements: the viewers the one about the
//! order (desktop client and Android app), and the server the one about the colours.
//! The input comes from the network: each read is checked, and a parameter set that
//! does not parse is passed on as it is.

use crate::yuv::Colours;
use std::borrow::Cow;

/// An SPS is short: the bytes after this many are not read, and a longer one is not changed.
const LONGEST: usize = 1024;

/// What the SPS of a stream says about its pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// The visible size.
    pub width: u32,
    pub height: u32,
    pub profile: u8,
    /// Ten times the level (42 = level 4.2).
    pub level: u8,
    /// How many pictures a decoder must keep back to sort them. `None`: not stated.
    pub reorder: Option<u32>,
    pub colours: Colours,
    /// 4:2:0 with 8 bits, in the Baseline, Main or High profile: what video hardware plays.
    pub common: bool,
}

impl Info {
    /// Can a decoder that is open for `other` go on?
    pub fn same_picture(&self, other: &Info) -> bool {
        (self.width, self.height, self.common, self.colours) == (other.width, other.height, other.common, other.colours)
    }
}

/// The colours as an SPS names them, with the numbers of H.264, annex E. [`Colours`] is what
/// a viewer needs of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourDescription {
    /// Black is 0 and white is 255, in place of 16 and 235.
    pub full_range: bool,
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

/// Which decoder reads the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A decoder that follows the SPS: graphics hardware.
    Standard,
    /// OpenH264. It keeps each picture of a Main or High stream with picture order
    /// type 0 back by one frame. To get the picture at once, a caller flushes it,
    /// and each flush loses one of its picture buffers (OpenH264 2.6, one thread):
    /// after some frames it fails until the next keyframe. AMD's encoder makes
    /// such streams. OpenH264 does not sort pictures of the scalable baseline
    /// profile (83), which has the same SPS fields as High.
    OpenH264,
}

/// The sizes of a picture that can be right.
const SMALLEST: u32 = 16;
const LARGEST: u32 = 16384;

const BASELINE: u8 = 66;
const MAIN: u8 = 77;
const HIGH: u8 = 100;
const SCALABLE_BASELINE: u8 = 83;

/// The NAL units of an Annex-B access unit, without start codes, as ranges.
pub fn nals(au: &[u8]) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    // Index of the first byte after the next start code at or after `from`.
    let next = move |from: usize| au.get(from..)?.windows(3).position(|w| w == [0, 0, 1]).map(|i| from + i + 3);
    let mut at = next(0);
    std::iter::from_fn(move || {
        let start = at?;
        at = next(start);
        let mut end = at.map_or(au.len(), |n| n - 3);
        while end > start && au[end - 1] == 0 {
            end -= 1; // zero bytes before the next start code
        }
        Some(start..end)
    })
}

fn sps_ranges(au: &[u8]) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    // The parameter sets come before the first slice: a large picture is not searched to its end.
    nals(au)
        .take_while(|r| !matches!(au.get(r.start).map(|b| b & 31), Some(1..=5)))
        .filter(|r| au.get(r.start).is_some_and(|b| b & 31 == 7))
}

/// What the first readable SPS in this access unit says.
pub fn info(au: &[u8]) -> Option<Info> {
    sps_ranges(au).find_map(|r| Some(Sps::parse(&unescape(&au[r]))?.info))
}

/// The colours that the first readable SPS in this access unit names. `None`: it names none.
pub fn described(au: &[u8]) -> Option<ColourDescription> {
    sps_ranges(au).find_map(|r| Sps::parse(&unescape(&au[r])))?.described
}

/// The access unit with an SPS that makes `reader` give each picture at once.
/// An SPS that asks for sorting is not changed.
pub fn low_delay(au: &[u8], reader: Reader) -> Cow<'_, [u8]> {
    let mut out: Option<Vec<u8>> = None;
    let mut copied = 0;
    for r in sps_ranges(au) {
        if r.len() > LONGEST {
            continue; // its end was not read
        }
        let raw = unescape(&au[r.clone()]);
        let new = Sps::parse(&raw).and_then(|s| s.low_delay(&raw, reader)).map(|new| escape(&new));
        // Zeros that no encoder leaves in an SPS can make it longer than what is read of it.
        let Some(new) = new.filter(|new| new.len() <= LONGEST) else { continue };
        let out = out.get_or_insert_with(|| Vec::with_capacity(au.len() + 32));
        out.extend_from_slice(&au[copied..r.start]);
        out.extend(new);
        copied = r.end;
    }
    match out {
        Some(mut o) => {
            o.extend_from_slice(&au[copied..]);
            Cow::Owned(o)
        }
        None => Cow::Borrowed(au),
    }
}

/// The SPS `nal` (without start code) with the name of its colours. What the encoder says
/// stays: its colours, or only its range. A damaged SPS and another unit stay as they are.
pub fn with_colours(nal: &[u8], c: ColourDescription) -> Cow<'_, [u8]> {
    if nal.len() > LONGEST || nal.first().is_none_or(|b| b & 31 != 7) {
        return Cow::Borrowed(nal);
    }
    let raw = unescape(nal);
    let new = Sps::parse(&raw).and_then(|s| s.with_colours(&raw, c)).map(|new| escape(&new));
    new.filter(|new| new.len() <= LONGEST).map_or(Cow::Borrowed(nal), Cow::Owned)
}

/// Removes the emulation prevention bytes (00 00 03 → 00 00) from the part that is read.
fn unescape(nal: &[u8]) -> Vec<u8> {
    let nal = &nal[..nal.len().min(LONGEST)];
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn escape(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 4);
    let mut zeros = 0;
    for &b in raw {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<bool> {
        let b = self.data.get(self.pos / 8)? >> (7 - self.pos % 8) & 1;
        self.pos += 1;
        Some(b == 1)
    }
    fn u(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| Some(v << 1 | self.bit()? as u32))
    }
    /// An unsigned Exp-Golomb number.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.u(zeros)?)
    }
    fn se(&mut self) -> Option<i32> {
        let v = self.ue()?;
        let half = i32::try_from(v.div_ceil(2)).ok()?;
        Some(if v % 2 == 1 { half } else { -half })
    }
}

/// Writes bits after a copy of the first `upto` bits of `from`.
struct Writer(Vec<bool>);

impl Writer {
    fn copy(&mut self, from: &[u8], bits: std::ops::Range<usize>) {
        let mut b = Bits { data: from, pos: bits.start };
        self.0.extend((bits).map_while(|_| b.bit()));
    }
    fn u(&mut self, v: u32, n: u32) {
        self.0.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    }
    fn ue(&mut self, v: u32) {
        let n = (v + 1).ilog2();
        self.u(0, n);
        self.u(v + 1, n + 1);
    }
    /// The stop bit, and the bytes.
    fn finish(mut self) -> Vec<u8> {
        self.0.push(true);
        self.0.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, &x)| b | (x as u8) << (7 - i))).collect()
    }
}

/// The place of a flag that is 0.
#[derive(Clone, Copy)]
enum Unnamed {
    /// `video_signal_type_present_flag`
    Signal(usize),
    /// `colour_description_present_flag`: the range is there.
    Description(usize),
}

/// The parts of an SPS that this file uses, with bit positions in the unescaped NAL unit.
struct Sps {
    info: Info,
    refs: u32,
    /// After `seq_parameter_set_id`.
    after_id: usize,
    /// At `vui_parameters_present_flag`.
    vui: usize,
    /// The flag that says that the colours are not named, if there is a VUI and they are not.
    unnamed: Option<Unnamed>,
    described: Option<ColourDescription>,
    /// At `bitstream_restriction_flag`, if there is a VUI.
    restriction: Option<usize>,
    /// The VUI is damaged. The size before it counts all the same.
    broken_vui: bool,
}

impl Sps {
    fn parse(nal: &[u8]) -> Option<Self> {
        let mut b = Bits { data: nal, pos: 8 };
        let profile = b.u(8)? as u8;
        b.u(8)?;
        let level = b.u(8)? as u8;
        b.ue()?;
        let after_id = b.pos;
        let (mut chroma, mut depth) = (1, 0);
        if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
            chroma = b.ue()?;
            if chroma == 3 {
                b.bit()?;
            }
            depth = b.ue()?.max(b.ue()?);
            b.bit()?;
            if b.bit()? {
                for i in 0..if chroma == 3 { 12 } else { 8 } {
                    if b.bit()? {
                        let (mut last, mut next) = (8i32, 8i32);
                        for _ in 0..if i < 6 { 16 } else { 64 } {
                            if next != 0 {
                                next = last.wrapping_add(b.se()?) & 0xff;
                            }
                            last = if next == 0 { last } else { next };
                        }
                    }
                }
            }
        }
        b.ue()?;
        match b.ue()? {
            0 => {
                b.ue()?;
            }
            1 => {
                b.bit()?;
                b.se()?;
                b.se()?;
                for _ in 0..b.ue().filter(|n| *n < 256)? {
                    b.se()?;
                }
            }
            2 => {}
            _ => return None,
        }
        let refs = b.ue().filter(|n| *n <= 16)?;
        b.bit()?;
        // 1024 macroblocks are 16384 pixels: more than each decoder takes.
        let (mbs_w, units_h) = (b.ue().filter(|n| *n < 1024)? + 1, b.ue().filter(|n| *n < 1024)? + 1);
        let progressive = b.bit()?;
        if !progressive {
            b.bit()?;
        }
        b.bit()?;
        let (coded_w, coded_h) = (mbs_w * 16, units_h * 16 * if progressive { 1 } else { 2 });
        let (mut width, mut height) = (coded_w, coded_h);
        if b.bit()? {
            let (l, r, t, bot) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
            let (ux, uy) = match chroma {
                1 => (2, 2),
                2 => (2, 1),
                _ => (1, 1),
            };
            let uy = uy * if progressive { 1 } else { 2 };
            width = coded_w.checked_sub(l.checked_add(r)?.checked_mul(ux)?)?;
            height = coded_h.checked_sub(t.checked_add(bot)?.checked_mul(uy)?)?;
        }
        if width < SMALLEST || !(SMALLEST..=LARGEST).contains(&height) {
            return None;
        }
        let vui = b.pos;
        let common = chroma == 1 && depth == 0 && matches!(profile, BASELINE | MAIN | HIGH);
        let info = Info { width, height, profile, level, reorder: None, colours: Colours::default(), common };
        let mut s = Self { info, refs, after_id, vui, unnamed: None, described: None, restriction: None, broken_vui: false };
        if b.bit()? {
            // A value that goes over the stop bit is also damage: it depends on the zeros behind it.
            if s.read_vui(&mut b).is_none() || b.pos > stop_bit(nal)? {
                (s.broken_vui, s.info.reorder) = (true, None);
            }
        }
        Some(s)
    }

    /// The colours, the place of the statement about sorting, and what it says. `None`: damaged.
    fn read_vui(&mut self, b: &mut Bits) -> Option<()> {
        self.read_colours(b)?;
        self.restriction = Some(skip_to_restriction(b)?);
        if b.bit()? {
            b.bit()?;
            for _ in 0..4 {
                b.ue()?;
            }
            let reorder = b.ue()?;
            b.ue()?;
            self.info.reorder = Some(reorder);
        }
        Some(())
    }

    /// The start of a VUI, up to the colours.
    fn read_colours(&mut self, b: &mut Bits) -> Option<()> {
        if b.bit()? && b.u(8)? == 255 {
            b.u(32)?;
        }
        if b.bit()? {
            b.bit()?;
        }
        self.unnamed = Some(Unnamed::Signal(b.pos));
        if !b.bit()? {
            return Some(());
        }
        b.u(3)?;
        let full_range = b.bit()?;
        self.info.colours.full = full_range;
        self.unnamed = Some(Unnamed::Description(b.pos));
        if !b.bit()? {
            return Some(());
        }
        let [_, primaries, transfer, matrix] = b.u(24)?.to_be_bytes();
        self.unnamed = None;
        self.described = Some(ColourDescription { full_range, primaries, transfer, matrix });
        self.info.colours.bt709 = matrix == 1;
        Some(())
    }

    /// The new NAL unit (not escaped), or `None` if `nal` must stay.
    fn with_colours(&self, nal: &[u8], c: ColourDescription) -> Option<Vec<u8>> {
        // The signal is there: a format that is not specified (5), the range, colours follow.
        let signal = 0b11_0101 | u32::from(c.full_range) << 1;
        let description = u32::from_be_bytes([0, c.primaries, c.transfer, c.matrix]);
        let stop = stop_bit(nal)?;
        let mut w = Writer(Vec::with_capacity(nal.len() * 8 + 48));
        let rest = match (self.restriction, self.unnamed) {
            _ if self.broken_vui => return None,
            (None, _) => {
                w.copy(nal, 0..self.vui);
                w.u(0b100, 3); // a VUI, without the shape of a pixel and the overscan
                w.u(signal, 6);
                w.u(description, 24);
                w.u(0, 6); // and without its other parts
                self.vui + 1
            }
            (_, Some(Unnamed::Signal(at))) => {
                w.copy(nal, 0..at);
                w.u(signal, 6);
                w.u(description, 24);
                at + 1
            }
            (_, Some(Unnamed::Description(at))) => {
                w.copy(nal, 0..at);
                w.u(1, 1);
                w.u(description, 24);
                at + 1
            }
            (_, None) => return None,
        };
        w.copy(nal, rest..stop);
        Some(w.finish())
    }

    /// The new NAL unit (not escaped), or `None` if `nal` is right as it is.
    fn low_delay(&self, nal: &[u8], reader: Reader) -> Option<Vec<u8>> {
        if self.broken_vui || self.info.reorder.is_some_and(|n| n > 0) {
            return None;
        }
        let for_openh264 = reader == Reader::OpenH264 && matches!(self.info.profile, MAIN | HIGH);
        // OpenH264 does not read the statement about sorting.
        if !for_openh264 && (reader == Reader::OpenH264 || self.info.reorder.is_some()) {
            return None;
        }
        let mut w = Writer(Vec::with_capacity(nal.len() * 8 + 64));
        let mut from = 0;
        if for_openh264 {
            w.copy(nal, 0..8);
            w.u(SCALABLE_BASELINE as u32, 8);
            from = 16;
            if self.info.profile == MAIN {
                // The fields that a Main SPS does not have: 4:2:0, 8 bits, no scaling lists.
                w.copy(nal, from..self.after_id);
                w.ue(1);
                w.ue(0);
                w.ue(0);
                w.u(0, 2);
                from = self.after_id;
            }
        }
        if self.info.reorder.is_some() {
            w.copy(nal, from..stop_bit(nal)?);
            return Some(w.finish());
        }
        match self.restriction {
            Some(at) => w.copy(nal, from..at),
            None => {
                w.copy(nal, from..self.vui);
                w.u(1, 1);
                w.u(0, 8); // a VUI with none of its other parts
            }
        }
        w.u(0b11, 2); // the restriction, and motion vectors over the edges of the picture
        w.ue(0);
        w.ue(0);
        w.ue(15);
        w.ue(15);
        w.ue(0); // no sorting
        w.ue(self.refs.max(1));
        Some(w.finish())
    }
}

/// The place of the last bit that is 1: the end of the data.
fn stop_bit(nal: &[u8]) -> Option<usize> {
    let last = nal.iter().rposition(|b| *b != 0)?;
    Some(last * 8 + 7 - nal[last].trailing_zeros() as usize)
}

/// Reads a VUI from the place of the chroma samples up to its `bitstream_restriction_flag`.
/// Gives the position of that flag.
fn skip_to_restriction(b: &mut Bits) -> Option<usize> {
    if b.bit()? {
        b.ue()?;
        b.ue()?;
    }
    if b.bit()? {
        b.u(32)?;
        b.u(32)?;
        b.bit()?;
    }
    let mut hrd = false;
    for _ in 0..2 {
        if b.bit()? {
            hrd = true;
            let n = b.ue().filter(|n| *n < 32)? + 1;
            b.u(8)?;
            for _ in 0..n {
                b.ue()?;
                b.ue()?;
                b.bit()?;
            }
            b.u(20)?;
        }
    }
    if hrd {
        b.bit()?;
    }
    b.bit()?;
    Some(b.pos)
}

/// The SPS of the encoders that a box uses, made with GStreamer 1.28 from a test picture:
/// nvh264enc, the same with the High profile, vah264enc, x264enc, and x264enc with 640x480.
#[cfg(any(fuzzing, test))]
pub const SEEDS: [&str; 5] = [
    "6742c02895900780227e5c05a808080a000007d00001d4c108",
    "67640032ac2b200f004bd80b5010101400000fa00003a98210",
    "27640028ac56c0780227e5ffc000400044000003000400000300f27c221192",
    "67640028acb403c0113f2e02d40404050000030001000003003c8f1832a0",
    "6764001eacb201407b602d418181a940000003004000000f23c58b92",
];

/// What is true for each input, for the fuzz target (fuzz/fuzz_targets/h264_parameter_sets.rs)
/// and the tests: the changed SPS describes the same pictures, and is not changed again. The
/// first byte takes one of [`SEEDS`], with changes at the places that the other bytes say, or
/// the other bytes are the access unit.
#[cfg(any(fuzzing, test))]
pub fn examine(data: &[u8]) {
    let Some((&pick, rest)) = data.split_first() else { return };
    let unit = match SEEDS.get(pick as usize) {
        None => rest.to_vec(),
        Some(seed) => {
            let mut sps: Vec<u8> = (0..seed.len() / 2).filter_map(|i| u8::from_str_radix(&seed[i * 2..][..2], 16).ok()).collect();
            for change in rest.as_chunks::<2>().0 {
                // The first byte stays: it says that this is an SPS.
                let at = 1 + change[0] as usize % (sps.len() - 1);
                sps[at] = change[1];
            }
            [&[0, 0, 0, 1], &sps[..], &[0, 0, 0, 1, 0x65, 0x88]].concat()
        }
    };
    for r in nals(&unit) {
        assert!(r.start <= r.end && r.end <= unit.len());
    }
    let before = info(&unit);
    if let Some(s) = before {
        assert!((SMALLEST..=LARGEST).contains(&s.width) && (SMALLEST..=LARGEST).contains(&s.height), "{s:?}");
    }
    for sps in sps_ranges(&unit).map(|r| &unit[r]) {
        for c in [
            ColourDescription { full_range: false, primaries: 1, transfer: 1, matrix: 1 },
            ColourDescription { full_range: true, primaries: 1, transfer: 13, matrix: 6 },
        ] {
            let Cow::Owned(new) = with_colours(sps, c) else { continue };
            let read = |sps: &[u8]| Sps::parse(&unescape(sps)).expect("only a correct SPS is changed, to a correct one");
            let (a, b) = (read(sps), read(&new));
            assert_eq!(a.described, None, "an encoder that names its colours is right");
            let full = if matches!(a.unnamed, Some(Unnamed::Description(_))) { a.info.colours.full } else { c.full_range };
            assert_eq!(b.info, Info { colours: Colours { bt709: c.matrix == 1, full }, ..a.info }, "only the colours change");
            assert_eq!(b.described, Some(ColourDescription { full_range: full, ..c }));
            assert!(matches!(with_colours(&new, c), Cow::Borrowed(_)), "they are there now");
        }
    }
    for reader in [Reader::Standard, Reader::OpenH264] {
        let Cow::Owned(new) = low_delay(&unit, reader) else { continue };
        let (Some(a), Some(b)) = (before, info(&new)) else { panic!("only a correct SPS is changed, to a correct one") };
        assert_eq!((a.width, a.height, a.level, a.colours), (b.width, b.height, b.level, b.colours), "the same picture");
        assert!(matches!(low_delay(&new, reader), Cow::Borrowed(_)), "it is right now");
        if reader == Reader::Standard {
            assert_eq!((a.profile, a.common), (b.profile, b.common));
        }
    }
}

#[cfg(test)]
#[path = "h264_tests.rs"]
mod tests;
