//! What the starter program of the TapKVM HID bridge does, the same on every chip (D248).
//!
//! * It runs the newest firmware with a good signature, from the RAM.
//! * It receives new firmware from the serial line. It checks the signature in the RAM, and
//!   only then writes to the flash, in the place that the newest firmware does not use.
//!
//! It never switches USB on, thus the source cannot talk to it. The trait [`Flash`] knows only
//! the two places for firmware: nothing here can name an address of the starter itself.
//!
//! The tests run on a PC: `scripts/build-firmware.sh --check --quick`.
#![cfg_attr(not(test), no_std)]

use ed25519_dalek::{Signature, VerifyingKey};
use tapkvm_hid_proto as proto;
use tapkvm_hid_proto::update::*;

/// The size of the starter's part of the flash.
pub const STARTER_LEN: usize = 128 * 1024;
/// The size of each of the two places for firmware. They come after the starter.
pub const SLOT_LEN: usize = 256 * 1024;
/// After this time without a good frame, the starter runs the firmware, ms.
pub const IDLE_MS: u32 = 30_000;
/// A start listens this long for a server before it runs the firmware, ms. A question in this time
/// keeps the starter here.
pub const LISTEN_MS: u32 = 100;

const _: () = assert!(MAX_IMAGE <= SLOT_LEN);

include!(concat!(env!("OUT_DIR"), "/keys.rs"));

/// Where the image is in the RAM. Its program is at the next multiple of 4096: a vector table
/// needs a multiple of 512.
pub const IMAGE_AT: usize = 0x2000_1000 - BODY;
/// The first RAM address that is not for the image (memory-*.x).
pub const IMAGE_END: usize = 0x2002_1000;
const _: () = assert!(IMAGE_AT + MAX_IMAGE <= IMAGE_END);

/// The two places for firmware.
pub trait Flash {
    /// The first bytes of a place, up to `out`'s length.
    fn read(&self, slot: Slot, out: &mut [u8]);
    /// Erase the whole place.
    fn erase(&mut self, slot: Slot);
    /// Write `data` at `at`. Both are for whole pages of [`PAGE`] bytes.
    fn write(&mut self, slot: Slot, at: usize, data: &[u8]);
}
pub const PAGE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    A,
    B,
}
impl Slot {
    pub fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
    /// From the start of the flash.
    pub const fn offset(self) -> usize {
        STARTER_LEN + SLOT_LEN * self as usize
    }
}

/// Firmware that this chip may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Good {
    pub slot: Slot,
    pub version: u32,
}

/// Is this image for this chip, whole, and signed with one of the keys?
pub fn check(image: &[u8], chip: u8, keys: &[[u8; 32]]) -> Option<Header> {
    let h = Header::read(image)?;
    let signed = image.get(SIGNATURE..h.len)?;
    let signature = Signature::from_bytes(image.first_chunk()?);
    let good = |k: &[u8; 32]| VerifyingKey::from_bytes(k).is_ok_and(|k| k.verify_strict(signed, &signature).is_ok());
    (h.chip == chip && keys.iter().any(good)).then_some(h)
}

/// Find the newest good firmware and copy it to `ram`. The check is on the copy, so what was
/// checked is what runs.
pub fn load(flash: &impl Flash, chip: u8, keys: &[[u8; 32]], ram: &mut [u8]) -> Option<Good> {
    let version = |slot| {
        let mut head = [0; BODY];
        flash.read(slot, &mut head);
        Header::read(&head).map(|h| h.version)
    };
    let (a, b) = (version(Slot::A), version(Slot::B));
    let first = if b > a { Slot::B } else { Slot::A };
    [first, first.other()].into_iter().find_map(|slot| {
        flash.read(slot, ram);
        check(ram, chip, keys).map(|h| Good { slot, version: h.version })
    })
}

/// What the chip does after a frame.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Next {
    /// Start again, to run the newest firmware.
    pub restart: bool,
}

/// The receiver of new firmware.
pub struct Receiver<'a, F: Flash> {
    flash: F,
    ram: &'a mut [u8],
    chip: u8,
    keys: &'a [[u8; 32]],
    /// The firmware that runs after a restart.
    newest: Option<Good>,
    nonce: Option<Nonce>,
    /// The image that comes in: its version, its length, and the bytes that are here.
    coming: Option<(u32, usize, usize)>,
    parser: proto::Parser,
    last_ms: u32,
}

impl<'a, F: Flash> Receiver<'a, F> {
    /// `ram`: [`MAX_IMAGE`] bytes. `newest`: what [`load`] found.
    pub fn new(flash: F, ram: &'a mut [u8], chip: u8, keys: &'a [[u8; 32]], newest: Option<Good>, now: u32) -> Self {
        Self { flash, ram, chip, keys, newest, nonce: None, coming: None, parser: proto::Parser::new(), last_ms: now }
    }

    /// Did a server speak to this starter since `now` of [`Receiver::new`]?
    pub fn asked(&self) -> bool {
        self.nonce.is_some()
    }

    /// One byte from the serial line. `random` gives a new value for each question, and `write`
    /// sends a whole frame.
    pub fn byte(&mut self, now: u32, byte: u8, random: impl FnOnce() -> Nonce, mut write: impl FnMut(&[u8])) -> Next {
        let Some((kind, data)) = self.parser.push(byte) else { return Next::default() };
        let mut copy = [0; proto::MAX_DATA];
        copy[..data.len()].copy_from_slice(data);
        let data = &copy[..data.len()];
        let mut send = |kind: u8, data: &[u8]| {
            let mut frame = [0; proto::MAX_FRAME];
            let n = proto::encode(kind, data, &mut frame);
            write(&frame[..n]);
        };
        if kind == T_ASK {
            let Ok(yours) = Nonce::try_from(data) else { return Next::default() };
            let mine = random();
            (self.nonce, self.coming, self.last_ms) = (Some(mine), None, now);
            let version = self.newest.map_or(0, |g| g.version);
            send(T_HERE, &Here { yours, mine, who: WHO_STARTER, chip: self.chip, version }.write());
            return Next::default();
        }
        let (status, number) = match kind {
            T_BLOCK => self.block(data),
            T_BEGIN | T_END | T_FORGET | T_RUN => match (data.split_first_chunk::<8>(), self.nonce) {
                (Some((n, rest)), Some(mine)) if *n == mine => match kind {
                    T_BEGIN => self.begin(rest),
                    T_END => (self.end(), 0),
                    T_FORGET => (self.forget(), 0),
                    _ => (OK, 0),
                },
                _ => (E_NONCE, 0),
            },
            _ => return Next::default(), // reports and signs of life of the server
        };
        self.last_ms = now;
        let n = number.to_le_bytes();
        send(T_RESULT, &[kind, status, n[0], n[1], n[2], n[3]]);
        Next { restart: kind == T_RUN && status == OK }
    }

    /// Nobody speaks to the starter any more: the old firmware runs again. With no firmware, the
    /// starter waits for ever.
    pub fn given_up(&self, now: u32) -> bool {
        self.newest.is_some() && now.wrapping_sub(self.last_ms) >= IDLE_MS
    }

    fn begin(&mut self, data: &[u8]) -> (u8, u32) {
        self.coming = None;
        let Ok([v0, v1, v2, v3, l0, l1, l2, l3]) = <[u8; 8]>::try_from(data) else { return (E_DAMAGED, 0) };
        let (version, len) = (u32::from_le_bytes([v0, v1, v2, v3]), u32::from_le_bytes([l0, l1, l2, l3]) as usize);
        if let Some(g) = self.newest
            && version < g.version
        {
            return (E_OLDER, g.version);
        }
        if len <= BODY || len > self.ram.len().min(MAX_IMAGE) {
            return (E_SIZE, self.ram.len().min(MAX_IMAGE) as u32);
        }
        self.coming = Some((version, len, 0));
        (OK, 0)
    }

    fn block(&mut self, data: &[u8]) -> (u8, u32) {
        let Some((_, len, have)) = &mut self.coming else { return (E_NONCE, 0) };
        let next = (*have).div_ceil(BLOCK_LEN) as u32;
        let Some((number, data)) = read_block(data) else { return (E_DAMAGED, next) };
        let number = u32::from(number);
        if number + 1 == next {
            return (OK, number); // sent again, because the confirmation was lost
        }
        if number != next {
            return (E_ORDER, next);
        }
        if data.len() != BLOCK_LEN.min(*len - *have) {
            return (E_SIZE, next);
        }
        self.ram[*have..*have + data.len()].copy_from_slice(data);
        *have += data.len();
        (OK, number)
    }

    fn end(&mut self) -> u8 {
        let Some((version, len, have)) = self.coming.take() else { return E_ORDER };
        if have != len {
            return E_ORDER;
        }
        let Some(h) = check(&self.ram[..len], self.chip, self.keys) else { return E_REFUSED };
        // The version that the server named is not signed. The one in the image is.
        if h.version != version || h.len != len || self.newest.is_some_and(|g| h.version < g.version) {
            return E_REFUSED;
        }
        let slot = self.newest.map_or(Slot::A, |g| g.slot.other());
        self.ram[len..len.next_multiple_of(PAGE).min(MAX_IMAGE)].fill(0xFF);
        self.flash.erase(slot);
        // The first page has the header. It comes last: without it, a cut image is no image.
        let end = len.next_multiple_of(PAGE);
        self.flash.write(slot, PAGE, &self.ram[PAGE..end]);
        self.flash.write(slot, 0, &self.ram[..PAGE]);
        self.ram[..end].fill(0);
        self.flash.read(slot, &mut self.ram[..end]);
        if check(&self.ram[..len], self.chip, self.keys) != Some(h) {
            return E_FLASH;
        }
        self.newest = Some(Good { slot, version });
        OK
    }

    /// Remove what is not the newest firmware, so that an older version can never run again.
    fn forget(&mut self) -> u8 {
        let Some(g) = self.newest else { return E_ORDER };
        self.flash.erase(g.slot.other());
        OK
    }
}

#[cfg(test)]
mod server;
#[cfg(test)]
mod tests;
