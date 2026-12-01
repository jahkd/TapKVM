//! Minimal, dependency-free PNG encoder for GUI snapshots (key **P**).
//!
//! Writes 8-bit RGB images with filter type 0 and *stored* (uncompressed)
//! deflate blocks, so the file is about `3 × width × height` bytes. That is
//! big but needs no compression library and takes milliseconds; any image
//! viewer can open the result and re-save it compressed.
//!
//! Format: PNG signature, `IHDR`, one `IDAT` (a zlib stream: header, stored
//! blocks of ≤ 65 535 bytes, Adler-32 trailer), `IEND`. Every chunk carries a
//! CRC-32 over its type and data.

/// CRC-32 (ISO 3309 / ITU-T V.42, polynomial 0xEDB88320), as used by PNG and zlib.
#[cfg(test)]
fn crc32(data: &[u8]) -> u32 {
    crc32_update(0xFFFF_FFFF, data) ^ 0xFFFF_FFFF
}

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc
}

/// Adler-32 checksum (RFC 1950), the zlib stream trailer.
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the largest n for which the sums can't overflow u32 before the modulo.
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

/// zlib stream made of stored (uncompressed) deflate blocks.
fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    const MAX_BLOCK: usize = 65_535;
    let blocks = raw.len().div_ceil(MAX_BLOCK).max(1);
    let mut out = Vec::with_capacity(raw.len() + blocks * 5 + 6);
    // CMF = deflate, 32 K window; FLG = no dict, fastest level, FCHECK so (CMF·256+FLG) % 31 == 0.
    out.extend_from_slice(&[0x78, 0x01]);
    let mut chunks = raw.chunks(MAX_BLOCK).peekable();
    if raw.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    }
    while let Some(c) = chunks.next() {
        let last = chunks.peek().is_none();
        out.push(u8::from(last)); // BFINAL bit, BTYPE = 00 (stored)
        let len = c.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(c);
    }
    out.extend_from_slice(&adler32(raw).to_be_bytes());
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32_update(crc32_update(0xFFFF_FFFF, kind), data) ^ 0xFFFF_FFFF;
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encode an RGBA buffer (`width × height × 4`, row-major) as an RGB PNG.
/// The alpha channel is dropped (video frames are opaque).
pub fn encode_rgba(width: usize, height: usize, rgba: &[u8]) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(width > 0 && height > 0, "empty image");
    anyhow::ensure!(width <= u32::MAX as usize && height <= u32::MAX as usize, "image too large");
    anyhow::ensure!(rgba.len() == width * height * 4, "pixel buffer is {} bytes, expected {}", rgba.len(), width * height * 4);
    // Scanlines: one filter byte (0 = None) followed by RGB triples.
    let mut raw = Vec::with_capacity(height * (1 + width * 3));
    for row in rgba.chunks_exact(width * 4) {
        raw.push(0);
        for px in row.as_chunks::<4>().0 {
            raw.extend_from_slice(&px[..3]);
        }
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    // bit depth 8, colour type 2 (RGB), compression 0, filter 0, interlace 0
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let idat = zlib_stored(&raw);
    let mut out = Vec::with_capacity(idat.len() + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_reference_values() {
        // Standard check values.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082, "the well-known IEND chunk CRC");
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(b""), 1);
        // Long input exercises the modulo batching.
        let big = vec![0xFFu8; 100_000];
        let (mut a, mut b) = (1u64, 0u64);
        for &x in &big {
            a = (a + x as u64) % 65_521;
            b = (b + a) % 65_521;
        }
        assert_eq!(adler32(&big), ((b << 16) | a) as u32);
    }

    #[test]
    fn one_pixel_image_is_byte_exact() {
        // 1×1 red pixel; reference bytes cross-checked with Python's zlib.crc32/zlib.decompress.
        let png = encode_rgba(1, 1, &[255, 0, 0, 255]).unwrap();
        let expected: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, // signature
            0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90, 0x77, 0x53, 0xDE, // IHDR
            0, 0, 0, 15, b'I', b'D', b'A', b'T', 0x78, 0x01, 0x01, 0x04, 0x00, 0xFB, 0xFF, 0x00, 0xFF, 0x00, 0x00, 0x03, 0x01, 0x01,
            0x00, // zlib: header, stored block (len 4), filter byte + RGB, Adler-32
            0x8D, 0x1D, 0xE5, 0x82, // IDAT CRC
            0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82, // IEND
        ];
        assert_eq!(png, expected);
    }

    /// Walk the chunks, check every CRC, and inflate the stored blocks.
    fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let mut p = 8;
        let (mut w, mut h, mut idat) = (0, 0, Vec::new());
        loop {
            let len = u32::from_be_bytes(png[p..p + 4].try_into().unwrap()) as usize;
            let kind = &png[p + 4..p + 8];
            let data = &png[p + 8..p + 8 + len];
            let crc = u32::from_be_bytes(png[p + 8 + len..p + 12 + len].try_into().unwrap());
            assert_eq!(crc, crc32(&png[p + 4..p + 8 + len]), "CRC of {}", String::from_utf8_lossy(kind));
            match kind {
                b"IHDR" => {
                    w = u32::from_be_bytes(data[..4].try_into().unwrap());
                    h = u32::from_be_bytes(data[4..8].try_into().unwrap());
                }
                b"IDAT" => idat.extend_from_slice(data),
                b"IEND" => break,
                _ => panic!("unexpected chunk"),
            }
            p += 12 + len;
        }
        assert_eq!(p + 12, png.len());
        assert_eq!((u16::from(idat[0]) << 8 | u16::from(idat[1])) % 31, 0, "zlib FCHECK");
        let mut q = 2;
        let mut raw = Vec::new();
        loop {
            let last = idat[q] & 1 == 1;
            assert_eq!(idat[q] & 0b110, 0, "stored block");
            let len = u16::from_le_bytes([idat[q + 1], idat[q + 2]]);
            let nlen = u16::from_le_bytes([idat[q + 3], idat[q + 4]]);
            assert_eq!(len, !nlen);
            raw.extend_from_slice(&idat[q + 5..q + 5 + len as usize]);
            q += 5 + len as usize;
            if last {
                break;
            }
        }
        assert_eq!(u32::from_be_bytes(idat[q..q + 4].try_into().unwrap()), adler32(&raw));
        assert_eq!(q + 4, idat.len());
        (w, h, raw)
    }

    #[test]
    fn large_image_spans_several_blocks_and_round_trips() {
        let (w, h) = (300usize, 200usize); // 180 200 raw bytes → 3 stored blocks
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, (i / 7 % 256) as u8, (i * 3 % 256) as u8, 255]).collect();
        let png = encode_rgba(w, h, &rgba).unwrap();
        let (dw, dh, raw) = decode(&png);
        assert_eq!((dw as usize, dh as usize), (w, h));
        assert_eq!(raw.len(), h * (1 + w * 3));
        for (y, line) in raw.chunks_exact(1 + w * 3).enumerate() {
            assert_eq!(line[0], 0, "filter None");
            for x in 0..w {
                assert_eq!(&line[1 + x * 3..4 + x * 3], &rgba[(y * w + x) * 4..(y * w + x) * 4 + 3]);
            }
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(encode_rgba(0, 1, &[]).is_err());
        assert!(encode_rgba(2, 2, &[0; 15]).is_err());
    }
}
