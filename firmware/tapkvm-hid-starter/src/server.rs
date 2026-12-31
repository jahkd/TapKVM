//! The updater of the server against this starter: the same code as in the server, with the signed
//! firmware of the package and the release keys.
use std::io::{ErrorKind, Read, Result as Io, Write};
use std::sync::atomic::{AtomicU8, Ordering};

use super::tests::{Fake, image, key};
use super::*;

#[allow(dead_code)] // the test uses only the update
#[path = "../../../crates/tapkvm-server/src/kvm/firmware.rs"]
mod firmware;
/// The one function that the updater has from the server's adapters.
mod adapter {
    pub mod bridge {
        pub fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
            let mut out = [0; crate::proto::MAX_FRAME];
            let n = crate::proto::encode(kind, data, &mut out);
            out[..n].to_vec()
        }
    }
}

/// A Pico on a serial line: this starter, and a firmware that only knows the way to it.
struct Pico {
    chip: u8,
    flash: Fake,
    starter: Option<Receiver<'static, Fake>>,
    /// The starter started by itself: with no question, the firmware runs after [`LISTEN_MS`].
    starts: Option<std::time::Instant>,
    parser: proto::Parser,
    asked: u8,
    back: Vec<u8>,
    /// Each byte to the Pico with this number is wrong.
    noise: usize,
    bytes: usize,
}
impl Pico {
    fn new(chip: u8, flash: &Fake) -> Self {
        Self {
            chip,
            flash: flash.clone(),
            starter: None,
            starts: None,
            parser: proto::Parser::new(),
            asked: 0,
            back: vec![],
            noise: usize::MAX,
            bytes: 0,
        }
    }
    fn newest(&self) -> Option<Good> {
        load(&self.flash, self.chip, &KEYS, &mut vec![0; MAX_IMAGE])
    }
    fn byte(&mut self, b: u8) {
        self.asked = self.asked.wrapping_add(1);
        let nonce = [self.asked; 8];
        let over = self.starts.is_some_and(|t| t.elapsed().as_millis() >= LISTEN_MS.into());
        if over && self.starter.as_ref().is_some_and(|s| !s.asked()) {
            (self.starter, self.starts) = (None, None);
        }
        if let Some(s) = &mut self.starter {
            let back = &mut self.back;
            if s.byte(0, b, || nonce, |f| back.extend(f)).restart {
                self.receive();
                self.starts = Some(std::time::Instant::now());
            }
            return;
        }
        let Some((kind, d)) = self.parser.push(b).map(|(k, d)| (k, d.to_vec())) else { return };
        match kind {
            T_ASK => {
                let version = self.newest().map_or(0, |g| g.version);
                let h = Here { yours: d[..].try_into().unwrap(), mine: nonce, who: WHO_FIRMWARE, chip: self.chip, version };
                self.back.extend(adapter::bridge::frame(T_HERE, &h.write()));
            }
            T_GO => {
                self.back.extend(adapter::bridge::frame(T_RESULT, &[T_GO, OK, 0, 0, 0, 0]));
                self.receive();
            }
            proto::T_PING => self.back.extend(adapter::bridge::frame(proto::T_PONG, &[1, 1, 0])),
            _ => {}
        }
    }
    fn receive(&mut self) {
        let ram = Box::leak(vec![0; MAX_IMAGE].into_boxed_slice());
        self.starter = Some(Receiver::new(self.flash.clone(), ram, self.chip, &KEYS, self.newest(), 0));
    }
}
impl Read for Pico {
    fn read(&mut self, out: &mut [u8]) -> Io<usize> {
        let n = out.len().min(self.back.len());
        if n == 0 {
            return Err(ErrorKind::WouldBlock.into());
        }
        out[..n].copy_from_slice(&self.back[..n]);
        self.back.drain(..n);
        Ok(n)
    }
}
impl Write for Pico {
    fn write(&mut self, bytes: &[u8]) -> Io<usize> {
        for b in bytes {
            self.bytes += 1;
            self.byte(if self.bytes.is_multiple_of(self.noise) { b ^ 0x10 } else { *b });
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> Io<()> {
        Ok(())
    }
}

fn update(p: &mut Pico) -> Result<firmware::Programs, String> {
    fn random() -> Nonce {
        static N: AtomicU8 = AtomicU8::new(1);
        [N.fetch_add(1, Ordering::Relaxed); 8]
    }
    firmware::Talk::new(p, random).update(&AtomicU8::new(0))
}

/// The files of the package have a signature that the starter's keys accept, for each chip.
#[test]
fn the_server_updates_this_starter_with_the_packaged_firmware() {
    for chip in [CHIP_RP2040, CHIP_RP2350] {
        for noise in [usize::MAX, 4999] {
            let flash = Fake::new(&[], &[]);
            let mut p = Pico::new(chip, &flash);
            p.noise = noise;
            assert_eq!(update(&mut p).unwrap().version, Some(firmware::packaged()), "chip {chip}, noise {noise}");
            assert!(p.starter.is_none(), "the firmware runs");
            // Once more: the other place gets it, and the first one is empty after that.
            let before = p.newest().unwrap();
            assert_eq!(update(&mut p).unwrap().version, Some(firmware::packaged()));
            assert_eq!(p.newest().unwrap(), Good { slot: before.slot.other(), ..before });
        }
    }
}

/// Firmware with another signature does not count as installed.
#[test]
fn a_program_with_another_signature_does_not_stop_an_update() {
    let flash = Fake::new(&image(&key(7), CHIP_RP2040, "9.0.0", 5000, 1), &[]);
    let mut p = Pico::new(CHIP_RP2040, &flash);
    assert_eq!(p.newest(), None);
    assert_eq!(update(&mut p).unwrap().version, Some(firmware::packaged()));
}
