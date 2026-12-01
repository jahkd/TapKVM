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
}

impl AnnexBParser {
    pub fn new() -> Self {
        Self::default()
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
            // AUD must be first in an AU; drop stray preceding non-VCL junk.
            self.cur.clear();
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
