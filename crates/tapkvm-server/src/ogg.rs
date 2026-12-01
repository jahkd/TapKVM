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
