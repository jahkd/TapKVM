//! The server's side of a Pico update, with a Pico that loses frames, power or its wires. The
//! same code runs against the real starter program in `firmware/tapkvm-hid-starter/src/tests.rs`.
use super::*;
use std::collections::VecDeque;

/// A serial line. What the server writes goes to `pico`, and its frames come back.
struct Line<P> {
    pico: P,
    back: VecDeque<u8>,
    parser: Parser,
}
impl<P: FnMut(u8, &[u8]) -> Vec<(u8, Vec<u8>)>> Line<P> {
    fn new(pico: P) -> Self {
        Self { pico, back: VecDeque::new(), parser: Parser::new() }
    }
}
impl<P> Read for Line<P> {
    fn read(&mut self, out: &mut [u8]) -> Io<usize> {
        if self.back.is_empty() {
            return Err(ErrorKind::WouldBlock.into());
        }
        self.back.read(out)
    }
}
impl<P: FnMut(u8, &[u8]) -> Vec<(u8, Vec<u8>)>> Write for Line<P> {
    fn write(&mut self, bytes: &[u8]) -> Io<usize> {
        for b in bytes {
            if let Some((k, d)) = self.parser.push(*b) {
                let d = d.to_vec();
                for (k, d) in (self.pico)(k, &d) {
                    self.back.extend(frame(k, &d));
                }
            }
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> Io<()> {
        Ok(())
    }
}

/// `LISTEN_MS` of the starter.
const LISTEN: Duration = Duration::from_millis(100);

/// A Pico that does what the protocol says. The firmware and the starter have the same questions.
struct Pico {
    who: u8,
    version: u32,
    count: u8,
    nonce: Nonce,
    got: Vec<u8>,
    coming: u32,
    /// The starter just started. It listens for a moment, and a question holds it there (D248).
    starts: Option<Instant>,
    /// All commands that arrived.
    log: Vec<u8>,
}
impl Pico {
    fn new(version: &str) -> Self {
        let version = version_number(version).unwrap();
        Self { who: WHO_FIRMWARE, version, count: 0, nonce: [0; 8], got: vec![], coming: 0, starts: None, log: vec![] }
    }
    fn take(&mut self, kind: u8, d: &[u8]) -> Vec<(u8, Vec<u8>)> {
        self.log.push(kind);
        if self.starts.is_some_and(|t| t.elapsed() >= LISTEN) {
            (self.starts, self.who) = (None, WHO_FIRMWARE);
        }
        if kind == T_PING {
            return if self.who == WHO_FIRMWARE { vec![(T_PONG, vec![1, 1, 0])] } else { vec![] };
        }
        if kind == T_ASK {
            self.starts = None;
            self.count += 1;
            self.nonce = [self.count; 8];
            let h = Here { yours: d.try_into().unwrap(), mine: self.nonce, who: self.who, chip: CHIP_RP2040, version: self.version };
            return vec![(T_HERE, h.write().to_vec())];
        }
        let result = |status: u8, n: usize| vec![(T_RESULT, [&[kind, status][..], &(n as u32).to_le_bytes()].concat())];
        if kind == T_BLOCK {
            let next = self.got.len().div_ceil(BLOCK_LEN);
            let Some((n, data)) = read_block(d) else { return result(E_DAMAGED, next) };
            return match usize::from(n) {
                n if n + 1 == next => result(OK, n),
                n if n == next => {
                    self.got.extend(data);
                    result(OK, n)
                }
                _ => result(E_ORDER, next),
            };
        }
        let Some((nonce, more)) = d.split_first_chunk::<8>() else { return vec![] };
        if *nonce != self.nonce {
            return result(E_NONCE, 0);
        }
        match (kind, self.who) {
            (T_GO, WHO_FIRMWARE) => self.who = WHO_STARTER,
            (T_BEGIN, WHO_STARTER) => {
                self.coming = u32::from_le_bytes(more[..4].try_into().unwrap());
                self.got.clear();
            }
            (T_END, WHO_STARTER) => self.version = self.coming,
            (T_FORGET, WHO_STARTER) => {}
            (T_RUN, WHO_STARTER) => self.starts = Some(Instant::now()),
            _ => return vec![],
        }
        result(OK, 0)
    }
}

fn some() -> Nonce {
    use std::sync::atomic::AtomicU64;
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed).to_le_bytes()
}
fn update(port: &mut (impl Read + Write)) -> (Result<Programs, String>, u8) {
    let p = AtomicU8::new(0);
    let r = Talk::new(port, some).update(&p);
    (r, p.load(Ordering::Relaxed))
}

#[test]
fn both_chips_have_packaged_firmware_of_one_version() {
    for chip in [CHIP_RP2040, CHIP_RP2350] {
        let (h, i) = image(chip).unwrap();
        assert_eq!((h.chip, h.len, text(h.version)), (chip, i.len(), packaged()));
    }
    assert!(image(9).is_none());
}

#[test]
fn an_update_sends_the_packaged_firmware_and_ends_in_the_firmware() {
    let mut pico = Pico::new("1.0.0");
    let (r, percent) = update(&mut Line::new(|k, d: &[u8]| pico.take(k, d)));
    assert_eq!((r, percent), (Ok(Programs { board: "Pico", version: Some(packaged()) }), 100));
    assert!(pico.got == image(CHIP_RP2040).unwrap().1, "each byte arrived");
    let order: Vec<u8> = pico.log.iter().copied().filter(|k| ![T_ASK, T_BLOCK, T_PING].contains(k)).collect();
    assert_eq!(order, [T_GO, T_BEGIN, T_END, T_FORGET, T_RUN], "the old one goes only after the new one is checked");
}

/// Each confirmation gets lost one time, of each command and of some blocks.
#[test]
fn a_lost_confirmation_is_no_failure() {
    let mut pico = Pico::new("1.0.0");
    let mut lost = std::collections::HashSet::new();
    let (r, _) = update(&mut Line::new(|k, d: &[u8]| {
        let answer = pico.take(k, d);
        let which = (k, if k == T_BLOCK { d[0] } else { 0 });
        let lose = which.1 % 100 == 0 && lost.insert(which);
        if lose { vec![] } else { answer }
    }));
    assert_eq!(r.unwrap().version, Some(packaged()));
    assert!(pico.got == image(CHIP_RP2040).unwrap().1);
    assert!(lost.len() > 8, "{lost:?}");
}

/// The line breaks after each step: TapKVM ends with a message, and never says that it worked.
#[test]
fn a_broken_line_ends_with_the_truth() {
    std::thread::scope(|s| {
        for stop in [2, 3, 4, 5, 40, 1000] {
            s.spawn(move || {
                let (mut pico, mut n) = (Pico::new("1.0.0"), 0);
                let (r, percent) = update(&mut Line::new(|k, d: &[u8]| {
                    n += 1;
                    if n > stop { vec![] } else { pico.take(k, d) }
                }));
                let e = r.unwrap_err();
                assert!(e.contains("old firmware is still there"), "{stop}: {e}");
                assert!(percent < 100, "{stop}");
                assert_eq!(pico.version, version_number("1.0.0").unwrap());
            });
        }
    });
}

#[test]
fn one_way_wiring_and_old_firmware_get_a_clear_message_and_nothing_else() {
    let mut log = vec![];
    let (r, _) = update(&mut Line::new(|k, _: &[u8]| {
        log.push(k);
        vec![]
    }));
    assert_eq!(r, Err(NO_ANSWER.into()));
    assert!(log.iter().all(|k| [T_ASK, T_PING].contains(k)), "only questions: {log:?}");
    let (r, _) = update(&mut Line::new(|k, _: &[u8]| if k == T_PING { vec![(T_PONG, vec![1, 1])] } else { vec![] }));
    assert_eq!(r, Err(NO_STARTER.into()));
    // Our own bytes come back (a loose wire), or an old recording: no answer to this question.
    let (r, _) = update(&mut Line::new(|k, d: &[u8]| vec![(k, d.to_vec())]));
    assert_eq!(r, Err(NO_ANSWER.into()));
    let old = Here { yours: [0xEE; 8], mine: [1; 8], who: WHO_FIRMWARE, chip: CHIP_RP2040, version: 0 }.write().to_vec();
    let (r, _) = update(&mut Line::new(|_, _: &[u8]| vec![(T_HERE, old.clone())]));
    assert_eq!(r, Err(NO_ANSWER.into()));
}

#[test]
fn a_newer_pico_stays_as_it_is() {
    let mut pico = Pico::new("200.0.0");
    let (r, _) = update(&mut Line::new(|k, d: &[u8]| pico.take(k, d)));
    assert!(r.unwrap_err().contains("newer firmware 200.0.0"));
    assert_eq!(pico.log, [T_ASK]);
}

#[test]
fn a_refused_image_is_a_failure_and_the_firmware_runs_again() {
    let mut pico = Pico::new("1.0.0");
    let (r, _) = update(&mut Line::new(
        |k, d: &[u8]| {
            if k == T_END { vec![(T_RESULT, vec![T_END, E_REFUSED, 0, 0, 0, 0])] } else { pico.take(k, d) }
        },
    ));
    assert!(r.unwrap_err().contains("refused the firmware"));
    assert!(pico.starts.is_some(), "it starts again, and nothing holds the starter");
    assert_eq!(text(pico.version), "1.0.0");
    assert!(!pico.log.contains(&T_FORGET));
}

/// A question of an earlier server can hold the starter. *Check* lets the firmware run again.
#[test]
fn a_starter_that_waits_is_let_go() {
    let mut pico = Pico::new("1.7.1");
    pico.who = WHO_STARTER;
    let r = Talk::new(&mut Line::new(|k, d: &[u8]| pico.take(k, d)), some).programs();
    assert_eq!(r.unwrap().version.as_deref(), Some("1.7.1"));
    assert_eq!(pico.who, WHO_FIRMWARE);
    // Without firmware there is nothing to run: it stays, and says so.
    let mut empty = Pico::new("0.0.0");
    empty.who = WHO_STARTER;
    let r = Talk::new(&mut Line::new(|k, d: &[u8]| empty.take(k, d)), some).programs();
    assert_eq!(r.unwrap().version, None);
    assert_eq!(empty.log, [T_ASK]);
}

/// A USB device as sysfs shows it.
fn plug(usb: &Path, name: &str, ids: (&str, &str), serial: &str) {
    let d = usb.join(name);
    std::fs::create_dir_all(&d).unwrap();
    for (f, v) in [("idVendor", ids.0), ("idProduct", ids.1), ("serial", serial)] {
        std::fs::write(d.join(f), format!("{v}\n")).unwrap();
    }
}

/// The USB drive opens only with the value that this board reads on its own USB port.
#[test]
fn bootsel_needs_the_value_from_this_boards_usb_port() {
    const OURS: (&str, &str) = ("1209", "0001");
    const VALUE: Nonce = [0xAB; 8];
    // (devices in the USB ports of this board, does the command go out?)
    type Ports = &'static [(&'static str, (&'static str, &'static str), &'static str)];
    let cases: [(Ports, bool); 5] = [
        (&[("1-1", OURS, "TK-ABABABABABABABAB"), ("1-2", ("046d", "c31c"), "X")], true),
        // In the source: this board sees no value. A fixed serial number is no value.
        (&[], false),
        (&[("1-1", OURS, "E6614C311B3D8B2A")], false),
        (&[("1-1", ("046d", "c31c"), "TK-ABABABABABABABAB")], false),
        // Which of them is on the serial line?
        (&[("1-1", OURS, "TK-ABABABABABABABAB"), ("1-2", OURS, "TK-0000000000000001")], false),
    ];
    for (n, (ports, opens)) in cases.into_iter().enumerate() {
        let usb = std::env::temp_dir().join(format!("tapkvm-bootsel-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&usb);
        std::fs::create_dir_all(&usb).unwrap();
        let (mut pico, mut asked) = (Pico::new("1.7.1"), None);
        let r = Talk::new(
            &mut Line::new(|k, d: &[u8]| match k {
                T_SHOW => {
                    // Only now the value exists.
                    ports.iter().for_each(|(name, ids, serial)| plug(&usb, name, *ids, serial));
                    vec![(T_RESULT, vec![T_SHOW, OK, 0, 0, 0, 0])]
                }
                T_BOOTSEL => {
                    asked = Some(d.to_vec());
                    vec![(T_RESULT, vec![T_BOOTSEL, if d == VALUE { OK } else { E_NONCE }, 0, 0, 0, 0])]
                }
                _ => pico.take(k, d),
            }),
            some,
        )
        .bootsel(&usb);
        assert_eq!((r.is_ok(), asked), (opens, opens.then(|| VALUE.to_vec())), "case {n}");
        std::fs::remove_dir_all(&usb).unwrap();
    }
}

/// D275: firmware that came from a release. The Pico of these tests is a Pico 1.
#[test]
fn firmware_from_a_release_goes_in_only_for_this_chip_and_never_an_older_one() {
    let (h, release) = image(CHIP_RP2040).unwrap();
    let mut newer = release.to_vec();
    newer[..BODY].copy_from_slice(&Header { version: version_number("99.1.0").unwrap(), ..h }.write());
    let go = |pico: &mut Pico, image: &[u8]| {
        let p = AtomicU8::new(0);
        Talk::new(&mut Line::new(|k, d: &[u8]| pico.take(k, d)), some).update_to(image, &p)
    };
    let mut pico = Pico::new("1.0.0");
    assert_eq!(go(&mut pico, &newer).unwrap().version.as_deref(), Some("99.1.0"));
    assert!(pico.got == newer, "each byte arrived");
    // The same version again: a reinstall.
    assert_eq!(go(&mut pico, &newer).unwrap().version.as_deref(), Some("99.1.0"));
    // Older, for the other chip, cut off, nothing: only questions went out.
    for bad in [release, image(CHIP_RP2350).unwrap().1, &newer[..newer.len() - 1], &[][..]] {
        pico.log.clear();
        let e = go(&mut pico, bad).unwrap_err();
        assert!(e.contains("nothing was changed") || e.contains("changed nothing"), "{e}");
        assert_eq!(pico.log, [T_ASK]);
    }
}
