//! The starter with a flash that can lose power at each step.
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use std::{cell::RefCell, rc::Rc};

const CHIP: u8 = CHIP_RP2040;

pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}
fn trusted() -> [[u8; 32]; 1] {
    [key(1).verifying_key().to_bytes()]
}
fn v(s: &str) -> u32 {
    version_number(s).unwrap()
}
/// A signed image. Its program is `fill`.
pub fn image(signer: &SigningKey, chip: u8, version: &str, size: usize, fill: u8) -> Vec<u8> {
    let mut b = Header { chip, version: v(version), len: BODY + size }.write().to_vec();
    b.resize(BODY + size, fill);
    let s = signer.sign(&b[SIGNATURE..]).to_bytes();
    b[..SIGNATURE].copy_from_slice(&s);
    b
}

/// The two places. `power`: this many page operations work, then the supply is gone.
struct Chip {
    slots: [Vec<u8>; 2],
    power: usize,
    done: usize,
}
#[derive(Clone)]
pub struct Fake(Rc<RefCell<Chip>>);
impl Fake {
    pub fn new(a: &[u8], b: &[u8]) -> Self {
        let place = |i: &[u8]| {
            let mut p = i.to_vec();
            p.resize(SLOT_LEN, 0xFF);
            p
        };
        Self(Rc::new(RefCell::new(Chip { slots: [place(a), place(b)], power: usize::MAX, done: 0 })))
    }
    /// Does the next page operation still have power? The last one is cut in the middle.
    fn page(&self, slot: Slot, at: usize, new: &[u8]) {
        let c = &mut *self.0.borrow_mut();
        let part = match c.done.cmp(&c.power) {
            std::cmp::Ordering::Less => new.len(),
            std::cmp::Ordering::Equal => new.len() / 2,
            std::cmp::Ordering::Greater => 0,
        };
        c.done += 1;
        c.slots[slot as usize][at..at + part].copy_from_slice(&new[..part]);
    }
}
impl Flash for Fake {
    fn read(&self, slot: Slot, out: &mut [u8]) {
        out.copy_from_slice(&self.0.borrow().slots[slot as usize][..out.len()]);
    }
    fn erase(&mut self, slot: Slot) {
        for at in (0..SLOT_LEN).step_by(4096) {
            self.page(slot, at, &[0xFF; 4096]);
        }
    }
    fn write(&mut self, slot: Slot, at: usize, data: &[u8]) {
        assert!(at.is_multiple_of(PAGE) && data.len().is_multiple_of(PAGE) && at + data.len() <= SLOT_LEN, "{at} {}", data.len());
        for (n, p) in data.chunks(PAGE).enumerate() {
            let at = at + n * PAGE;
            assert!(
                self.0.borrow().done > self.0.borrow().power
                    || self.0.borrow().slots[slot as usize][at..at + PAGE].iter().all(|b| *b == 0xFF),
                "not erased"
            );
            self.page(slot, at, p);
        }
    }
}

fn boot(f: &Fake) -> Option<Good> {
    load(f, CHIP, &trusted(), &mut vec![0; MAX_IMAGE])
}

/// A server that speaks to the starter.
struct Talk<'a> {
    r: Receiver<'a, Fake>,
    nonce: Nonce,
    count: u8,
    restart: bool,
}
impl Talk<'_> {
    fn send(&mut self, kind: u8, data: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut f = [0; proto::MAX_FRAME];
        let n = proto::encode(kind, data, &mut f);
        self.raw(&f[..n])
    }
    fn raw(&mut self, bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let (mut parser, mut got) = (proto::Parser::new(), vec![]);
        for b in bytes {
            self.count = self.count.wrapping_add(1);
            let random = [self.count; 8];
            let next = self.r.byte(
                0,
                *b,
                || random,
                |frame| {
                    for b in frame {
                        if let Some((k, d)) = parser.push(*b) {
                            got.push((k, d.to_vec()));
                        }
                    }
                },
            );
            self.restart |= next.restart;
        }
        got
    }
    fn ask(&mut self) -> Here {
        let got = self.send(T_ASK, &[9; 8]);
        assert_eq!((got.len(), got[0].0), (1, T_HERE));
        let h = Here::read(&got[0].1).unwrap();
        assert_eq!(h.yours, [9; 8]);
        self.nonce = h.mine;
        h
    }
    /// Status and number of the answer.
    fn tell(&mut self, kind: u8, data: &[u8]) -> (u8, u32) {
        let got = self.send(kind, data);
        assert_eq!((got.len(), got[0].0, got[0].1[0]), (1, T_RESULT, kind));
        (got[0].1[1], u32::from_le_bytes(got[0].1[2..6].try_into().unwrap()))
    }
    fn with_nonce(&mut self, kind: u8, more: &[u8]) -> (u8, u32) {
        let d = [&self.nonce[..], more].concat();
        self.tell(kind, &d)
    }
    fn begin(&mut self, version: u32, len: usize) -> (u8, u32) {
        self.with_nonce(T_BEGIN, &[version.to_le_bytes(), (len as u32).to_le_bytes()].concat())
    }
    fn block(&mut self, n: usize, data: &[u8]) -> (u8, u32) {
        let mut d = [0; proto::MAX_DATA];
        let len = block(n as u16, data, &mut d);
        self.tell(T_BLOCK, &d[..len])
    }
    fn blocks(&mut self, i: &[u8]) {
        for (n, d) in i.chunks(BLOCK_LEN).enumerate() {
            assert_eq!(self.block(n, d), (OK, n as u32));
        }
    }
    /// The whole update. The status of END.
    fn update(&mut self, i: &[u8]) -> u8 {
        self.ask();
        let version = Header::read(i).map_or(v("9.0.0"), |h| h.version);
        assert_eq!(self.begin(version, i.len()), (OK, 0));
        self.blocks(i);
        self.with_nonce(T_END, &[]).0
    }
}
fn with<R>(f: &Fake, test: impl FnOnce(&mut Talk) -> R) -> R {
    let (keys, mut ram) = (trusted(), vec![0; MAX_IMAGE]);
    let newest = boot(f);
    test(&mut Talk { r: Receiver::new(f.clone(), &mut ram, CHIP, &keys, newest, 0), nonce: [0; 8], count: 0, restart: false })
}

#[test]
fn the_starter_runs_the_newest_good_firmware_and_no_other() {
    let (old, new) = (image(&key(1), CHIP, "1.7.1", 5000, 1), image(&key(1), CHIP, "1.8.0", 5000, 2));
    let good = |slot, s| Some(Good { slot, version: v(s) });
    assert_eq!(boot(&Fake::new(&[], &[])), None, "empty");
    assert_eq!(boot(&Fake::new(&old, &new)), good(Slot::B, "1.8.0"));
    assert_eq!(boot(&Fake::new(&new, &old)), good(Slot::A, "1.8.0"));
    let bad = [
        ("another key", image(&key(2), CHIP, "1.8.0", 5000, 2)),
        ("another chip", image(&key(1), CHIP_RP2350, "1.8.0", 5000, 2)),
        ("cut short", new[..4000].to_vec()),
    ];
    for (why, i) in bad {
        assert_eq!(boot(&Fake::new(&old, &i)), good(Slot::A, "1.7.1"), "{why}");
        assert_eq!(boot(&Fake::new(&i, &[])), None, "{why}, alone");
    }
    // One wrong bit anywhere: signature, header, program.
    for at in [0, 40, 63, 64, 72, 76, 80, 100, 255, 256, 5255] {
        let mut i = new.clone();
        i[at] ^= 1;
        assert_eq!(boot(&Fake::new(&old, &i)), good(Slot::A, "1.7.1"), "byte {at}");
    }
}

#[test]
fn what_runs_is_what_was_checked() {
    let new = image(&key(1), CHIP, "1.8.0", 5000, 2);
    let mut ram = vec![0; MAX_IMAGE];
    load(&Fake::new(&[], &new), CHIP, &trusted(), &mut ram).unwrap();
    assert!(ram[..new.len()] == new[..]);
}

#[test]
fn an_update_goes_to_the_other_place_and_runs() {
    let f = Fake::new(&image(&key(1), CHIP, "1.7.1", 5000, 1), &[]);
    // Sizes around a page, and the largest one.
    for (version, size, slot) in
        [("1.7.2", 5000, Slot::B), ("1.7.3", 4096, Slot::A), ("1.7.4", 4097, Slot::B), ("1.7.5", MAX_IMAGE - BODY, Slot::A)]
    {
        with(&f, |t| {
            assert_eq!(t.update(&image(&key(1), CHIP, version, size, 7)), OK, "{version}");
            assert_eq!(t.ask().version, v(version));
            assert!(!t.restart);
            assert_eq!(t.with_nonce(T_RUN, &[]).0, OK);
            assert!(t.restart);
        });
        assert_eq!(boot(&f), Some(Good { slot, version: v(version) }));
    }
}

#[test]
fn a_power_cut_at_each_step_leaves_a_firmware_that_runs() {
    let (old, new) = (image(&key(1), CHIP, "1.7.1", 5000, 1), image(&key(1), CHIP, "1.8.0", 5000, 2));
    let older = image(&key(1), CHIP, "1.7.0", 5000, 3);
    let steps = {
        let f = Fake::new(&old, &older);
        with(&f, |t| assert_eq!(t.update(&new), OK));
        f.0.borrow().done
    };
    assert_eq!(steps, SLOT_LEN / 4096 + new.len().div_ceil(PAGE));
    for power in 0..=steps {
        let f = Fake::new(&old, &older);
        f.0.borrow_mut().power = power;
        with(&f, |t| t.update(&new));
        let runs = boot(&f).unwrap_or_else(|| panic!("nothing runs after a cut at step {power}")).version;
        assert_eq!(runs, v(if power == steps { "1.8.0" } else { "1.7.1" }), "cut at step {power}");
        // And the next try works.
        f.0.borrow_mut().power = usize::MAX;
        with(&f, |t| assert_eq!(t.update(&new), OK, "after a cut at step {power}"));
        assert_eq!(boot(&f).unwrap().version, v("1.8.0"));
    }
}

#[test]
fn a_flash_that_does_not_take_the_data_is_reported() {
    let f = Fake::new(&image(&key(1), CHIP, "1.7.1", 5000, 1), &[]);
    f.0.borrow_mut().power = 70;
    with(&f, |t| assert_eq!(t.update(&image(&key(1), CHIP, "1.8.0", 5000, 2)), E_FLASH));
}

#[test]
fn bad_firmware_never_reaches_the_flash() {
    let old = image(&key(1), CHIP, "1.7.1", 5000, 1);
    let mut changed = image(&key(1), CHIP, "1.8.0", 5000, 2);
    changed[3000] ^= 1;
    let bad = [
        ("another key", image(&key(2), CHIP, "1.8.0", 5000, 2)),
        ("another chip", image(&key(1), CHIP_RP2350, "1.8.0", 5000, 2)),
        ("one wrong bit", changed),
        ("no image at all", vec![0x55; 5000]),
    ];
    for (why, i) in bad {
        let f = Fake::new(&old, &[]);
        with(&f, |t| assert_eq!(t.update(&i), E_REFUSED, "{why}"));
        assert_eq!(f.0.borrow().done, 0, "{why}: the flash was touched");
    }
}

#[test]
fn an_older_version_is_refused_also_when_the_server_lies_about_it() {
    let f = Fake::new(&image(&key(1), CHIP, "1.8.0", 5000, 1), &[]);
    let old = image(&key(1), CHIP, "1.7.1", 5000, 2);
    with(&f, |t| {
        t.ask();
        assert_eq!(t.begin(v("1.7.1"), old.len()), (E_OLDER, v("1.8.0")));
        for claimed in ["1.8.0", "1.9.0"] {
            t.ask();
            assert_eq!(t.begin(v(claimed), old.len()), (OK, 0));
            t.blocks(&old);
            assert_eq!(t.with_nonce(T_END, &[]).0, E_REFUSED, "{claimed}");
        }
        // The same version again repairs a chip.
        assert_eq!(t.update(&image(&key(1), CHIP, "1.8.0", 5000, 1)), OK);
    });
}

#[test]
fn forget_removes_only_what_is_older() {
    let f = Fake::new(&image(&key(1), CHIP, "1.7.1", 5000, 1), &image(&key(1), CHIP, "1.8.0", 5000, 2));
    with(&f, |t| {
        t.ask();
        assert_eq!(t.with_nonce(T_FORGET, &[]).0, OK);
    });
    assert!(f.0.borrow().slots[0].iter().all(|b| *b == 0xFF));
    assert_eq!(boot(&f), Some(Good { slot: Slot::B, version: v("1.8.0") }));
    let empty = Fake::new(&[], &[]);
    with(&empty, |t| {
        t.ask();
        assert_eq!(t.with_nonce(T_FORGET, &[]).0, E_ORDER);
    });
    assert_eq!(empty.0.borrow().done, 0);
}

#[test]
fn blocks_are_confirmed_one_by_one() {
    let f = Fake::new(&[], &[]);
    let i = image(&key(1), CHIP, "1.8.0", 5000, 2);
    let part = |n: usize| &i[n * BLOCK_LEN..(n + 1) * BLOCK_LEN];
    with(&f, |t| {
        t.ask();
        assert_eq!(t.block(0, part(0)).0, E_NONCE, "before BEGIN");
        t.begin(v("1.8.0"), i.len());
        assert_eq!(t.block(1, part(1)), (E_ORDER, 0), "not the first");
        assert_eq!(t.block(0, part(0)), (OK, 0));
        assert_eq!(t.block(0, part(0)), (OK, 0), "sent again");
        assert_eq!(t.block(2, part(2)), (E_ORDER, 1), "one is missing");
        assert_eq!(t.block(1, &part(1)[..9]), (E_SIZE, 1), "too short");
        let mut d = [0; proto::MAX_DATA];
        let n = block(1, part(1), &mut d);
        d[5] ^= 4;
        assert_eq!(t.tell(T_BLOCK, &d[..n]), (E_DAMAGED, 1));
        assert_eq!(t.with_nonce(T_END, &[]).0, E_ORDER, "not complete");
        assert_eq!(t.block(1, part(1)).0, E_NONCE, "after END it starts again");
        // Noise and lost bytes between the frames do no harm.
        t.raw(&[0xA5, 0xFF, 0x00, 0xA5, 0xA5]);
        t.raw(&[0; proto::MAX_FRAME]);
        assert_eq!(t.update(&i), OK);
    });
    assert_eq!(boot(&f).unwrap().version, v("1.8.0"));
}

#[test]
fn a_recording_of_an_earlier_update_does_nothing() {
    let f = Fake::new(&image(&key(1), CHIP, "1.7.1", 5000, 1), &image(&key(1), CHIP, "1.7.0", 5000, 1));
    with(&f, |t| {
        for kind in [T_BEGIN, T_END, T_FORGET, T_RUN] {
            assert_eq!(t.tell(kind, &[0; 16]).0, E_NONCE, "before a question");
        }
        let old = t.ask().mine;
        assert_ne!(t.ask().mine, old, "each question gets a new value");
        for kind in [T_BEGIN, T_END, T_FORGET, T_RUN] {
            assert_eq!(t.tell(kind, &[&old[..], &[0; 8]].concat()).0, E_NONCE);
            assert_eq!(t.tell(kind, &old[..5]).0, E_NONCE, "too short");
        }
        assert!(!t.restart);
    });
    assert_eq!(f.0.borrow().done, 0);
}

#[test]
fn sizes_that_do_not_fit_are_refused() {
    let f = Fake::new(&[], &[]);
    with(&f, |t| {
        t.ask();
        for len in [0, BODY, MAX_IMAGE + 1, u32::MAX as usize] {
            assert_eq!(t.begin(1, len), (E_SIZE, MAX_IMAGE as u32), "{len}");
        }
        assert_eq!(t.with_nonce(T_BEGIN, &[1; 7]).0, E_DAMAGED);
    });
}

#[test]
fn without_a_server_the_firmware_runs_again() {
    let (keys, mut ram) = (trusted(), vec![0; MAX_IMAGE]);
    let good = Some(Good { slot: Slot::A, version: 1 });
    let start = u32::MAX - 5; // the clock starts again at 0
    let r = Receiver::new(Fake::new(&[], &[]), &mut ram, CHIP, &keys, good, start);
    assert!(!r.asked() && !r.given_up(start.wrapping_add(IDLE_MS - 1)));
    assert!(r.given_up(start.wrapping_add(IDLE_MS)));
    let r = Receiver::new(Fake::new(&[], &[]), &mut ram, CHIP, &keys, None, 0);
    assert!(!r.given_up(IDLE_MS * 100), "without firmware it waits");
}

#[test]
fn the_places_do_not_touch_the_starter_or_each_other() {
    assert!(Slot::A.offset() >= STARTER_LEN && Slot::B.offset() >= Slot::A.offset() + SLOT_LEN);
    // The smallest flash of the supported boards: 2 MB. Whole sectors.
    assert!(Slot::B.offset() + SLOT_LEN <= 2 * 1024 * 1024);
    assert!([Slot::A, Slot::B].iter().all(|s| s.offset() % 65_536 == 0));
}
