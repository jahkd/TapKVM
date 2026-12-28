//! H.264 sequence parameter sets (SPS), for the decoders of the viewers.
//!
//! The stream has no B-frames, so each picture is complete when its access unit
//! is. Some encoders do not say so in the SPS, and a decoder then keeps pictures
//! back to sort them. Some do not name the colours either. The functions here read
//! the picture size and write the missing statements. The input comes from the network: each read is checked, and
//! a parameter set that does not parse is passed on as it is.

use std::borrow::Cow;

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
    /// Black is 0 and white is 255, in place of 16 and 235.
    pub full_range: bool,
}

/// How the values of the pictures become colours. The numbers are those of H.264, annex E.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colours {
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
pub fn colours(au: &[u8]) -> Option<Colours> {
    sps_ranges(au).find_map(|r| Sps::parse(&unescape(&au[r])))?.colours
}

/// The access unit with an SPS that names these colours. An SPS that names its own is not changed.
pub fn with_colours(au: &[u8], c: Colours) -> Cow<'_, [u8]> {
    change(au, |sps, raw| sps.with_colours(raw, c))
}

/// The access unit with an SPS that makes `reader` give each picture at once.
/// An SPS that asks for sorting is not changed.
pub fn low_delay(au: &[u8], reader: Reader) -> Cow<'_, [u8]> {
    change(au, |sps, raw| sps.low_delay(raw, reader))
}

/// Puts what `new` makes of each SPS (without its escape bytes) in its place. `None`: it stays.
fn change(au: &[u8], new: impl Fn(&Sps, &[u8]) -> Option<Vec<u8>>) -> Cow<'_, [u8]> {
    let mut out: Option<Vec<u8>> = None;
    let mut copied = 0;
    for r in sps_ranges(au) {
        let raw = unescape(&au[r.clone()]);
        let Some(new) = Sps::parse(&raw).and_then(|s| new(&s, &raw)) else { continue };
        let out = out.get_or_insert_with(|| Vec::with_capacity(au.len() + 32));
        out.extend_from_slice(&au[copied..r.start]);
        out.extend(escape(&new));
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

/// Removes the emulation prevention bytes (00 00 03 → 00 00).
fn unescape(nal: &[u8]) -> Vec<u8> {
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
    /// An unsigned Exp-Golomb number, below 2^31.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 30 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.u(zeros)?)
    }
    fn se(&mut self) -> Option<i32> {
        let v = self.ue()? as i32;
        Some(if v % 2 == 1 { v / 2 + 1 } else { -(v / 2) })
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

/// The parts of an SPS that this file uses, with bit positions in the unescaped NAL unit.
struct Sps {
    info: Info,
    refs: u32,
    /// After `seq_parameter_set_id`.
    after_id: usize,
    /// At `vui_parameters_present_flag`.
    vui: usize,
    /// At `bitstream_restriction_flag`, if there is a VUI.
    restriction: Option<usize>,
    /// `video_signal_type_present_flag` with what belongs to it, if there is a VUI.
    signal: Option<std::ops::Range<usize>>,
    colours: Option<Colours>,
}

impl Sps {
    fn parse(nal: &[u8]) -> Option<Self> {
        let mut b = Bits { data: nal, pos: 8 };
        let profile = b.u(8)? as u8;
        b.u(8)?;
        let level = b.u(8)? as u8;
        b.ue()?;
        let after_id = b.pos;
        let mut chroma = 1;
        if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
            chroma = b.ue()?;
            if chroma == 3 {
                b.bit()?;
            }
            b.ue()?;
            b.ue()?;
            b.bit()?;
            if b.bit()? {
                for i in 0..if chroma == 3 { 12 } else { 8 } {
                    if b.bit()? {
                        let (mut last, mut next) = (8i32, 8i32);
                        for _ in 0..if i < 6 { 16 } else { 64 } {
                            if next != 0 {
                                next = (last + b.se()?).rem_euclid(256);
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
            width = coded_w.checked_sub(l.checked_add(r)?.checked_mul(ux)?).filter(|w| *w > 0)?;
            height = coded_h.checked_sub(t.checked_add(bot)?.checked_mul(uy)?).filter(|h| *h > 0)?;
        }
        let vui = b.pos;
        let info = Info { width, height, profile, level, reorder: None, full_range: false };
        let mut s = Self { info, refs, after_id, vui, restriction: None, signal: None, colours: None };
        if b.bit()? {
            s.read_vui(&mut b)?;
            if b.bit()? {
                b.bit()?;
                for _ in 0..4 {
                    b.ue()?;
                }
                s.info.reorder = Some(b.ue()?);
                b.ue()?;
            }
        }
        Some(s)
    }

    /// Reads a VUI up to its `bitstream_restriction_flag`.
    fn read_vui(&mut self, b: &mut Bits) -> Option<()> {
        if b.bit()? && b.u(8)? == 255 {
            b.u(32)?;
        }
        if b.bit()? {
            b.bit()?;
        }
        let from = b.pos;
        if b.bit()? {
            b.u(3)?;
            self.info.full_range = b.bit()?;
            if b.bit()? {
                let [_, primaries, transfer, matrix] = b.u(24)?.to_be_bytes();
                self.colours = Some(Colours { full_range: self.info.full_range, primaries, transfer, matrix });
            }
        }
        self.signal = Some(from..b.pos);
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
        self.restriction = Some(b.pos);
        Some(())
    }

    /// The new NAL unit (not escaped), or `None` if `nal` names its colours.
    fn with_colours(&self, nal: &[u8], c: Colours) -> Option<Vec<u8>> {
        if self.colours.is_some() {
            return None;
        }
        let mut w = Writer(Vec::with_capacity(nal.len() * 8 + 64));
        match &self.signal {
            Some(at) => w.copy(nal, 0..at.start),
            None => {
                w.copy(nal, 0..self.vui);
                w.u(0b100, 3); // a VUI without an aspect ratio and overscan
            }
        }
        w.u(1, 1);
        w.u(5, 3); // the video format is not stated
        w.u(c.full_range.into(), 1);
        w.u(1, 1);
        for v in [c.primaries, c.transfer, c.matrix] {
            w.u(v.into(), 8);
        }
        match &self.signal {
            Some(at) => w.copy(nal, at.end..stop_bit(nal)?),
            None => w.u(0, 6), // none of the other parts
        }
        Some(w.finish())
    }

    /// The new NAL unit (not escaped), or `None` if `nal` is right as it is.
    fn low_delay(&self, nal: &[u8], reader: Reader) -> Option<Vec<u8>> {
        if self.info.reorder.is_some_and(|n| n > 0) {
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

/// Where the content of a NAL unit ends.
fn stop_bit(nal: &[u8]) -> Option<usize> {
    let last = nal.iter().rposition(|b| *b != 0)?;
    Some(last * 8 + 7 - nal[last].trailing_zeros() as usize)
}

#[cfg(test)]
mod tests {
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
    fn said(reorder: Option<u32>, profile: u8, level: u8) -> Info {
        Info { width: 1920, height: 1080, profile, level, reorder, full_range: false }
    }

    #[test]
    fn the_size_and_the_sorting_are_read() {
        assert_eq!(info(&au(X264_HIGH)), Some(said(Some(0), 100, 40)));
        assert_eq!(info(&au(VA_AMD)), Some(said(Some(0), 100, 42)));
        assert_eq!(info(&au(NVENC)), Some(said(None, 66, 42)));
        assert_eq!(info(&au(OPENH264)), Some(said(Some(0), 66, 42)));
        assert_eq!(info(&au(NO_VUI)), Some(said(None, 100, 40)));
        assert_eq!(info(&[0, 0, 1, 0x65, 1, 2]), None);
        assert_eq!(info(&[]), None);
    }

    /// A stream that does not say "no sorting" held 4 pictures back in the graphics hardware.
    #[test]
    fn a_missing_statement_is_written_and_the_rest_stays() {
        for (sps, profile, level) in [(NVENC, 66, 42), (NO_VUI, 100, 40)] {
            let old = au(sps);
            let new = low_delay(&old, Reader::Standard);
            assert_eq!(info(&new), Some(said(Some(0), profile, level)), "{sps}");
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
            assert_eq!(info(&new), Some(said(Some(0), 83, level)), "{sps}");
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

    const FULL_SRGB: Colours = Colours { full_range: true, primaries: 1, transfer: 13, matrix: 6 };

    #[test]
    fn the_colours_are_read() {
        let bt709 = Colours { full_range: false, primaries: 1, transfer: 1, matrix: 1 };
        for (sps, want) in [(NVENC, Some(bt709)), (X264_HIGH, Some(bt709)), (VA_AMD, None), (OPENH264, None), (NO_VUI, None)] {
            assert_eq!(colours(&au(sps)), want, "{sps}");
        }
        assert_eq!(colours(&[0, 0, 1, 0x65, 1, 2]), None);
    }

    /// AMD's encoder and OpenH264 do not say which colours the picture has.
    #[test]
    fn missing_colours_are_written_and_the_rest_stays() {
        for c in [FULL_SRGB, Colours { full_range: false, ..FULL_SRGB }] {
            for sps in [VA_AMD, OPENH264, NO_VUI] {
                let old = au(sps);
                let new = with_colours(&old, c).into_owned();
                assert_eq!(colours(&new), Some(c), "{sps}");
                assert_eq!(info(&new), info(&old).map(|i| Info { full_range: c.full_range, ..i }), "{sps}");
                assert!(new.starts_with(&old[..10]) && new.ends_with(&old[10 + sps.len() / 2..]), "the other units are the same");
                assert!(matches!(with_colours(&new, c), Cow::Borrowed(_)), "right now");
                let small = low_delay(&new, Reader::OpenH264);
                assert_eq!(colours(&small), Some(c), "the change for low delay keeps them");
            }
            for sps in [NVENC, X264_HIGH] {
                assert!(matches!(with_colours(&au(sps), c), Cow::Borrowed(_)), "{sps}: it says its own colours");
            }
        }
    }

    /// The rest of the VUI after the colours is the same, bit for bit.
    #[test]
    fn the_time_and_the_limits_after_the_colours_stay() {
        for sps in [VA_AMD, OPENH264] {
            let raw = unescape(&hex(sps));
            let new = Sps::parse(&raw).unwrap().with_colours(&raw, FULL_SRGB).unwrap();
            let bits = |b: &[u8]| -> String { b.iter().map(|b| format!("{b:08b}")).collect::<String>().trim_end_matches('0').into() };
            let (a, b) = (Sps::parse(&raw).unwrap().signal.unwrap(), Sps::parse(&new).unwrap().signal.unwrap());
            assert_eq!(bits(&raw)[a.end..], bits(&new)[b.end..], "{sps}");
            assert_eq!(bits(&raw)[..a.start], bits(&new)[..b.start], "{sps}");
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
            assert_eq!(info(&au), Some(Info { full_range: full == 1, ..said(None, 100, 40) }));
            assert_eq!(info(&low_delay(&au, Reader::Standard)).map(|i| (i.full_range, i.reorder)), Some((full == 1, Some(0))));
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
                let named = with_colours(&b, FULL_SRGB);
                assert!(named.len() <= b.len() + 64);
                if let (Some(a), Some(n)) = (info(&b), info(&named)) {
                    assert_eq!((a.width, a.height, a.reorder), (n.width, n.height, n.reorder));
                    assert!(colours(&named).is_some());
                }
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
}
