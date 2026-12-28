//! Streaming H.264 Annex-B parser.
//!
//! The encoder subprocess writes a raw H.264 byte stream to stdout. Pipe reads
//! do not preserve buffer boundaries, so we split the stream into NAL units at
//! start codes and regroup them into **access units** (one encoded picture each)
//! using the rules from H.264 §7.4.1.2.3:
//!
//! * an AUD / SPS / PPS / SEI NAL after a picture's slices starts a new AU;
//! * a slice whose `first_mb_in_slice == 0` after slices starts a new AU.
//!
//! A NAL is only known to be complete when the *next* start code arrives, so
//! output lags input by at most one NAL (≈ one frame, 33 ms at 30 fps).

use tapkvm_proto::h264::{self, ColourDescription};

/// One complete access unit, re-emitted with 4-byte start codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnit {
    pub data: Vec<u8>,
    /// Contains an IDR slice (NAL type 5): a decoder can start here.
    pub keyframe: bool,
    /// Contains SPS + PPS.
    pub has_config: bool,
    /// The SPS NAL (without start code), if present.
    pub sps: Option<Vec<u8>>,
}

const START: [u8; 4] = [0, 0, 0, 1];

#[derive(Default)]
pub struct AnnexBParser {
    buf: Vec<u8>,
    /// Bytes already scanned for start codes (avoid O(n²) rescans).
    scanned: usize,
    cur: Vec<u8>,
    cur_has_vcl: bool,
    cur_idr: bool,
    cur_sps: Option<Vec<u8>>,
    cur_pps: bool,
    colours: Option<ColourDescription>,
}

impl AnnexBParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// `colours`: each SPS that does not name its colours gets these.
    pub fn naming(colours: Option<ColourDescription>) -> Self {
        Self { colours, ..Self::default() }
    }

    /// Feed bytes; returns every access unit completed by this input.
    pub fn push(&mut self, data: &[u8]) -> Vec<AccessUnit> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();

        // Find the first start code (anything before it is garbage).
        let Some((first, first_len)) = find_start(&self.buf, 0) else {
            // Keep at most 3 trailing bytes (a start code could be split).
            let keep = self.buf.len().min(3);
            self.buf.drain(..self.buf.len() - keep);
            self.scanned = 0;
            return out;
        };
        let mut nal_start = first + first_len;
        let mut search_from = nal_start.max(self.scanned);

        while let Some((next, len)) = find_start(&self.buf, search_from) {
            let nal = trim_trailing_zeros(&self.buf[nal_start..next]).to_vec();
            if !nal.is_empty()
                && let Some(au) = self.on_nal(&nal)
            {
                out.push(au);
            }
            nal_start = next + len;
            search_from = nal_start;
        }

        // Drop consumed bytes, keep the start code of the pending NAL.
        let keep_from = nal_start - 3; // a 3-byte start code always precedes
        self.buf.drain(..keep_from);
        // Rescan the last few bytes next time (start code may straddle reads).
        self.scanned = self.buf.len().saturating_sub(3).max(3);
        out
    }

    #[allow(dead_code)] // used at EOF by tests/tools
    /// Return the AU in progress (e.g. at end of stream / pipeline exit).
    pub fn flush(&mut self) -> Vec<AccessUnit> {
        let mut out = Vec::new();
        // At EOF the last NAL in `buf` is complete.
        if let Some((s, l)) = find_start(&self.buf, 0) {
            let nal = trim_trailing_zeros(&self.buf[s + l..]).to_vec();
            if !nal.is_empty() {
                out.extend(self.on_nal(&nal));
            }
        }
        self.buf.clear();
        self.scanned = 0;
        out.extend(self.take_au());
        out
    }

    /// Drop all state (after a pipeline restart).
    #[allow(dead_code)]
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn on_nal(&mut self, nal: &[u8]) -> Option<AccessUnit> {
        let named = self.colours.map(|c| h264::with_colours(nal, c));
        let nal = named.as_deref().unwrap_or(nal);
        let t = nal[0] & 0x1f;
        let is_vcl = t == 1 || t == 5;
        let starts_new = if is_vcl {
            // first_mb_in_slice is ue(v); value 0 is encoded as a single '1' bit.
            self.cur_has_vcl && nal.len() > 1 && nal[1] & 0x80 != 0
        } else {
            self.cur_has_vcl && matches!(t, 6 | 7 | 8 | 9 | 14..=18)
        };
        let finished = if starts_new { self.take_au() } else { None };

        if t == 9 && !self.cur.is_empty() && !self.cur_has_vcl {
            // AUD must be first in an AU. NALs that arrived before it (e.g. an
            // encoder sending SPS/PPS first) stay in this AU, after the AUD, so
            // `has_config` keeps matching the data.
            let before = std::mem::take(&mut self.cur);
            self.cur.extend_from_slice(&START);
            self.cur.extend_from_slice(nal);
            self.cur.extend_from_slice(&before);
            return finished;
        }
        self.cur.extend_from_slice(&START);
        self.cur.extend_from_slice(nal);
        match t {
            5 => {
                self.cur_idr = true;
                self.cur_has_vcl = true
            }
            1 => self.cur_has_vcl = true,
            7 => self.cur_sps = Some(nal.to_vec()),
            8 => self.cur_pps = true,
            _ => {}
        }
        finished
    }

    fn take_au(&mut self) -> Option<AccessUnit> {
        if !self.cur_has_vcl {
            return None;
        }
        let au = AccessUnit {
            data: std::mem::take(&mut self.cur),
            keyframe: self.cur_idr,
            has_config: self.cur_sps.is_some() && self.cur_pps,
            sps: self.cur_sps.take(),
        };
        self.cur_has_vcl = false;
        self.cur_idr = false;
        self.cur_pps = false;
        Some(au)
    }
}

/// Find the next start code (00 00 01 or 00 00 00 01) at or after `from`.
/// Returns (position, length).
fn find_start(b: &[u8], from: usize) -> Option<(usize, usize)> {
    if b.len() < 3 {
        return None;
    }
    let mut i = from;
    while i + 2 < b.len() {
        if b[i + 2] > 1 {
            i += 3;
            continue;
        }
        if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 {
            if i > 0 && b[i - 1] == 0 && i > from {
                return Some((i - 1, 4));
            }
            return Some((i, 3));
        }
        i += 1;
    }
    None
}

fn trim_trailing_zeros(n: &[u8]) -> &[u8] {
    let mut end = n.len();
    while end > 0 && n[end - 1] == 0 {
        end -= 1;
    }
    &n[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nal(t: u8, first_mb_zero: bool, body: &[u8]) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 1, 0x60 | t];
        if t == 1 || t == 5 {
            v.push(if first_mb_zero { 0x88 } else { 0x44 });
        }
        v.extend_from_slice(body);
        v
    }

    fn stream() -> Vec<u8> {
        let mut s = Vec::new();
        s.extend(nal(9, false, &[0xf0])); // AUD
        s.extend(nal(7, false, &[0x64, 0x00, 0x28, 0xaa])); // SPS
        s.extend(nal(8, false, &[0xce, 0x3c])); // PPS
        s.extend(nal(5, true, &[1, 2, 3])); // IDR slice 0
        s.extend(nal(5, false, &[4, 5, 6])); // IDR slice 1 (same AU)
        s.extend(nal(9, false, &[0xf0]));
        s.extend(nal(1, true, &[7, 8, 9])); // P frame
        s.extend(nal(1, true, &[7, 8, 9])); // P frame without AUD
        s.extend(nal(9, false, &[0xf0])); // terminates previous
        s
    }

    #[test]
    fn splits_access_units_whole_buffer() {
        let mut p = AnnexBParser::new();
        let mut aus = p.push(&stream());
        // The trailing AUD is only complete at the next start code or at flush.
        assert_eq!(aus.len(), 2);
        aus.extend(p.flush());
        assert_eq!(aus.len(), 3);
        assert!(aus[0].keyframe && aus[0].has_config);
        assert_eq!(aus[0].sps.as_deref(), Some(&[0x67, 0x64, 0x00, 0x28, 0xaa][..]));
        assert!(!aus[1].keyframe && !aus[1].has_config);
        assert!(!aus[2].keyframe);
        // IDR AU contains both slices
        assert_eq!(aus[0].data.windows(4).filter(|w| *w == START).count(), 5);
    }

    /// An encoder that keeps quiet about its colours: the viewers and the recording read them.
    #[test]
    fn the_colours_are_written_into_each_sps() {
        // vah264enc, 1920x1080, no colour data.
        let sps = [
            0x27, 0x64, 0x00, 0x2a, 0xac, 0x72, 0x30, 0x1e, 0x00, 0x89, 0xf9, 0x7f, 0xf0, 0x00, 0x10, 0x00, 0x11, 0x00, 0x00, 0x03, 0x00,
            0x10, 0x00, 0x00, 0x03, 0x00, 0x78, 0x9f, 0x08, 0x84, 0x64, 0x80,
        ];
        let s = [&START[..], &[9, 0xf0], &START, &sps, &START, &[0x68, 0xce, 0x3c], &START, &[0x65, 0x88, 1, 2]].concat();
        let bt709 = ColourDescription { full_range: false, primaries: 1, transfer: 1, matrix: 1 };
        for colours in [None, Some(bt709), Some(ColourDescription { full_range: true, transfer: 13, matrix: 6, ..bt709 })] {
            let mut p = AnnexBParser::naming(colours);
            p.push(&s);
            let au = p.flush().pop().unwrap();
            assert_eq!(h264::info(&au.data).map(|i| (i.width, i.height)), Some((1920, 1080)));
            assert_eq!(h264::described(&au.data), colours);
            let sps = au.sps.unwrap();
            assert!(au.data.windows(sps.len()).any(|w| w == sps), "the same SPS in both places");
            assert!(colours.is_some() || au.data == s, "nothing else changes");
        }
    }

    #[test]
    fn byte_by_byte_matches_whole() {
        let s = stream();
        let mut a = AnnexBParser::new();
        let whole = a.push(&s);
        let mut b = AnnexBParser::new();
        let mut split = Vec::new();
        for byte in &s {
            split.extend(b.push(std::slice::from_ref(byte)));
        }
        assert_eq!(whole, split);
    }

    #[test]
    fn three_byte_start_codes_and_garbage() {
        let mut s = vec![0xde, 0xad];
        s.extend([0, 0, 1, 0x65, 0x88, 1, 0, 0, 1, 0x61, 0x88, 2, 0, 0, 1, 0x61, 0x88, 3]);
        let mut p = AnnexBParser::new();
        let aus = p.push(&s);
        assert_eq!(aus.len(), 1);
        assert!(aus[0].keyframe);
        let last = p.flush();
        assert_eq!(last.len(), 2);
        assert!(!last[0].keyframe && !last[1].keyframe);
    }
}

/// Deterministic random-input tests (a fuzz test without the fuzzer) on stable Rust: random and
/// mutated-valid byte streams fed in random chunk sizes. Asserts no panic, bounded
/// buffering, chunking independence and access-unit invariants.
/// Coverage-guided fuzzing: `fuzz/fuzz_targets/annexb.rs` (docs/TESTING.md).
#[cfg(test)]
mod robustness_tests {
    use super::*;

    /// xorshift64*: tiny, deterministic, no dependency.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// A plausible encoder stream: AUD/SPS/PPS/SEI + 1..3 slices per picture,
    /// 3- and 4-byte start codes, bodies that contain 0x00 runs (but never a start code).
    fn valid_stream(rng: &mut Rng, pictures: usize) -> Vec<u8> {
        let mut s = Vec::new();
        let nal = |s: &mut Vec<u8>, rng: &mut Rng, header: u8, first: Option<bool>| {
            s.extend_from_slice(if rng.below(2) == 0 { &[0, 0, 0, 1][..] } else { &[0, 0, 1][..] });
            s.push(header);
            if let Some(first_mb_zero) = first {
                s.push(if first_mb_zero { 0x88 } else { 0x44 });
            }
            for _ in 0..rng.below(40) {
                // Emulation-prevention style body: never 00 00 0x (x<=3).
                let b = rng.next() as u8;
                s.push(if b == 0 && s.ends_with(&[0]) { 3 } else { b });
            }
            if s.ends_with(&[0]) {
                s.push(0x80); // rbsp_stop_one_bit: a real NAL never ends in 0x00
            }
        };
        for p in 0..pictures {
            if rng.below(2) == 0 {
                nal(&mut s, rng, 0x09, None);
            }
            let idr = p == 0 || rng.below(10) == 0;
            if idr {
                nal(&mut s, rng, 0x67, None);
                nal(&mut s, rng, 0x68, None);
            }
            if rng.below(4) == 0 {
                nal(&mut s, rng, 0x06, None);
            }
            for slice in 0..1 + rng.below(3) {
                nal(&mut s, rng, if idr { 0x65 } else { 0x41 }, Some(slice == 0));
            }
        }
        s
    }

    fn run_chunked(input: &[u8], rng: &mut Rng) -> Vec<AccessUnit> {
        let mut p = AnnexBParser::new();
        let mut out = Vec::new();
        let mut i = 0;
        while i < input.len() {
            let n = (1 + rng.below(64)).min(input.len() - i);
            out.extend(p.push(&input[i..i + n]));
            i += n;
            // Without a start code the parser keeps at most 3 bytes.
            if find_start(&p.buf, 0).is_none() {
                assert!(p.buf.len() <= 3);
            }
        }
        out.extend(p.flush());
        out
    }

    fn check_au(au: &AccessUnit) {
        assert!(au.data.starts_with(&START));
        let nal_types: Vec<u8> = au.data.windows(5).filter(|w| w[..4] == START).map(|w| w[4] & 0x1f).collect();
        assert!(nal_types.iter().any(|&t| t == 1 || t == 5), "an AU always contains a slice");
        assert_eq!(au.keyframe, nal_types.contains(&5));
        if au.has_config {
            // (`config_before_aud_is_kept` checks that SPS/PPS are inside `data`.)
            assert!(au.sps.is_some());
        }
        if let Some(sps) = &au.sps {
            assert_eq!(sps[0] & 0x1f, 7);
        }
    }

    #[test]
    fn valid_streams_any_chunking() {
        let mut rng = Rng(0xa11c_e5ed);
        for _ in 0..200 {
            let pictures = 1 + rng.below(12);
            let s = valid_stream(&mut rng, pictures);
            let mut whole = AnnexBParser::new();
            let mut reference = whole.push(&s);
            reference.extend(whole.flush());
            assert_eq!(reference.len(), pictures, "one AU per picture");
            assert!(reference[0].keyframe && reference[0].has_config);
            reference.iter().for_each(check_au);
            for _ in 0..4 {
                assert_eq!(run_chunked(&s, &mut rng), reference, "chunking must not change the output");
            }
        }
    }

    #[test]
    fn random_and_mutated_input_never_panics() {
        let mut rng = Rng(0xdead_beef_cafe);
        for round in 0..1_500 {
            let mut s = if round % 2 == 0 {
                let pictures = 1 + rng.below(4);
                valid_stream(&mut rng, pictures)
            } else {
                // Random bytes biased towards 0/1 so start codes are frequent.
                (0..rng.below(400)).map(|_| if rng.below(3) == 0 { (rng.next() % 2) as u8 } else { rng.next() as u8 }).collect()
            };
            for _ in 0..rng.below(8) {
                if s.is_empty() {
                    break;
                }
                let i = rng.below(s.len());
                match rng.below(3) {
                    0 => s[i] = rng.next() as u8,
                    1 => {
                        s.remove(i);
                    }
                    _ => s.insert(i, [0, 1, 0x65, 0x41, 0x67][rng.below(5)]),
                }
            }
            let aus = run_chunked(&s, &mut rng);
            aus.iter().for_each(check_au);
            let mut p = AnnexBParser::new();
            let mut whole = p.push(&s);
            whole.extend(p.flush());
            assert_eq!(whole, aus, "chunking must not change the output");
        }
    }

    /// Found by these tests: SPS + PPS followed by an AUD (instead of AUD first) are
    /// cleared from `data` as "stray non-VCL junk", but `cur_sps`/`cur_pps` survive, so
    /// the AU claims `has_config` without carrying SPS/PPS. Fixed: the NALs are kept after the AUD.
    #[test]
    fn config_before_aud_is_kept() {
        let mut p = AnnexBParser::new();
        let s = [0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0, 0, 0, 1, 0x68, 0xce, 0, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x65, 0x88, 1];
        let mut aus = p.push(&s);
        aus.extend(p.flush());
        assert_eq!(aus.len(), 1);
        let types: Vec<u8> = aus[0].data.windows(5).filter(|w| w[..4] == START).map(|w| w[4] & 0x1f).collect();
        assert_eq!(aus[0].has_config, types.contains(&7) && types.contains(&8), "has_config must match data: {types:?}");
    }

    #[test]
    fn reset_and_garbage_only() {
        let mut p = AnnexBParser::new();
        assert!(p.push(&[0xff; 10_000]).is_empty());
        assert!(p.buf.len() <= 3);
        assert!(p.push(&[0; 10_000]).is_empty());
        assert!(p.flush().is_empty());
        p.push(&[0, 0, 1, 0x65, 0x88]);
        p.reset();
        assert!(p.flush().is_empty());
    }
}
