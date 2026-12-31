//! Firmware for a Pico over the serial line (D248). Three programs use this file: the server
//! that sends, the starter program on the chip that receives, and `cargo xtask` that signs.
//!
//! ```text
//! server                                  Pico
//! ASK    its random value              →
//!                                      ←  HERE   both random values, who, chip, version
//! GO     the Pico's random value       →  firmware only: keys up, USB off, starter runs
//! ASK / HERE again, now from the starter (it never switches USB on)
//! BEGIN  random value, version, size   →
//! BLOCK  number, data, CRC-32          →  one RESULT for each frame
//! END    random value                  →  checks the signature in RAM, then writes the flash
//! FORGET random value                  →  removes the older firmware
//! RUN    random value                  →
//! ```
//!
//! The random values prove that both wires work and that no old recording is on the line.
//! They are no secret: only the signature decides what the chip runs.

pub const T_ASK: u8 = 0x20;
pub const T_GO: u8 = 0x21;
pub const T_BEGIN: u8 = 0x22;
pub const T_BLOCK: u8 = 0x23;
pub const T_END: u8 = 0x24;
pub const T_FORGET: u8 = 0x25;
pub const T_RUN: u8 = 0x26;
/// Show a new random value on USB, as the serial number (firmware only).
pub const T_SHOW: u8 = 0x28;
/// Go to the USB drive of the chip (BOOTSEL). Its data is the value from USB.
pub const T_BOOTSEL: u8 = 0x29;
pub const T_HERE: u8 = 0xA0;
/// Type of the frame that it answers, status, and a number.
pub const T_RESULT: u8 = 0xA2;

pub const OK: u8 = 0;
/// The random value is not the one of now.
pub const E_NONCE: u8 = 1;
pub const E_OLDER: u8 = 2;
pub const E_SIZE: u8 = 3;
/// Another block comes first: the number says which one.
pub const E_ORDER: u8 = 4;
pub const E_DAMAGED: u8 = 5;
/// The signature, the chip or the version in the file is wrong.
pub const E_REFUSED: u8 = 6;
pub const E_FLASH: u8 = 7;

/// Who answers an ASK.
pub const WHO_FIRMWARE: u8 = 0;
pub const WHO_STARTER: u8 = 1;

pub const CHIP_RP2040: u8 = 1;
pub const CHIP_RP2350: u8 = 2;

/// In the scratch register 1 of the watchdog, for the next start: stay in the starter.
pub const STAY: u32 = 0x5354_4159;
/// In the same register: show the value of the registers 2 and 3 on USB (firmware only).
pub const SHOW: u32 = 0x5348_4F57;

pub type Nonce = [u8; 8];
/// Bytes of the image in one BLOCK: number (2), data, CRC-32 (4) in one frame.
pub const BLOCK_LEN: usize = 26;

/// The start of an image: signature (64 bytes), then this header, zeros up to [`BODY`], and the
/// program. The signature is over all that comes after it.
pub const SIGNATURE: usize = 64;
/// Nothing else that the release key signs starts with these bytes.
pub const MAGIC: [u8; 8] = *b"TKHIDFW1";
pub const BODY: usize = 256;
/// The largest image, with its header: the part of the RAM that is for it.
pub const MAX_IMAGE: usize = 128 * 1024;

/// What an image says about itself. Only the signature makes it true.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub chip: u8,
    /// See [`version_number`].
    pub version: u32,
    /// Bytes of the whole image.
    pub len: usize,
}

impl Header {
    pub fn read(image: &[u8]) -> Option<Self> {
        let h = image.get(SIGNATURE..BODY)?;
        let word = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        let len = (word(16) as usize).checked_add(BODY)?;
        let good = h[..8] == MAGIC && h[9..12] == [0; 3] && len > BODY + 8 && len <= MAX_IMAGE && h[20..].iter().all(|b| *b == 0);
        good.then_some(Self { chip: h[8], version: word(12), len })
    }
    /// The first [`BODY`] bytes, with an empty signature.
    pub fn write(&self) -> [u8; BODY] {
        let mut b = [0; BODY];
        b[64..72].copy_from_slice(&MAGIC);
        b[72] = self.chip;
        b[76..80].copy_from_slice(&self.version.to_le_bytes());
        b[80..84].copy_from_slice(&((self.len - BODY) as u32).to_le_bytes());
        b
    }
}

/// `1.7.1` as a number that grows with the version. `None`: not three numbers up to 255, 255, 65535.
pub const fn version_number(v: &str) -> Option<u32> {
    let (text, mut at, mut part, mut digits) = (v.as_bytes(), 0, 0, 0);
    let mut n = [0u32; 3];
    while at < text.len() {
        match text[at] {
            d @ b'0'..=b'9' if digits < 5 => {
                n[part] = n[part] * 10 + (d - b'0') as u32;
                digits += 1;
            }
            b'.' if part < 2 && digits > 0 => (part, digits) = (part + 1, 0),
            _ => return None,
        }
        at += 1;
    }
    if part != 2 || digits == 0 || n[0] > 255 || n[1] > 255 || n[2] > 65_535 {
        return None;
    }
    Some(n[0] << 24 | n[1] << 16 | n[2])
}
/// The three numbers of [`version_number`].
pub fn version_parts(n: u32) -> (u32, u32, u32) {
    (n >> 24, n >> 16 & 0xFF, n & 0xFFFF)
}

/// CRC-32 as in zip files, bit by bit: small, and fast enough for one block.
pub fn crc32(parts: [&[u8]; 2]) -> u32 {
    !parts.into_iter().flatten().fold(!0u32, |crc, b| (0..8).fold(crc ^ *b as u32, |c, _| c >> 1 ^ (0xEDB8_8320 & (c & 1).wrapping_neg())))
}

/// The USB serial number that shows a random value ([`T_SHOW`]).
pub fn shown_serial(n: &Nonce) -> [u8; 19] {
    let mut s = *b"TK-0000000000000000";
    for (at, b) in n.iter().enumerate() {
        for (i, digit) in [b >> 4, b & 15].into_iter().enumerate() {
            s[3 + at * 2 + i] = b"0123456789ABCDEF"[digit as usize];
        }
    }
    s
}
/// The random value of [`shown_serial`].
pub fn read_serial(s: &str) -> Option<Nonce> {
    let digits = s.strip_prefix("TK-")?.as_bytes();
    let digit = |b: u8| b"0123456789ABCDEF".iter().position(|d| *d == b).map(|n| n as u8);
    let (pairs, rest) = digits.as_chunks::<2>();
    let mut n = Nonce::default();
    if pairs.len() != n.len() || !rest.is_empty() {
        return None;
    }
    for (out, [high, low]) in n.iter_mut().zip(pairs) {
        *out = digit(*high)? << 4 | digit(*low)?;
    }
    Some(n)
}

/// The data of a BLOCK frame. Returns its length.
pub fn block(number: u16, data: &[u8], out: &mut [u8; crate::MAX_DATA]) -> usize {
    let (n, end) = (number.to_le_bytes(), 2 + data.len());
    out[..2].copy_from_slice(&n);
    out[2..end].copy_from_slice(data);
    out[end..end + 4].copy_from_slice(&crc32([&n, data]).to_le_bytes());
    end + 4
}
/// Number and data of a BLOCK frame. `None`: damaged.
pub fn read_block(frame: &[u8]) -> Option<(u16, &[u8])> {
    let (rest, crc) = frame.split_last_chunk::<4>()?;
    let (n, data) = rest.split_first_chunk::<2>()?;
    (!data.is_empty() && crc32([n, data]) == u32::from_le_bytes(*crc)).then_some((u16::from_le_bytes(*n), data))
}

/// The answer to ASK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Here {
    /// The value from the question.
    pub yours: Nonce,
    /// The value that the next frames must have.
    pub mine: Nonce,
    pub who: u8,
    pub chip: u8,
    /// The firmware that runs, or that the starter would run. 0: none.
    pub version: u32,
}
impl Here {
    pub const LEN: usize = 22;
    pub fn write(&self) -> [u8; Self::LEN] {
        let mut b = [0; Self::LEN];
        b[..8].copy_from_slice(&self.yours);
        b[8..16].copy_from_slice(&self.mine);
        (b[16], b[17]) = (self.who, self.chip);
        b[18..].copy_from_slice(&self.version.to_le_bytes());
        b
    }
    pub fn read(d: &[u8]) -> Option<Self> {
        let d: &[u8; Self::LEN] = d.try_into().ok()?;
        let (yours, mine) = (d[..8].try_into().ok()?, d[8..16].try_into().ok()?);
        Some(Self { yours, mine, who: d[16], chip: d[17], version: u32::from_le_bytes([d[18], d[19], d[20], d[21]]) })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn versions_grow() {
        let v = |s| version_number(s).unwrap();
        assert!(v("1.7.1") > v("1.7.0") && v("1.10.0") > v("1.9.65535") && v("2.0.0") > v("1.255.0"));
        assert_eq!(version_parts(v("1.7.1")), (1, 7, 1));
        for bad in ["", "1.7", "1.7.1.0", "1.7.x", "256.0.0", "1.256.0", "1.0.65536", "1.7.1-dev", "-1.0.0"] {
            assert_eq!(version_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_header_is_read_as_it_was_written_and_nothing_else_is() {
        let h = Header { chip: CHIP_RP2350, version: 7, len: BODY + 1000 };
        let good = h.write();
        assert_eq!(Header::read(&good), Some(h));
        assert_eq!(Header::read(&good[..255]), None);
        // Each byte of the header counts. The version and the length can have other values.
        for at in SIGNATURE..BODY {
            let mut b = good;
            b[at] ^= 0x80;
            assert_ne!(Header::read(&b), Some(h), "byte {at}");
        }
        for len in [0, 8, (MAX_IMAGE - BODY + 1) as u32, u32::MAX] {
            let mut b = good;
            b[80..84].copy_from_slice(&len.to_le_bytes());
            assert_eq!(Header::read(&b), None, "{len}");
        }
        assert_eq!(Header::read(&[0xFF; BODY]), None, "empty flash");
    }

    #[test]
    fn a_block_with_one_wrong_bit_is_refused() {
        assert_eq!(crc32([b"1234", b"56789"]), 0xCBF4_3926, "the check value of CRC-32");
        let mut b = [0; crate::MAX_DATA];
        let n = block(513, &[7; BLOCK_LEN], &mut b);
        assert_eq!(n, crate::MAX_DATA);
        assert_eq!(read_block(&b[..n]), Some((513, &[7u8; BLOCK_LEN][..])));
        for bit in 0..n * 8 {
            let mut bad = b;
            bad[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(read_block(&bad), None, "bit {bit}");
        }
        assert_eq!(read_block(&b[..6]), None);
        assert_eq!(read_block(&[]), None);
    }

    #[test]
    fn the_usb_serial_number_has_the_random_value() {
        let n = [0, 1, 0x9A, 0xBC, 0xDE, 0xF0, 0x7F, 0xFF];
        let s = shown_serial(&n);
        let s = core::str::from_utf8(&s).unwrap();
        assert_eq!((s, read_serial(s)), ("TK-00019ABCDEF07FFF", Some(n)));
        for bad in [
            "1",
            "",
            "TK-",
            "TK-00019ABCDEF07FF",
            "TK-00019ABCDEF07FFF0",
            "TK-00019abcdef07fff",
            "XX-00019ABCDEF07FFF",
            "TK-00019ABCDEF07FÄ",
        ] {
            assert_eq!(read_serial(bad), None, "{bad}");
        }
    }

    #[test]
    fn here_goes_there_and_back() {
        let h = Here { yours: [1; 8], mine: [2; 8], who: WHO_STARTER, chip: CHIP_RP2040, version: 0x0107_0001 };
        assert_eq!(Here::read(&h.write()), Some(h));
        assert_eq!(Here::read(&h.write()[..21]), None);
    }
}
