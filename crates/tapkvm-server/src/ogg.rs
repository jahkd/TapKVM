//! Minimal streaming Ogg demuxer for the audio subprocess
//! (`… ! opusenc ! oggmux ! fdsink`).
//!
//! It yields raw Opus packets. The first two packets of an Opus stream
//! (`OpusHead`, `OpusTags`) are reported separately so the caller can read the
//! channel count, and are not forwarded to clients. CRCs are not verified: the
//! data comes from a local pipe, not from a lossy medium.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OggEvent {
    /// `OpusHead` header: channel count and input sample rate.
    Head { channels: u8, input_rate: u32 },
    /// One Opus audio packet.
    Packet(Vec<u8>),
}

#[derive(Default)]
pub struct OggParser {
    buf: Vec<u8>,
    partial: Vec<u8>,
}

impl OggParser {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(dead_code)]
    pub fn reset(&mut self) {
        self.buf.clear();
        self.partial.clear();
    }

    pub fn push(&mut self, data: &[u8]) -> Vec<OggEvent> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            // Resynchronise on the capture pattern.
            match find(&self.buf, b"OggS") {
                Some(0) => {}
                Some(p) => {
                    self.buf.drain(..p);
                }
                None => {
                    let keep = self.buf.len().min(3);
                    self.buf.drain(..self.buf.len() - keep);
                    return out;
                }
            }
            if self.buf.len() < 27 {
                return out;
            }
            let header_type = self.buf[5];
            let nsegs = self.buf[26] as usize;
            if self.buf.len() < 27 + nsegs {
                return out;
            }
            let table = &self.buf[27..27 + nsegs];
            let body_len: usize = table.iter().map(|&x| x as usize).sum();
            let total = 27 + nsegs + body_len;
            if self.buf.len() < total {
                return out;
            }
            let table = table.to_vec();
            let body = self.buf[27 + nsegs..total].to_vec();
            self.buf.drain(..total);

            if header_type & 0x01 == 0 {
                // Not a continuation page: any half-built packet is lost.
                self.partial.clear();
            }
            let mut off = 0;
            for lace in table {
                let l = lace as usize;
                self.partial.extend_from_slice(&body[off..off + l]);
                off += l;
                if lace < 255 {
                    let pkt = std::mem::take(&mut self.partial);
                    out.extend(classify(pkt));
                }
            }
        }
    }
}

fn classify(pkt: Vec<u8>) -> Option<OggEvent> {
    if pkt.starts_with(b"OpusHead") {
        if pkt.len() >= 16 {
            let channels = pkt[9];
            let input_rate = u32::from_le_bytes(pkt[12..16].try_into().unwrap());
            return Some(OggEvent::Head { channels, input_rate });
        }
        return None;
    }
    if pkt.starts_with(b"OpusTags") || pkt.is_empty() {
        return None;
    }
    Some(OggEvent::Packet(pkt))
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(header_type: u8, packets: &[&[u8]]) -> Vec<u8> {
        let mut table = Vec::new();
        let mut body = Vec::new();
        for p in packets {
            let mut n = p.len();
            while n >= 255 {
                table.push(255u8);
                n -= 255;
            }
            table.push(n as u8);
            body.extend_from_slice(p);
        }
        let mut v = b"OggS".to_vec();
        v.push(0);
        v.push(header_type);
        v.extend([0u8; 8 + 4 + 4 + 4]);
        v.push(table.len() as u8);
        v.extend(table);
        v.extend(body);
        v
    }

    #[test]
    fn parses_head_tags_and_packets() {
        let mut head = b"OpusHead".to_vec();
        head.extend([1, 2, 0x38, 0x01]);
        head.extend(48000u32.to_le_bytes());
        head.extend([0, 0, 0]);
        let big = vec![7u8; 600]; // spans multiple lacing values
        let mut s = page(2, &[&head]);
        s.extend(page(0, &[b"OpusTags\0\0\0\0"]));
        s.extend(page(0, &[&[1, 2, 3], &big]));
        let mut p = OggParser::new();
        let ev: Vec<_> = s.chunks(7).flat_map(|c| p.push(c)).collect();
        assert_eq!(ev[0], OggEvent::Head { channels: 2, input_rate: 48000 });
        assert_eq!(ev[1], OggEvent::Packet(vec![1, 2, 3]));
        assert_eq!(ev[2], OggEvent::Packet(big));
        assert_eq!(ev.len(), 3);
    }

    #[test]
    fn packet_spanning_pages() {
        // 300-byte packet split as 255 on page 1 (lace 255, unterminated) + 45 on page 2.
        let pkt = vec![9u8; 300];
        let mut p1 = b"OggS".to_vec();
        p1.extend([0, 0]);
        p1.extend([0u8; 20]);
        p1.push(1);
        p1.push(255);
        p1.extend(&pkt[..255]);
        let mut p2 = b"OggS".to_vec();
        p2.extend([0, 1]);
        p2.extend([0u8; 20]);
        p2.push(1);
        p2.push(45);
        p2.extend(&pkt[255..]);
        let mut p = OggParser::new();
        let mut ev = p.push(&p1);
        ev.extend(p.push(&p2));
        assert_eq!(ev, vec![OggEvent::Packet(pkt)]);
    }
}

/// Deterministic random-input tests (a fuzz test without the fuzzer) on stable Rust: random and
/// mutated-valid Ogg streams in random chunk sizes. Asserts no panic, bounded
/// buffering, chunking independence and packet round-trips (incl. page spanning).
/// Coverage-guided fuzzing: `fuzz/fuzz_targets/ogg.rs` (docs/TESTING.md).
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

    /// Lay packets out into pages of at most `max_segs` lacing values, splitting
    /// packets across pages (continuation flag) like libogg does.
    fn paginate(packets: &[Vec<u8>], max_segs: usize) -> Vec<u8> {
        let mut laces: Vec<(u8, bool)> = Vec::new(); // (lace, first lace of a packet)
        for p in packets {
            let mut n = p.len();
            let mut first = true;
            while n >= 255 {
                laces.push((255, first));
                first = false;
                n -= 255;
            }
            laces.push((n as u8, first));
        }
        let body: Vec<u8> = packets.concat();
        let mut out = Vec::new();
        let mut off = 0;
        for chunk in laces.chunks(max_segs) {
            let len: usize = chunk.iter().map(|&(l, _)| l as usize).sum();
            out.extend_from_slice(b"OggS");
            out.push(0);
            out.push(if chunk[0].1 { 0 } else { 1 });
            out.extend([0u8; 20]);
            out.push(chunk.len() as u8);
            out.extend(chunk.iter().map(|&(l, _)| l));
            out.extend_from_slice(&body[off..off + len]);
            off += len;
        }
        out
    }

    fn run_chunked(input: &[u8], rng: &mut Rng) -> Vec<OggEvent> {
        let mut p = OggParser::new();
        let mut out = Vec::new();
        let mut i = 0;
        while i < input.len() {
            let n = (1 + rng.below(100)).min(input.len() - i);
            out.extend(p.push(&input[i..i + n]));
            i += n;
            if find(&p.buf, b"OggS").is_none() {
                assert!(p.buf.len() <= 3, "without a capture pattern at most 3 bytes are kept");
            }
        }
        out
    }

    #[test]
    fn valid_streams_roundtrip_any_chunking() {
        let mut rng = Rng(0x0665_0665);
        for _ in 0..300 {
            let packets: Vec<Vec<u8>> = (0..1 + rng.below(8))
                .map(|_| {
                    let len = 1 + if rng.below(8) == 0 { rng.below(1500) } else { rng.below(300) };
                    // First byte avoids 'O' so no packet looks like OpusHead/OpusTags.
                    (0..len).map(|i| if i == 0 { 0xfc } else { rng.next() as u8 }).collect()
                })
                .collect();
            let max_segs = 1 + rng.below(255);
            let mut head = b"OpusHead".to_vec();
            head.extend([1, 2, 0x38, 0x01]);
            head.extend(48_000u32.to_le_bytes());
            head.extend([0, 0, 0]);
            let mut s = paginate(&[head], 255);
            s.extend(paginate(&packets, max_segs));
            let mut expected = vec![OggEvent::Head { channels: 2, input_rate: 48_000 }];
            expected.extend(packets.iter().cloned().map(OggEvent::Packet));
            let mut p = OggParser::new();
            assert_eq!(p.push(&s), expected);
            assert_eq!(run_chunked(&s, &mut rng), expected);
            // Garbage before the stream is skipped.
            let mut g = vec![b'O', b'g', 0, 1, 2];
            g.extend(&s);
            assert_eq!(run_chunked(&g, &mut rng), expected);
        }
    }

    #[test]
    fn random_and_mutated_input_never_panics() {
        let mut rng = Rng(0xfeed_f00d);
        for round in 0..1_500 {
            let mut s = if round % 2 == 0 {
                let packets: Vec<Vec<u8>> =
                    (0..1 + rng.below(4)).map(|_| (0..rng.below(600)).map(|_| rng.next() as u8).collect()).collect();
                paginate(&packets, 1 + rng.below(255))
            } else {
                let mut v: Vec<u8> = (0..rng.below(300)).map(|_| rng.next() as u8).collect();
                let at = rng.below(v.len() + 1);
                v.splice(at..at, *b"OggS");
                v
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
                    _ => s.insert(i, [0, 1, 255, b'O', b'S'][rng.below(5)]),
                }
            }
            let chunked = run_chunked(&s, &mut rng);
            let mut p = OggParser::new();
            assert_eq!(p.push(&s), chunked, "chunking must not change the output");
            for ev in chunked {
                match ev {
                    OggEvent::Packet(pkt) => assert!(!pkt.is_empty()),
                    OggEvent::Head { .. } => {}
                }
            }
        }
    }

    #[test]
    fn short_opus_head_and_reset() {
        let mut p = OggParser::new();
        assert!(p.push(&paginate(&[b"OpusHead".to_vec()], 255)).is_empty(), "truncated OpusHead is ignored");
        p.push(b"OggS\0\0");
        p.reset();
        assert!(p.buf.is_empty() && p.partial.is_empty());
    }
}
