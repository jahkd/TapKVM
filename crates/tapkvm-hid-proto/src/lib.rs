//! The TapKVM HID bridge protocol, version 1 (DECISIONS.md D72), shared by the
//! server (`tapkvm-server/src/kvm/adapter.rs`) and the bridge firmware
//! (`firmware/tapkvm-hid-bridge`), so the two can't drift apart.
//!
//! A bridge is a small microcontroller board that plugs into the HDMI source's
//! USB port as a keyboard and two mice (one absolute, one relative), and takes
//! its orders from TapKVM over a serial line.
//!
//! ```text
//! frame:  58 56   type   length   data…   sum
//!         "XV"    1 byte 1 byte   0–32    all previous bytes added, modulo 256
//! ```
//!
//! | Type | Direction | Data |
//! |---|---|---|
//! | `0x01` keyboard | server → bridge | the 8-byte boot keyboard report |
//! | `0x02` absolute mouse | server → bridge | buttons, X u16 LE, Y u16 LE (0..=32767), wheel |
//! | `0x03` relative mouse | server → bridge | buttons, dx, dy, wheel |
//! | `0x04` media key | server → bridge | usage of the consumer page, u16 LE, 0 = released. [`LAYOUT_COMPUTER`] only |
//! | `0x10` ping | server → bridge | none |
//! | `0x11` alive | server → bridge | the USB layout that the server wants |
//! | `0x90` pong | bridge → server | protocol version, 1 if the source has configured the USB device; from D246: lock lights of the keyboard, USB layout, number of lost reports |
//!
//! `alive` comes each second (D246). When a bridge knows it and then gets no frame for some
//! seconds, it releases all keys and buttons. An older bridge ignores this type, and an older
//! server reads only the first two bytes of a pong. So the version is still 1.
//!
//! The data of the three report types is the USB HID report unchanged, for the
//! report descriptors below (the same ones the board's own USB gadget uses). A bridge
//! has all three on one USB interface and puts the report ID before the data (D241).
//!
//! `no_std`, no allocation: it builds for the microcontroller as it is.
#![no_std]

pub mod update;

pub const HEAD: [u8; 2] = [0x58, 0x56];
pub const T_KEYBOARD: u8 = 0x01;
pub const T_MOUSE_ABS: u8 = 0x02;
pub const T_MOUSE_REL: u8 = 0x03;
pub const T_MEDIA: u8 = 0x04;
pub const T_PING: u8 = 0x10;
pub const T_ALIVE: u8 = 0x11;
pub const T_PONG: u8 = 0x90;
pub const VERSION: u8 = 1;
/// One interface with [`BRIDGE_DESC`]: for a DVR and all other devices. A bridge starts with it.
pub const LAYOUT_DEVICE: u8 = 0;
/// The keyboard and each mouse on their own interface. An old Linux makes one mouse of the two on
/// [`LAYOUT_DEVICE`], and the clicks of the relative one get lost (D254).
pub const LAYOUT_RELATIVE: u8 = 2;
/// A boot keyboard on its own interface (a BIOS needs that), and [`POINTERS_DESC`] on a second one.
pub const LAYOUT_COMPUTER: u8 = 1;
/// Line speed of a bridge wired to serial pins (8 data bits, no parity, 1 stop bit).
pub const BAUD: u32 = 115_200;
/// Longest data field a frame may carry.
pub const MAX_DATA: usize = 32;
/// Longest whole frame.
pub const MAX_FRAME: usize = MAX_DATA + 5;

/// Standard boot keyboard: modifiers, reserved, 6 keys; 5 LED outputs.
pub const KEYBOARD_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
    0x95, 0x01, 0x75, 0x08, 0x81, 0x03, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03,
    0x91, 0x03, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xc0,
];
/// Relative mouse: 3 buttons, dx, dy, wheel (4 bytes).
pub const MOUSE_REL_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
    0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f,
    0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xc0, 0xc0,
];
/// Absolute pointer: 3 buttons, X and Y 0..=32767, wheel (6 bytes).
pub const MOUSE_ABS_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
    0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xff, 0x7f, 0x75,
    0x10, 0x95, 0x02, 0x81, 0x02, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xc0, 0xc0,
];

/// The keyboard of [`LAYOUT_COMPUTER`]: the same 8 bytes, with every key of the keyboard page.
pub const BOOT_KEYBOARD_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
    0x95, 0x01, 0x75, 0x08, 0x81, 0x03, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03,
    0x91, 0x03, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0xff, 0x00, 0x05, 0x07, 0x19, 0x00, 0x2a, 0xff, 0x00, 0x81, 0x00, 0xc0,
];
/// Both mice with 5 buttons (report IDs 2 and 3), and the media keys (4), for [`LAYOUT_COMPUTER`].
pub const POINTERS_DESC: &[u8] = &[
    // Absolute mouse.
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x02, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01,
    0x95, 0x05, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x03, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xff,
    0x7f, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xc0, 0xc0,
    // Relative mouse.
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x03, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01,
    0x95, 0x05, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x03, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81,
    0x25, 0x7f, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xc0, 0xc0, // Media keys: one usage of the consumer page.
    0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0x85, 0x04, 0x15, 0x00, 0x26, 0xff, 0x03, 0x19, 0x00, 0x2a, 0xff, 0x03, 0x75, 0x10, 0x95, 0x01,
    0x81, 0x00, 0xc0,
];

/// The number (report ID) of the report that a type carries, on the USB interfaces of a bridge.
/// The keyboard of [`LAYOUT_COMPUTER`] has none.
pub const fn report_id(kind: u8) -> Option<u8> {
    match kind {
        T_KEYBOARD => Some(1),
        T_MOUSE_ABS => Some(2),
        T_MOUSE_REL => Some(3),
        T_MEDIA => Some(4),
        _ => None,
    }
}

const BRIDGE_LEN: usize = KEYBOARD_DESC.len() + MOUSE_ABS_DESC.len() + MOUSE_REL_DESC.len() + 3 * 2;
/// The keyboard and both mice on one interface (D241): the three descriptors above, each with
/// its report ID (`0x85, n`) after the start of its application collection.
pub const BRIDGE_DESC: &[u8] = &bridge_desc();
const fn bridge_desc() -> [u8; BRIDGE_LEN] {
    /// Usage page, usage and collection: 2 bytes each.
    const START: usize = 6;
    let parts = [KEYBOARD_DESC, MOUSE_ABS_DESC, MOUSE_REL_DESC];
    let (mut out, mut at, mut p) = ([0; BRIDGE_LEN], 0, 0);
    while p < parts.len() {
        let mut i = 0;
        while i < parts[p].len() {
            if i == START {
                out[at] = 0x85;
                out[at + 1] = p as u8 + 1;
                at += 2;
            }
            out[at] = parts[p][i];
            at += 1;
            i += 1;
        }
        p += 1;
    }
    out
}

/// Length of the report a type carries; `None` for types that aren't reports.
pub const fn report_len(kind: u8) -> Option<usize> {
    match kind {
        T_KEYBOARD => Some(8),
        T_MOUSE_ABS => Some(6),
        T_MOUSE_REL => Some(4),
        T_MEDIA => Some(2),
        _ => None,
    }
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b))
}

/// Write one frame into `out`; returns its length (0 if `data` is too long
/// or `out` too short).
pub fn encode(kind: u8, data: &[u8], out: &mut [u8]) -> usize {
    let n = data.len() + 5;
    if data.len() > MAX_DATA || out.len() < n {
        return 0;
    }
    out[0] = HEAD[0];
    out[1] = HEAD[1];
    out[2] = kind;
    out[3] = data.len() as u8;
    out[4..4 + data.len()].copy_from_slice(data);
    out[n - 1] = sum(&out[..n - 1]);
    n
}

/// Finds frames in a byte stream, one byte at a time. Noise between frames, a
/// wrong sum or an over-long length field are skipped: the parser looks for
/// the next `58 56` and carries on.
pub struct Parser {
    buf: [u8; MAX_FRAME],
    len: usize,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub const fn new() -> Self {
        Self { buf: [0; MAX_FRAME], len: 0 }
    }

    /// Feed one byte. Returns `(type, data)` when it completes a valid frame.
    pub fn push(&mut self, b: u8) -> Option<(u8, &[u8])> {
        match self.len {
            0 => {
                if b == HEAD[0] {
                    self.buf[0] = b;
                    self.len = 1;
                }
                return None;
            }
            1 => {
                if b == HEAD[1] {
                    self.buf[1] = b;
                    self.len = 2;
                } else {
                    // "58 58 56": the second 58 may start the real frame.
                    self.len = (b == HEAD[0]) as usize;
                }
                return None;
            }
            _ => {}
        }
        self.buf[self.len] = b;
        self.len += 1;
        if self.len == 4 && self.buf[3] as usize > MAX_DATA {
            self.len = 0;
            return None;
        }
        if self.len < 4 {
            return None;
        }
        let total = self.buf[3] as usize + 5;
        if self.len < total {
            return None;
        }
        self.len = 0;
        if sum(&self.buf[..total - 1]) != self.buf[total - 1] {
            return None;
        }
        Some((self.buf[2], &self.buf[4..total - 1]))
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut b = [0u8; MAX_FRAME];
        let n = encode(kind, data, &mut b);
        b[..n].to_vec()
    }

    fn feed(p: &mut Parser, bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
        bytes.iter().filter_map(|b| p.push(*b).map(|(k, d)| (k, d.to_vec()))).collect()
    }

    #[test]
    fn frames_round_trip() {
        assert_eq!(frame(T_PING, &[]), [0x58, 0x56, 0x10, 0x00, 0xBE]);
        let kb = [0x02, 0, 0x04, 0, 0, 0, 0, 0];
        let f = frame(T_KEYBOARD, &kb);
        assert_eq!(f.len(), 13);
        let mut p = Parser::new();
        assert_eq!(feed(&mut p, &f), [(T_KEYBOARD, kb.to_vec())]);
        // Several frames back to back, of every type.
        let mut stream = Vec::new();
        for (k, d) in
            [(T_MOUSE_ABS, &[1u8, 0xFF, 0x3F, 0, 0x40, 0][..]), (T_MOUSE_REL, &[0, 1, 0xFF, 0]), (T_PING, &[]), (T_PONG, &[VERSION, 1])]
        {
            stream.extend(frame(k, d));
        }
        let got = feed(&mut p, &stream);
        assert_eq!(got.len(), 4);
        assert_eq!(got[0], (T_MOUSE_ABS, [1u8, 0xFF, 0x3F, 0, 0x40, 0].to_vec()));
        assert_eq!(got[3], (T_PONG, [VERSION, 1].to_vec()));
    }

    #[test]
    fn noise_and_damage_are_skipped() {
        let good = frame(T_KEYBOARD, &[0; 8]);
        let mut p = Parser::new();
        // Line noise, a lone header byte, a doubled first header byte.
        let mut s = std::vec![0x00, 0xFF, 0x58, 0x00, 0x58];
        s.extend(&good);
        assert_eq!(feed(&mut p, &s).len(), 1);
        // A flipped bit: dropped, and the next frame still arrives.
        let mut bad = good.clone();
        bad[6] ^= 0x10;
        let mut s = bad;
        s.extend(&good);
        assert_eq!(feed(&mut p, &s).len(), 1);
        // A length that can't be real doesn't make the parser wait for 250 bytes.
        let mut s = std::vec![0x58, 0x56, 0x01, 0xFA];
        s.extend(&good);
        assert_eq!(feed(&mut p, &s).len(), 1);
        // A frame cut short, then silence, then a good one: at most the good one after is lost.
        let mut s = good[..7].to_vec();
        s.extend(&good);
        s.extend(&good);
        assert!(!feed(&mut p, &s).is_empty());
    }

    #[test]
    fn limits() {
        let mut out = [0u8; MAX_FRAME];
        assert_eq!(encode(T_KEYBOARD, &[0; MAX_DATA], &mut out), MAX_FRAME);
        assert_eq!(encode(T_KEYBOARD, &[0; MAX_DATA + 1], &mut out), 0, "too long");
        assert_eq!(encode(T_KEYBOARD, &[0; 8], &mut out[..12]), 0, "buffer too short");
        assert_eq!(
            (report_len(T_KEYBOARD), report_len(T_MOUSE_ABS), report_len(T_MOUSE_REL), report_len(T_PING)),
            (Some(8), Some(6), Some(4), None)
        );
    }

    /// Each descriptor describes exactly the report length the protocol carries.
    #[test]
    fn descriptors_match_report_lengths() {
        // Sum of (report size × report count) over Input items (0x81), in bits.
        fn input_bits(d: &[u8]) -> usize {
            let (mut size, mut count, mut bits, mut i) = (0usize, 0usize, 0usize, 0usize);
            while i < d.len() {
                let (tag, n) = (d[i] & 0xFC, (d[i] & 3) as usize);
                let n = if n == 3 { 4 } else { n };
                let v = d[i + 1..i + 1 + n].iter().rev().fold(0usize, |a, b| (a << 8) | *b as usize);
                match tag {
                    0x74 => size = v,
                    0x94 => count = v,
                    0x80 => bits += size * count,
                    _ => {}
                }
                i += 1 + n;
            }
            bits
        }
        assert_eq!(input_bits(KEYBOARD_DESC), 8 * 8);
        assert_eq!(input_bits(MOUSE_ABS_DESC), 6 * 8);
        assert_eq!(input_bits(MOUSE_REL_DESC), 4 * 8);
        assert_eq!(input_bits(BOOT_KEYBOARD_DESC), 8 * 8, "a BIOS reads these 8 bytes without the descriptor");
        assert_eq!(input_bits(POINTERS_DESC), (6 + 4 + 2) * 8);
    }
}
