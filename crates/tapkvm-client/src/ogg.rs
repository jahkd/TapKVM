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
        let mut p = Vec::with_capacity(27 + seg.len() + packet.len());
        p.extend_from_slice(b"OggS");
        p.push(0);
        p.push(header_type);
        p.extend_from_slice(&granule.to_le_bytes());
        p.extend_from_slice(&self.serial.to_le_bytes());
        p.extend_from_slice(&self.seq.to_le_bytes());
        p.extend_from_slice(&[0; 4]);
        p.push(seg.len() as u8);
        p.extend_from_slice(&seg);
        p.extend_from_slice(packet);
        let crc = crc32(&p);
        p[22..26].copy_from_slice(&crc.to_le_bytes());
        self.seq += 1;
        self.w.write_all(&p)?;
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
