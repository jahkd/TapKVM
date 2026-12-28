//! The start of an H.264 stream, read from its sequence parameter set (SPS):
//! the size of the picture, the profile and the colours. The decoders need it
//! before the first picture (decoder.rs). The bytes come from the network, so
//! each read is checked and a wrong one gives `None`.

use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colours {
    /// BT.709, else BT.601.
    pub bt709: bool,
    /// 0 to 255, else 16 to 235.
    pub full: bool,
}

/// An SPS is short: the bytes after this many are not read.
const LONGEST: usize = 1024;

/// What the SPS says about the pictures after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sps {
    pub w: u32,
    pub h: u32,
    /// 4:2:0 with 8 bits, in the Baseline, Main or High profile: what video hardware plays.
    pub common: bool,
    pub colours: Colours,
}

/// The first SPS in an access unit (Annex B), when it is there and correct.
pub fn find(unit: &[u8]) -> Option<Sps> {
    parse(&mut Bits::new(&unit[place(unit)?])).map(|(sps, ..)| sps)
}

/// Where the bytes of the first SPS are, after its first byte.
fn place(unit: &[u8]) -> Option<Range<usize>> {
    let start = |w: &[u8]| w[..3] == [0, 0, 1] && w[3] & 0x1f == 7;
    let at = unit.windows(4).position(start)? + 4;
    let len = unit[at..].windows(3).position(|w| w == [0, 0, 1]).unwrap_or(unit.len() - at);
    // The zeros at the end belong to the next start code.
    let end = at + unit[at..at + len].iter().rposition(|b| *b != 0)? + 1;
    Some(at..end)
}

/// The access unit with an SPS that says: no picture is out of order. A box never sends
/// pictures out of order (no B-frames), but not each encoder says so. A decoder then keeps
/// pictures back to be safe. `None`: the SPS says it already, or it is not correct.
pub fn in_order(unit: &[u8]) -> Option<Vec<u8>> {
    let at = place(unit)?;
    let mut b = Bits::new(&unit[at.clone()]);
    let (_, refs) = parse(&mut b)?;
    let vui = b.vui;
    let mut out = Writer::default();
    b.at = vui;
    if b.bit()? {
        let flag = limits(&mut b, vui)?;
        out.copy(&b, flag);
    } else {
        out.copy(&b, vui);
        out.bits(1, 1); // the optional part is there,
        out.bits(0, 8); // with nothing but the last part
    }
    out.bits(1, 1);
    out.bits(1, 1);
    // The values that count when nothing is said, then: 0 pictures out of order.
    for v in [2, 1, 16, 16, 0, refs] {
        out.ue(v);
    }
    out.bits(1, 1);
    let nal = out.nal();
    (nal.len() <= LONGEST).then(|| [&unit[..at.start], &nal, &unit[at.end..]].concat())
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

/// What is true for each input, for the fuzz target (fuzz/fuzz_targets/sps.rs) and the tests:
/// the SPS that says "in order" describes the same pictures, and is not changed again. The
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
    let before = find(&unit);
    if let Some(s) = before {
        assert!((16..=16384).contains(&s.w) && (16..=16384).contains(&s.h), "{s:?}");
    }
    if let Some(after) = in_order(&unit) {
        assert!(before.is_some());
        assert_eq!(find(&after), before, "the same picture");
        assert_eq!(in_order(&after), None, "it is there now");
    }
}

/// The new bits of an SPS.
#[derive(Default)]
struct Writer {
    data: Vec<u8>,
    len: usize,
}

impl Writer {
    fn bits(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            if self.len.is_multiple_of(8) {
                self.data.push(0);
            }
            self.data[self.len / 8] |= ((v >> i & 1) as u8) << (7 - self.len % 8);
            self.len += 1;
        }
    }

    fn ue(&mut self, v: u32) {
        let n = (v + 1).ilog2();
        self.bits(0, n);
        self.bits(v + 1, n + 1);
    }

    /// The first `n` bits of `b`.
    fn copy(&mut self, b: &Bits, n: usize) {
        for i in 0..n {
            self.bits(u32::from(b.data[i / 8] >> (7 - i % 8) & 1), 1);
        }
    }

    /// The bytes, with a 3 where they look like a start code.
    fn nal(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() + 4);
        let mut zeros = 0;
        for b in self.data {
            if zeros == 2 && b <= 3 {
                out.push(3);
                zeros = 0;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            out.push(b);
        }
        out
    }
}

/// The bits of the SPS, without the bytes that keep start codes out of it.
struct Bits {
    data: Vec<u8>,
    at: usize,
    /// Where the optional part at the end starts (VUI).
    vui: usize,
}

impl Bits {
    fn new(nal: &[u8]) -> Self {
        let mut data = Vec::with_capacity(nal.len().min(LONGEST));
        let mut zeros = 0;
        for &b in nal.iter().take(LONGEST) {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            data.push(b);
        }
        Self { data, at: 0, vui: 0 }
    }

    fn bit(&mut self) -> Option<bool> {
        let b = *self.data.get(self.at / 8)? >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(b == 1)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| Some(v << 1 | u32::from(self.bit()?)))
    }

    /// An Exp-Golomb number, ue(v).
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    /// se(v)
    fn se(&mut self) -> Option<i32> {
        let v = self.ue()?;
        let half = i32::try_from(v.div_ceil(2)).ok()?;
        Some(if v % 2 == 1 { half } else { -half })
    }
}

/// The SPS after its first byte (ITU-T H.264, 7.3.2.1.1), and the number of its
/// reference pictures.
fn parse(b: &mut Bits) -> Option<(Sps, u32)> {
    let profile = b.bits(8)?;
    b.bits(16)?; // the constraint flags and the level
    b.ue()?; // the number of the SPS
    let (mut chroma, mut depth) = (1, 0);
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        chroma = b.ue()?;
        if chroma == 3 {
            b.bit()?;
        }
        depth = b.ue()?.max(b.ue()?);
        b.bit()?;
        if b.bit()? {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.bit()? {
                    scaling_list(b, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    b.ue()?; // the bits of the frame number
    match b.ue()? {
        0 => drop(b.ue()?),
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            let n = b.ue()?;
            for _ in 0..(n <= 255).then_some(n)? {
                b.se()?;
            }
        }
        2 => {}
        _ => return None,
    }
    let refs = b.ue()?;
    b.bit()?;
    // In blocks of 16 pixels. The limit keeps each sum below in 32 bits.
    let blocks = |n: u32| (n < 1024).then(|| (n + 1) * 16);
    let w = blocks(b.ue()?)?;
    let mut h = blocks(b.ue()?)?;
    let frames = b.bit()?;
    if !frames {
        h *= 2;
        b.bit()?;
    }
    b.bit()?;
    let (mut cut_w, mut cut_h) = (0, 0);
    if b.bit()? {
        let (l, r, t, d) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        let x = if chroma == 1 || chroma == 2 { 2 } else { 1 };
        let y = if chroma == 1 { 2 } else { 1 } * if frames { 1 } else { 2 };
        cut_w = l.checked_add(r)?.checked_mul(x)?;
        cut_h = t.checked_add(d)?.checked_mul(y)?;
    }
    let (w, h) = (w.checked_sub(cut_w)?, h.checked_sub(cut_h)?);
    if w < 16 || !(16..=16384).contains(&h) {
        return None;
    }
    if refs > 16 {
        return None;
    }
    b.vui = b.at;
    // A wrong end is no reason to refuse the size.
    let colours = colours(b).unwrap_or_default();
    let common = chroma == 1 && depth == 0 && matches!(profile, 66 | 77 | 100);
    Some((Sps { w, h, common, colours }, refs))
}

fn scaling_list(b: &mut Bits, size: u32) -> Option<()> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            next = (last.wrapping_add(b.se()?)) & 0xff;
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// The colours in the optional part at the end (VUI, E.1.1).
fn colours(b: &mut Bits) -> Option<Colours> {
    if !b.bit()? {
        return None;
    }
    if b.bit()? && b.bits(8)? == 255 {
        b.bits(32)?;
    }
    if b.bit()? {
        b.bit()?;
    }
    if !b.bit()? {
        return None;
    }
    b.bits(3)?;
    let full = b.bit()?;
    // The matrix is the last of three numbers. 1 is BT.709.
    let bt709 = b.bit()? && b.bits(24)? & 0xff == 1;
    Some(Colours { bt709, full })
}

/// Read the optional part from `vui` to its last part, the limits of the stream, and give the
/// place of that. `None`: it says already that no picture is out of order.
fn limits(b: &mut Bits, vui: usize) -> Option<usize> {
    b.at = vui;
    colours(b);
    // From the place of the chroma samples on.
    if b.bit()? {
        b.ue()?;
        b.ue()?;
    }
    if b.bit()? {
        b.bits(32)?;
        b.bits(32)?;
        b.bit()?;
    }
    let mut buffers = false;
    for _ in 0..2 {
        if b.bit()? {
            buffers = true;
            let n = b.ue()?;
            b.bits(8)?;
            for _ in 0..=(n < 32).then_some(n)? {
                b.ue()?;
                b.ue()?;
                b.bit()?;
            }
            b.bits(20)?;
        }
    }
    if buffers {
        b.bit()?;
    }
    b.bit()?;
    let flag = b.at;
    if b.bit()? {
        b.bit()?;
        for _ in 0..4 {
            b.ue()?;
        }
        if b.ue()? == 0 {
            return None;
        }
    }
    Some(flag)
}

#[cfg(test)]
#[path = "sps_tests.rs"]
pub(crate) mod tests;
