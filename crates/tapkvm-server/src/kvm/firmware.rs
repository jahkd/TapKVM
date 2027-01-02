//! New firmware for a Pico over the serial line, and its way to the USB drive (DECISIONS.md D248).
//! The protocol is in `tapkvm_hid_proto::update`, the other side in `firmware/`.
//!
//! The firmware is the one that this program carries, or the one of the newest release at GitHub
//! after its checks (`firmware_github.rs`, D275). A person gives no file, path or address. The starter program on the Pico checks the signature, the chip and the version again.
//!
//! The writer thread runs this, because it owns the port: no report gets between two frames.

use std::io::{Error, ErrorKind, Read, Result as Io, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use tapkvm_hid_proto::{MAX_DATA, Parser, T_PING, T_PONG, update::*};

use super::adapter::bridge::frame;

/// The signed firmware for each chip (`scripts/build-firmware.sh --sign`).
const IMAGES: [&[u8]; 2] =
    [include_bytes!("../../../../firmware/signed/pico.bin"), include_bytes!("../../../../firmware/signed/pico2.bin")];

/// The packaged firmware for a chip.
fn image(chip: u8) -> Option<(Header, &'static [u8])> {
    IMAGES.iter().find_map(|i| Header::read(i).filter(|h| h.chip == chip).map(|h| (h, *i)))
}
/// The version of the packaged firmware, the same for each chip.
pub fn packaged() -> String {
    image(CHIP_RP2040).map(|(h, _)| text(h.version)).unwrap_or_default()
}
fn text(version: u32) -> String {
    let (a, b, c) = version_parts(version);
    format!("{a}.{b}.{c}")
}

/// What an administrator asks for. Nothing here starts by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    /// Which firmware is on the Pico? Changes nothing.
    Check,
    /// Install the packaged firmware.
    Update,
    /// Install the firmware of the newest release at GitHub (D275).
    Newest,
    /// Open the USB drive of a Pico that is in a USB port of this board.
    Bootsel,
}

/// Checked firmware for [`Job::Newest`].
pub type Image = Option<std::sync::Arc<[u8]>>;

/// What the Pico says about its programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Programs {
    /// "Pico" or "Pico 2".
    pub board: &'static str,
    /// `None`: the starter has no firmware that it may run.
    pub version: Option<String>,
}
impl From<Here> for Programs {
    fn from(h: Here) -> Self {
        let board = if h.chip == CHIP_RP2350 { "Pico 2" } else { "Pico" };
        Self { board, version: (h.version != 0).then(|| text(h.version)) }
    }
}

const NO_ANSWER: &str = "The Pico gave no answer, so TapKVM changed nothing. An update needs the return wire too: connect GP0 of the Pico (pin 1) to the RX pin of this board. On a Raspberry Pi, this is GPIO15 (pin 10). Then try again.";
const NO_STARTER: &str = "The adapter answers, but its firmware is from before 1.7.1 or is not for a Pico, and it cannot take an update over the wires. For a Pico, copy the .uf2 file of the release to it one time with the BOOTSEL button. After that, TapKVM can update it.";
const NOT_HERE: &str = "TapKVM cannot see this Pico on a USB port of this board, so it did not open the USB drive. Unplug the USB cable of the Pico from the source, plug it into this board, and try again. The Pico works as before after 30 seconds.";

/// How long one answer can take, and how often TapKVM asks again.
const ANSWER: Duration = Duration::from_millis(if cfg!(test) { 60 } else { 400 });
const TRIES: usize = 5;
/// The check of the signature and the write to the flash.
const WRITE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 20 });
/// A restart, with the check of the signature.
const RESTART: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 10_000 });

/// The conversation with the Pico.
pub struct Talk<'a, P> {
    port: &'a mut P,
    parser: Parser,
    random: fn() -> Nonce,
    /// The Pico's random value of now.
    nonce: Nonce,
}

impl<'a, P: Read + Write> Talk<'a, P> {
    pub fn new(port: &'a mut P, random: fn() -> Nonce) -> Self {
        Self { port, parser: Parser::new(), random, nonce: Nonce::default() }
    }

    fn send(&mut self, kind: u8, data: &[u8]) -> Io<()> {
        let (bytes, start, mut at) = (frame(kind, data), Instant::now(), 0);
        while at < bytes.len() {
            match self.port.write(&bytes[at..]) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => at += n,
                Err(e) if e.kind() == ErrorKind::WouldBlock && start.elapsed() < Duration::from_secs(1) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Read until `want` takes a frame. `None`: nothing for it came in this time.
    fn wait<T>(&mut self, time: Duration, want: impl Fn(u8, &[u8]) -> Option<T>) -> Io<Option<T>> {
        let (start, mut buf) = (Instant::now(), [0u8; 64]);
        while start.elapsed() < time {
            let n = match self.port.read(&mut buf) {
                Ok(n) => n,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => 0,
                Err(e) => return Err(e),
            };
            for b in &buf[..n] {
                if let Some(t) = self.parser.push(*b).and_then(|(k, d)| want(k, d)) {
                    return Ok(Some(t));
                }
            }
            if n == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(None)
    }

    /// Who is there? The answer must have the random value of this question, so an old recording
    /// or an echo of a loose wire is no answer.
    fn ask(&mut self) -> Io<Option<Here>> {
        let mine = (self.random)();
        self.send(T_ASK, &mine)?;
        let here = self.wait(ANSWER, |k, d| Here::read(d).filter(|h| k == T_HERE && h.yours == mine))?;
        if let Some(h) = here {
            self.nonce = h.mine;
        }
        Ok(here)
    }
    /// Ask until the answer is good, for this time.
    fn ask_until(&mut self, time: Duration, good: impl Fn(&Here) -> bool) -> Io<Option<Here>> {
        let start = Instant::now();
        loop {
            match self.ask()? {
                Some(h) if good(&h) => return Ok(Some(h)),
                _ if start.elapsed() >= time => return Ok(None),
                // A restart: nobody listens for a moment.
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    /// A command, and its status and number. `None`: no confirmation came.
    fn tell(&mut self, kind: u8, data: &[u8], time: Duration) -> Io<Option<(u8, u32)>> {
        self.send(kind, data)?;
        self.wait(time, |k, d| match d {
            [of, status, a, b, c, e] if k == T_RESULT && *of == kind => Some((*status, u32::from_le_bytes([*a, *b, *c, *e]))),
            _ => None,
        })
    }
    fn command(&mut self, kind: u8, more: &[u8], time: Duration) -> Io<Option<(u8, u32)>> {
        self.tell(kind, &[&self.nonce[..], more].concat(), time)
    }

    /// The programs on the Pico.
    pub fn programs(&mut self) -> Result<Programs, String> {
        self.let_go().map(Programs::from)
    }

    /// Wait until the firmware runs. Only the firmware answers a ping, and the starter ignores it.
    fn firmware_runs(&mut self) -> Result<bool, String> {
        let start = Instant::now();
        while start.elapsed() < RESTART {
            self.send(T_PING, &[]).map_err(fault)?;
            if self.wait(ANSWER, |k, _| (k == T_PONG).then_some(())).map_err(fault)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// [`Talk::first_answer`]. If the starter answers and has a firmware, that one runs again.
    fn let_go(&mut self) -> Result<Here, String> {
        let here = self.first_answer()?;
        if here.who == WHO_FIRMWARE || here.version == 0 {
            return Ok(here);
        }
        let _ = self.command(T_RUN, &[], ANSWER);
        self.firmware_runs()?;
        self.first_answer()
    }

    fn first_answer(&mut self) -> Result<Here, String> {
        if let Some(h) = self.ask_until(ANSWER * 2, |_| true).map_err(fault)? {
            return Ok(h);
        }
        self.send(T_PING, &[]).map_err(fault)?;
        let old = self.wait(ANSWER, |k, _| (k == T_PONG).then_some(())).map_err(fault)?;
        Err(if old.is_some() { NO_STARTER } else { NO_ANSWER }.into())
    }

    /// Install the packaged firmware. `percent` shows how far it is.
    pub fn update(&mut self, percent: &AtomicU8) -> Result<Programs, String> {
        percent.store(0, Ordering::Relaxed);
        let here = self.first_answer()?;
        let (h, image) = image(here.chip).ok_or("TapKVM has no firmware for the chip of this board, so it changed nothing.")?;
        self.install(here, h, image, percent)
    }

    /// Install this firmware. `firmware_github.rs` checked its signature, and the Pico does too.
    pub fn update_to(&mut self, image: &[u8], percent: &AtomicU8) -> Result<Programs, String> {
        percent.store(0, Ordering::Relaxed);
        let here = self.first_answer()?;
        let h = Header::read(image)
            .filter(|h| h.chip == here.chip && h.len == image.len())
            .ok_or("This firmware is not for the chip of this board, so TapKVM changed nothing.")?;
        self.install(here, h, image, percent)
    }

    fn install(&mut self, here: Here, h: Header, image: &[u8], percent: &AtomicU8) -> Result<Programs, String> {
        if h.version < here.version {
            return Err(format!(
                "The Pico has the newer firmware {}, and this one is {}, so nothing was changed.",
                text(here.version),
                text(h.version)
            ));
        }
        if here.who == WHO_FIRMWARE {
            // No confirmation is no failure: the Pico can be on its way already.
            if let Some((status, _)) = self.command(T_GO, &[], ANSWER).map_err(fault)?
                && status != OK
            {
                return Err(why(status));
            }
            self.ask_until(RESTART, |h| h.who == WHO_STARTER)
                .map_err(fault)?
                .ok_or("The Pico did not start its update program. Its old firmware is still there. Try again.")?;
        }
        let r = self.transfer(h, image, percent);
        if r.is_err() {
            // The old firmware runs again at once, and not after the starter's 30 seconds.
            let _ = self.ask();
        }
        let _ = self.command(T_RUN, &[], ANSWER);
        r?;
        // Not a question at once: it would hold the starter, which listens for a moment first.
        self.firmware_runs()?;
        let new = self.ask_until(ANSWER * 3, |n| n.who == WHO_FIRMWARE && n.version == h.version).map_err(fault)?;
        percent.store(100, Ordering::Relaxed);
        new.map(Programs::from).ok_or_else(|| {
            "The new firmware is on the Pico, but it gives no answer. Unplug the USB cable of the Pico for a moment, then test the adapter.".into()
        })
    }

    fn transfer(&mut self, h: Header, image: &[u8], percent: &AtomicU8) -> Result<(), String> {
        const LOST: &str =
            "The connection to the Pico broke during the update. Its old firmware is still there. Check the wires and try again.";
        let begin = [h.version.to_le_bytes(), (h.len as u32).to_le_bytes()].concat();
        match self.again(|t| t.command(T_BEGIN, &begin, ANSWER))?.ok_or(LOST)? {
            (OK, _) => {}
            (status, _) => return Err(why(status)),
        }
        let count = h.len.div_ceil(BLOCK_LEN);
        let (mut next, mut bad) = (0, 0);
        while next < count {
            let mut data = [0; MAX_DATA];
            let part = &image[next * BLOCK_LEN..h.len.min((next + 1) * BLOCK_LEN)];
            let len = block(next as u16, part, &mut data);
            match self.tell(T_BLOCK, &data[..len], ANSWER).map_err(fault)? {
                Some((OK, n)) if n as usize == next => (next, bad) = (next + 1, 0),
                // The Pico waits for another block: a confirmation got lost.
                Some((E_ORDER, n)) if (n as usize).abs_diff(next) == 1 => (next, bad) = (n as usize, bad + 1),
                Some((E_NONCE, _)) => return Err(LOST.into()),
                _ => bad += 1,
            }
            if bad > TRIES {
                return Err(LOST.into());
            }
            percent.store((next * 95 / count) as u8, Ordering::Relaxed);
        }
        match self.command(T_END, &[], WRITE).map_err(fault)? {
            Some((OK, _)) => {}
            Some((status, _)) => return Err(why(status)),
            // The confirmation got lost: the version tells how it ended.
            None => {
                let there = self.ask_until(ANSWER * 3, |_| true).map_err(fault)?;
                there.filter(|n| n.who == WHO_STARTER && n.version == h.version).ok_or(LOST)?;
            }
        }
        // The Pico read the new firmware back from its flash and checked it. Now the old one goes.
        // Without a confirmation the old one stays, and the starter still runs the newest one.
        self.command(T_FORGET, &[], WRITE).map_err(fault)?;
        Ok(())
    }

    /// Send a command again when no confirmation comes. Only for commands that do the same twice.
    fn again<T>(&mut self, mut f: impl FnMut(&mut Self) -> Io<Option<T>>) -> Result<Option<T>, String> {
        for _ in 0..TRIES {
            if let Some(t) = f(self).map_err(fault)? {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }

    /// Open the USB drive of a Pico that is in a USB port of this board. The Pico shows a new
    /// random value on its USB port only, and takes the command only with this value: a Pico in
    /// the source shows it to the source, which has no serial line. `usb`: the USB devices of
    /// this board (`/sys/bus/usb/devices`).
    pub fn bootsel(&mut self, usb: &Path) -> Result<Programs, String> {
        let here = self.let_go()?;
        if here.who != WHO_FIRMWARE {
            return Err("The Pico has no firmware that runs. Update its firmware first.".into());
        }
        match self.command(T_SHOW, &[], ANSWER).map_err(fault)? {
            Some((OK, _)) => {}
            Some((status, _)) => return Err(why(status)),
            None => return Err(NO_ANSWER.into()),
        }
        let start = Instant::now();
        let value = loop {
            match shown(usb).as_slice() {
                [one] => break *one,
                [] if start.elapsed() < RESTART => std::thread::sleep(Duration::from_millis(100)),
                [] => return Err(NOT_HERE.into()),
                _ => {
                    return Err(
                        "More than one device shows a value for this, so TapKVM did not open the USB drive. Unplug the other one.".into()
                    );
                }
            }
        };
        match self.tell(T_BOOTSEL, &value, ANSWER).map_err(fault)? {
            Some((OK, _)) => Ok(here.into()),
            Some((status, _)) => Err(why(status)),
            None => Err("The Pico did not confirm the command. Look for its USB drive, or try again after 30 seconds.".into()),
        }
    }
}

/// The random values that Picos in the USB ports of this board show.
fn shown(usb: &Path) -> Vec<Nonce> {
    let device = |dir: std::path::PathBuf| {
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok().map(|s| s.trim().to_string());
        let ours = read("idVendor")? == "1209" && read("idProduct")? == "0001";
        read_serial(&read("serial")?).filter(|_| ours)
    };
    std::fs::read_dir(usb).into_iter().flatten().flatten().filter_map(|e| device(e.path())).collect()
}

fn fault(e: Error) -> String {
    format!("The serial port failed: {e}. The old firmware is still on the Pico.")
}

fn why(status: u8) -> String {
    match status {
        E_NONCE => "The Pico did not take the command, because it started again in between. Try again.",
        E_OLDER => "The Pico has a newer firmware, so it refused this one.",
        E_SIZE => "The firmware is too large for this Pico, so it refused it.",
        E_REFUSED => "The Pico refused the firmware: its signature, chip or version is wrong. The old firmware is still there.",
        E_FLASH => "The Pico could not store the new firmware. The old firmware is still there. If this happens again, replace the Pico.",
        _ => "The Pico did not get the whole firmware. The old firmware is still there. Try again.",
    }
    .into()
}

#[cfg(test)]
#[path = "firmware_tests.rs"]
mod tests;
