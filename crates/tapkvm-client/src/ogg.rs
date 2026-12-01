//! Minimal Ogg/Opus writer (RFC 3533 / RFC 7845), used to
//! * record audio to a standard `.opus` file, and
//! * feed Opus packets to GStreamer (`oggdemux ! opusdec`) in headless playback.
//!
//! One packet per page keeps latency minimal.

use std::io::Write;

/// CRC-32 used by Ogg (poly 0x04C11DB7, no reflection, init 0).
fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut r = (i as u32) << 24;
            for _ in 0..8 {
                r = if r & 0x8000_0000 != 0 { (r << 1) ^ 0x04C1_1DB7 } else { r << 1 };
            }
            *e = r;
        }
        t
    });
    data.iter().fold(0u32, |crc, &b| (crc << 8) ^ t[((crc >> 24) as u8 ^ b) as usize])
}

pub struct OggOpusWriter<W: Write> {
    w: W,
    serial: u32,
    seq: u32,
    granule: u64,
    started: bool,
    channels: u8,
}

impl<W: Write> OggOpusWriter<W> {
    pub fn new(w: W, channels: u8) -> Self {
        Self { w, serial: 0x5856_5221, seq: 0, granule: 0, started: false, channels: channels.max(1) }
    }

    /// Write `packet` as one or more pages. Packets needing more than 255
    /// lacing values (≥ 65 025 bytes) continue on further pages (flag 0x01);
    /// pages on which the packet does not end carry granule −1 (RFC 3533).
    fn page(&mut self, header_type: u8, granule: u64, packet: &[u8]) -> std::io::Result<()> {
        let mut seg = Vec::new();
        let mut n = packet.len();
        loop {
            if n >= 255 {
                seg.push(255u8);
                n -= 255;
            } else {
                seg.push(n as u8);
                break;
            }
        }
        let chunks: Vec<&[u8]> = seg.chunks(255).collect();
        let mut off = 0usize;
        for (i, lacing) in chunks.iter().enumerate() {
            let last = i + 1 == chunks.len();
            let len: usize = lacing.iter().map(|&v| v as usize).sum();
            let ht = header_type | if i > 0 { 0x01 } else { 0 };
            let g = if last { granule } else { u64::MAX };
            let mut p = Vec::with_capacity(27 + lacing.len() + len);
            p.extend_from_slice(b"OggS");
            p.push(0);
            p.push(ht);
            p.extend_from_slice(&g.to_le_bytes());
            p.extend_from_slice(&self.serial.to_le_bytes());
            p.extend_from_slice(&self.seq.to_le_bytes());
            p.extend_from_slice(&[0; 4]);
            p.push(lacing.len() as u8);
            p.extend_from_slice(lacing);
            p.extend_from_slice(&packet[off..off + len]);
            off += len;
            let crc = crc32(&p);
            p[22..26].copy_from_slice(&crc.to_le_bytes());
            self.seq += 1;
            self.w.write_all(&p)?;
        }
        self.w.flush()
    }

    fn headers(&mut self) -> std::io::Result<()> {
        let mut head = b"OpusHead".to_vec();
        head.push(1); // version
        head.push(self.channels);
        head.extend_from_slice(&312u16.to_le_bytes()); // pre-skip
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes()); // gain
        head.push(0); // mapping family
        self.page(0x02, 0, &head)?;
        let mut tags = b"OpusTags".to_vec();
        let vendor = b"tapkvm-client";
        tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        tags.extend_from_slice(vendor);
        tags.extend_from_slice(&0u32.to_le_bytes());
        self.page(0, 0, &tags)
    }

    /// Write one Opus packet (assumed 20 ms = 960 samples at 48 kHz unless the TOC says otherwise).
    pub fn packet(&mut self, pkt: &[u8]) -> std::io::Result<()> {
        if !self.started {
            self.headers()?;
            self.started = true;
        }
        self.granule += samples_in_packet(pkt) as u64;
        let g = self.granule;
        self.page(0, g, pkt)
    }

    pub fn into_inner(self) -> W {
        self.w
    }
}

impl OggOpusWriter<Vec<u8>> {
    /// In-memory writer: take the produced bytes after each packet (streaming to a pipe).
    pub fn buffer_mut(&mut self) -> &mut Vec<u8> {
        &mut self.w
    }
}

/// Samples per channel at 48 kHz from the Opus TOC byte (RFC 6716 §3.1).
pub fn samples_in_packet(pkt: &[u8]) -> usize {
    let Some(&toc) = pkt.first() else { return 0 };
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][(config % 4) as usize],
        12..=15 => [480, 960][(config % 2) as usize],
        _ => [120, 240, 480, 960][(config % 4) as usize],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => pkt.get(1).map(|b| (b & 0x3f) as usize).unwrap_or(1),
    };
    frame * frames
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known_value() {
        // CRC of "OggS" page capture with zeroed CRC, cross-checked with libogg's algorithm.
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"a"), 0xa864db20); // reference: bitwise CRC-32, poly 0x04C11DB7, init 0
    }

    #[test]
    fn writes_valid_pages() {
        let mut w = OggOpusWriter::new(Vec::new(), 2);
        w.packet(&[0xfc, 1, 2, 3]).unwrap(); // config 31 (CELT FB 20 ms), 1 frame
        let out = w.into_inner();
        // three pages: head, tags, audio
        assert_eq!(out.windows(4).filter(|x| *x == b"OggS").count(), 3);
        assert!(out.windows(8).any(|x| x == b"OpusHead"));
        assert_eq!(samples_in_packet(&[0xfc]), 960);
        assert_eq!(samples_in_packet(&[0xfd]), 1920);
    }
}

/// Deterministic robustness ("poor man's fuzz") tests on stable Rust: random Opus
/// packets are written and read back with an independent page reader that checks
/// CRCs, sequence numbers, granule positions and packet reassembly.
#[cfg(test)]
mod robustness_tests {
    use super::*;

    /// xorshift64* — tiny, deterministic, no dependency.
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

    struct Page {
        header_type: u8,
        granule: u64,
        seq: u32,
        packets: Vec<Vec<u8>>,
    }

    /// Strict reader: every byte must belong to a page with a valid CRC.
    fn read_pages(mut b: &[u8]) -> Vec<Page> {
        let mut pages = Vec::new();
        // A packet may continue on the next page (header flag 0x01).
        let mut cur = Vec::new();
        while !b.is_empty() {
            assert!(b.len() >= 27 && &b[..4] == b"OggS" && b[4] == 0, "page header");
            let nsegs = b[26] as usize;
            let table = &b[27..27 + nsegs];
            let total = 27 + nsegs + table.iter().map(|&x| x as usize).sum::<usize>();
            let mut copy = b[..total].to_vec();
            let crc = u32::from_le_bytes(copy[22..26].try_into().unwrap());
            copy[22..26].fill(0);
            assert_eq!(crc32(&copy), crc, "page CRC");
            let mut packets = Vec::new();
            assert_eq!(b[5] & 1 == 1, !cur.is_empty(), "continuation flag matches an open packet");
            let mut off = 27 + nsegs;
            for &l in table {
                cur.extend_from_slice(&b[off..off + l as usize]);
                off += l as usize;
                if l < 255 {
                    packets.push(std::mem::take(&mut cur));
                }
            }
            pages.push(Page {
                header_type: b[5],
                granule: u64::from_le_bytes(b[6..14].try_into().unwrap()),
                seq: u32::from_le_bytes(b[18..22].try_into().unwrap()),
                packets,
            });
            b = &b[total..];
        }
        assert!(cur.is_empty(), "no packet left open at the end");
        pages
    }

    #[test]
    fn written_pages_read_back() {
        let mut rng = Rng(0x0991_0991);
        for _ in 0..200 {
            let channels = rng.next() as u8;
            let packets: Vec<Vec<u8>> = (0..1 + rng.below(10))
                .map(|_| {
                    // Up to 4 × 255 + a bit: exercises lacing boundaries (254/255/256/510 …).
                    let len = [rng.below(1100), 254, 255, 256, 510][rng.below(5)];
                    (0..len).map(|_| rng.next() as u8).collect()
                })
                .collect();
            let mut w = OggOpusWriter::new(Vec::new(), channels);
            for p in &packets {
                w.packet(p).unwrap();
            }
            let pages = read_pages(&w.into_inner());
            assert_eq!(pages.len(), packets.len() + 2);
            assert_eq!(pages[0].header_type, 0x02, "BOS on the first page only");
            assert!(pages[0].packets[0].starts_with(b"OpusHead"));
            assert_eq!(pages[0].packets[0][9], channels.max(1));
            assert!(pages[1].packets[0].starts_with(b"OpusTags"));
            let mut granule = 0u64;
            for (i, (page, pkt)) in pages[2..].iter().zip(&packets).enumerate() {
                assert_eq!(page.seq as usize, i + 2);
                assert_eq!(page.header_type, 0);
                assert_eq!(&page.packets, &vec![pkt.clone()]);
                granule += samples_in_packet(pkt) as u64;
                assert_eq!(page.granule, granule);
            }
        }
    }

    #[test]
    fn samples_in_packet_never_panics() {
        let mut rng = Rng(3);
        for _ in 0..10_000 {
            let pkt: Vec<u8> = (0..rng.below(4)).map(|_| rng.next() as u8).collect();
            let n = samples_in_packet(&pkt);
            assert!(n <= 63 * 2880, "{pkt:?} -> {n}");
            assert_eq!(n == 0, pkt.is_empty() || (pkt[0] & 3 == 3 && pkt.get(1).is_some_and(|b| b & 0x3f == 0)));
        }
    }

    /// Found by these tests: a packet of ≥ 255 × 255 bytes needs more than 255 lacing
    /// values, `seg.len() as u8` wraps and the page is corrupt. Opus packets are
    /// ≤ 1275 bytes per frame (≤ 61 KB in theory), so this was latent. Fixed: such packets continue on further pages.
    #[test]
    fn huge_packet_spans_pages() {
        let mut w = OggOpusWriter::new(Vec::new(), 2);
        let pkt = vec![0xfc; 255 * 255];
        w.packet(&pkt).unwrap();
        let pages = read_pages(&w.into_inner());
        assert_eq!(pages.iter().flat_map(|p| &p.packets).filter(|p| **p == pkt).count(), 1);
    }
}
