//! The whole bridge on a PC: bytes go in on a pretend serial line, and reports come
//! out on a pretend USB bus.

use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use usb_device::bus::PollResult;
use usb_device::endpoint::{EndpointAddress, EndpointType};
use usb_device::{Result, UsbDirection};

const KEYS: [u8; 8] = [0x02, 0, 0x04, 0, 0, 0, 0, 0];

/// The USB source and the chip's USB controller in one.
#[derive(Default)]
struct Host {
    /// Endpoints given out so far, for each direction (0: the control endpoint).
    given: [usize; 2],
    setup: VecDeque<[u8; 8]>,
    /// Packets that the device sent: (endpoint, bytes).
    sent: Vec<(usize, Vec<u8>)>,
    /// How many more times an endpoint says "busy" to a report.
    busy: usize,
    /// Reports that the source still takes. `None`: all.
    room: Option<usize>,
    /// Data that follows a control request.
    data: VecDeque<Vec<u8>>,
    asleep: bool,
    /// The source wakes up in the next round.
    wakes: bool,
    /// A control request that the source sends while an endpoint is busy.
    late: Option<[u8; 8]>,
}
#[derive(Clone, Default)]
struct FakeUsb(Arc<Mutex<Host>>);

impl UsbBus for FakeUsb {
    fn alloc_ep(&mut self, dir: UsbDirection, addr: Option<EndpointAddress>, _: EndpointType, _: u16, _: u8) -> Result<EndpointAddress> {
        let given = &mut self.0.lock().unwrap().given[(dir == UsbDirection::In) as usize];
        Ok(addr.unwrap_or_else(|| {
            *given += 1;
            EndpointAddress::from_parts(*given, dir)
        }))
    }
    fn enable(&mut self) {}
    fn reset(&self) {}
    fn set_device_address(&self, _: u8) {}
    fn write(&self, ep: EndpointAddress, buf: &[u8]) -> Result<usize> {
        let mut host = self.0.lock().unwrap();
        if ep.index() != 0 && host.busy > 0 {
            host.busy -= 1;
            let late = host.late.take();
            host.setup.extend(late);
            return Err(UsbError::WouldBlock);
        }
        if ep.index() != 0
            && let Some(room) = &mut host.room
        {
            *room = room.checked_sub(1).ok_or(UsbError::WouldBlock)?;
        }
        host.sent.push((ep.index(), buf.to_vec()));
        Ok(buf.len())
    }
    fn read(&self, _: EndpointAddress, buf: &mut [u8]) -> Result<usize> {
        let mut host = self.0.lock().unwrap();
        let packet = match host.setup.pop_front() {
            Some(p) => p.to_vec(),
            None => host.data.pop_front().ok_or(UsbError::WouldBlock)?,
        };
        // As the USB controller of both chips: a packet that does not fit is an error.
        buf.get_mut(..packet.len()).ok_or(UsbError::BufferOverflow)?.copy_from_slice(&packet);
        Ok(packet.len())
    }
    fn set_stalled(&self, _: EndpointAddress, _: bool) {}
    fn is_stalled(&self, _: EndpointAddress) -> bool {
        false
    }
    fn suspend(&self) {}
    fn resume(&self) {}
    fn poll(&self) -> PollResult {
        let mut host = self.0.lock().unwrap();
        if host.asleep {
            return PollResult::Suspend;
        }
        if std::mem::take(&mut host.wakes) {
            return PollResult::Resume;
        }
        match (host.setup.is_empty(), host.data.is_empty()) {
            (false, _) => PollResult::Data { ep_out: 0, ep_in_complete: 0, ep_setup: 1 },
            (true, false) => PollResult::Data { ep_out: 1, ep_in_complete: 0, ep_setup: 0 },
            _ => PollResult::None,
        }
    }
}

struct Bench<'a> {
    host: FakeUsb,
    bridge: Bridge<'a, FakeUsb>,
    /// The clock, ms.
    now: u32,
    /// What the last round said.
    status: Status,
    /// Random values so far: the next one is this number + 1, eight times.
    values: u8,
}

fn setup(layout: u8, shown: Option<Nonce>) -> Setup<'static> {
    Setup { layout, chip: update::CHIP_RP2040, version: 0x0107_0001, serial: "1", shown }
}

impl<'a> Bench<'a> {
    fn new(bus: &'a UsbBusAllocator<FakeUsb>, host: FakeUsb, layout: u8) -> Self {
        // The clock of the chip starts again at 0 in the middle of each test.
        Self::with(bus, host, setup(layout, None))
    }
    fn with(bus: &'a UsbBusAllocator<FakeUsb>, host: FakeUsb, setup: Setup<'a>) -> Self {
        Self { host, bridge: Bridge::new(bus, setup), now: u32::MAX - 1_000, status: Status::default(), values: 0 }
    }
    fn host(&self) -> std::sync::MutexGuard<'_, Host> {
        self.host.0.lock().unwrap()
    }
    /// Time goes by with nothing on the serial line, one round for each ms.
    fn wait(&mut self, ms: u32) {
        for _ in 0..ms {
            self.now = self.now.wrapping_add(1);
            self.serial(&[]);
        }
    }
    /// The source sends a control request, and the device answers with these packets.
    fn control(&mut self, setup: [u8; 8]) -> Vec<Vec<u8>> {
        self.host.0.lock().unwrap().setup.push_back(setup);
        self.serial(&[]);
        self.sent().into_iter().map(|(ep, d)| if ep == 0 { d } else { panic!("a report in a control request") }).collect()
    }
    fn configure(&mut self) {
        self.control([0x00, 9, 1, 0, 0, 0, 0, 0]);
        assert!(self.status.configured, "SET_CONFIGURATION did not set up the device");
    }
    /// Bytes on the serial line, in pieces as the chip reads them. Returns the answer.
    fn serial(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut answer = Vec::new();
        let mut pieces: Vec<&[u8]> = bytes.chunks(32).collect();
        if pieces.is_empty() {
            pieces.push(&[]);
        }
        for piece in pieces {
            let read = |buf: &mut [u8]| {
                buf[..piece.len()].copy_from_slice(piece);
                piece.len()
            };
            self.status = self.bridge.poll(
                self.now,
                read,
                |f| answer.extend_from_slice(f),
                || {
                    self.values += 1;
                    [self.values; 8]
                },
            );
        }
        answer
    }
    fn sent(&self) -> Vec<(usize, Vec<u8>)> {
        std::mem::take(&mut self.host.0.lock().unwrap().sent)
    }
}

macro_rules! bench {
    ($name:ident) => {
        bench!($name, proto::LAYOUT_DEVICE);
    };
    ($name:ident, $layout:expr) => {
        let host = FakeUsb::default();
        let bus = UsbBusAllocator::new(host.clone());
        let mut $name = Bench::new(&bus, host, $layout);
    };
}

/// A report as the source gets it: its number, then the data.
fn report(id: u8, data: &[u8]) -> Vec<u8> {
    [&[id], data].concat()
}
fn keys() -> (usize, Vec<u8>) {
    (1, report(1, &KEYS))
}

/// The answer to a ping when the source has set no lights and no report was lost.
fn pong(configured: bool) -> Vec<u8> {
    frame(proto::T_PONG, &[proto::VERSION, configured as u8, 0, 0, 0])
}

fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut out = [0u8; proto::MAX_FRAME];
    let n = proto::encode(kind, data, &mut out);
    out[..n].to_vec()
}

#[test]
fn key_and_mouse_reports_have_their_own_number() {
    bench!(b);
    b.configure();
    let abs = [1, 0xFF, 0x3F, 0, 0x40, 0];
    let rel = [0, 5, 0xFB, 1];
    let mut line = frame(proto::T_KEYBOARD, &KEYS);
    line.extend(frame(proto::T_MOUSE_ABS, &abs));
    line.extend(frame(proto::T_MOUSE_REL, &rel));
    assert_eq!(b.serial(&line), [], "a report has no answer");
    assert_eq!(b.sent(), [(1, report(1, &KEYS)), (1, report(2, &abs)), (1, report(3, &rel))]);
}

#[test]
fn a_bad_checksum_sends_nothing_and_the_next_frame_arrives() {
    bench!(b);
    b.configure();
    let mut line = frame(proto::T_KEYBOARD, &KEYS);
    *line.last_mut().unwrap() ^= 1;
    b.serial(&line);
    assert_eq!(b.sent(), []);
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    assert_eq!(b.sent(), [keys()]);
}

#[test]
fn a_frame_in_pieces_arrives_once_and_whole() {
    bench!(b);
    b.configure();
    let line = frame(proto::T_KEYBOARD, &KEYS);
    for cut in 1..line.len() {
        b.serial(&line[..cut]);
        assert_eq!(b.sent(), [], "a report from the first {cut} bytes");
        b.serial(&line[cut..]);
        assert_eq!(b.sent(), [keys()], "cut after {cut} bytes");
    }
}

#[test]
fn a_frame_that_comes_one_byte_for_each_read_arrives() {
    bench!(b);
    b.configure();
    for byte in frame(proto::T_KEYBOARD, &KEYS) {
        b.serial(&[]); // a read with no bytes changes nothing
        b.serial(&[byte]);
    }
    assert_eq!(b.sent(), [keys()]);
}

#[test]
fn all_frames_of_one_read_are_done_in_their_order() {
    bench!(b);
    b.configure();
    let line = [frame(proto::T_KEYBOARD, &KEYS), frame(proto::T_KEYBOARD, &[0; 8])].concat();
    assert!(line.len() <= 32, "it must be one read");
    b.serial(&line);
    assert_eq!(b.sent(), [keys(), (1, report(1, &[0; 8]))], "key down, then key up");
    let line = [frame(proto::T_PING, &[]), frame(proto::T_KEYBOARD, &KEYS), frame(proto::T_PING, &[])].concat();
    assert_eq!(b.serial(&line), [pong(true), pong(true)].concat());
    assert_eq!(b.sent(), [keys()]);
}

#[test]
fn noise_before_a_frame_is_skipped() {
    bench!(b);
    b.configure();
    let [h0, h1] = proto::HEAD;
    let noises: [&[u8]; 6] = [&[0; 40], &[0xFF; 40], &[h0], &[h0, h0, h0], &[h1, h0, 0x00], &[h0, h1, proto::T_KEYBOARD, 0xFF]];
    for noise in noises {
        b.serial(&[noise, &frame(proto::T_KEYBOARD, &KEYS)].concat());
        assert_eq!(b.sent(), [keys()], "after {noise:x?}");
    }
}

#[test]
fn a_frame_that_is_too_long_is_dropped_whole() {
    bench!(b);
    b.configure();
    let next = frame(proto::T_KEYBOARD, &KEYS);
    // The longest frame there is: valid, but not a keyboard report.
    b.serial(&[frame(proto::T_KEYBOARD, &[4; proto::MAX_DATA]), next.clone()].concat());
    assert_eq!(b.sent(), [keys()]);
    // One byte more than a frame can have.
    let mut long = vec![proto::HEAD[0], proto::HEAD[1], proto::T_KEYBOARD, proto::MAX_DATA as u8 + 1];
    long.extend([4; proto::MAX_DATA + 1]);
    long.push(long.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    b.serial(&[long, next].concat());
    assert_eq!(b.sent(), [keys()]);
}

#[test]
fn a_frame_that_is_cut_short_types_nothing_and_the_line_recovers() {
    let whole = frame(proto::T_KEYBOARD, &KEYS);
    for cut in 1..whole.len() {
        bench!(b);
        b.configure();
        b.serial(&whole[..cut]);
        assert_eq!(b.sent(), [], "cut after {cut} bytes");
        // The first frame after it can be lost, because its bytes complete the cut one.
        b.serial(&whole);
        assert!(b.sent().iter().all(|r| *r == keys()), "cut after {cut} bytes: a wrong report");
        b.serial(&whole);
        assert_eq!(b.sent(), [keys()], "cut after {cut} bytes");
    }
}

#[test]
fn the_probe_answer_says_if_the_source_has_set_up_the_device() {
    bench!(b);
    let ping = frame(proto::T_PING, &[]);
    assert_eq!(b.serial(&ping), pong(false));
    b.configure();
    assert_eq!(b.serial(&ping), pong(true));
    assert_eq!(b.sent(), [], "the probe types nothing");
}

#[test]
fn a_report_of_a_wrong_length_or_an_unknown_type_is_not_forwarded() {
    bench!(b);
    b.configure();
    for (kind, len) in [
        (proto::T_KEYBOARD, 7),
        (proto::T_KEYBOARD, 9),
        (proto::T_MOUSE_ABS, 4),
        (proto::T_MOUSE_REL, 6),
        (proto::T_MOUSE_REL, 0),
        (0x04, 8),
        (proto::T_PONG, 2),
    ] {
        assert_eq!(b.serial(&frame(kind, &vec![0; len])), [], "type {kind:#x}");
        assert_eq!(b.sent(), [], "type {kind:#x} with {len} bytes");
    }
}

#[test]
fn a_report_before_the_source_has_set_up_the_device_is_dropped() {
    bench!(b);
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    b.configure();
    assert_eq!(b.sent(), [], "an old key must not arrive later");
}

#[test]
fn reports_stop_when_the_source_gives_up_the_device() {
    bench!(b);
    b.configure();
    b.control([0x00, 9, 0, 0, 0, 0, 0, 0]); // SET_CONFIGURATION 0
    assert_eq!(b.serial(&frame(proto::T_PING, &[])), pong(false));
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    assert_eq!(b.sent(), []);
}

#[test]
fn the_source_gets_answers_while_a_report_waits() {
    bench!(b);
    b.configure();
    {
        let mut host = b.host.0.lock().unwrap();
        host.busy = 100;
        host.late = Some([0x80, 6, 0, 1, 0, 0, 18, 0]); // GET_DESCRIPTOR (device)
    }
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    b.wait(101);
    let sent = b.sent();
    assert_eq!(sent.iter().map(|(ep, d)| (*ep, d.len())).collect::<Vec<_>>(), [(0, 18), (1, 9)], "the answer, then the report");
}

#[test]
fn a_busy_endpoint_gets_the_report_later_and_never_blocks_for_ever() {
    bench!(b);
    b.configure();
    b.host().busy = 100;
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    b.wait(101);
    assert_eq!(b.sent(), [keys()]);
    b.host().busy = 1_000_000; // much longer than a report waits
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    assert_eq!(b.sent(), []);
    assert_eq!(b.serial(&frame(proto::T_PING, &[])), pong(true));
}

#[test]
fn the_source_sees_a_keyboard_and_two_mice() {
    bench!(b);
    let device = b.control([0x80, 6, 0, 1, 0, 0, 18, 0]).concat();
    assert_eq!(device.len(), 18);
    assert_eq!(device[8..12], [0x09, 0x12, 0x01, 0x00], "the USB ID 1209:0001");
    // Small packets on the control endpoint need an answer within microseconds, or some
    // sources do not finish the setup (the documentation of rp2040-hal and rp235x-hal, module usb).
    assert_eq!(device[7], 64, "the packet size of the control endpoint");
    // One interface with an endpoint for reports only, the same as the Arduino (D241).
    let config = b.control([0x80, 6, 0, 2, 0, 0, 255, 0]).concat();
    assert_eq!(config[4], 1, "the number of interfaces");
    assert_eq!(config[9..18], [9, 4, 0, 0, 1, 3, 0, 0, 0], "a HID interface with one endpoint");
    let len = u16::from_le_bytes([config[25], config[26]]) as usize;
    assert_eq!(len, proto::BRIDGE_DESC.len(), "the length of the report descriptor");
    // GET_DESCRIPTOR (report). The first packet comes here.
    let got = b.control([0x81, 6, 0, 0x22, 0, 0, len as u8, 0]).concat();
    assert!(!got.is_empty() && proto::BRIDGE_DESC.starts_with(&got), "another report descriptor");
}

/// D245: the serial line is faster than the source. The chip's 32 bytes were full after some
/// reports, and a long movement of the mouse came out too short.
#[test]
fn a_long_movement_on_a_fast_line_arrives_whole_and_in_order() {
    bench!(b);
    b.configure();
    const N: u8 = 250;
    let line: Vec<u8> = (0..N).flat_map(|i| frame(proto::T_MOUSE_REL, &[0, i, 0, 0])).collect();
    // One report each ms, and 11 bytes on the line in that time.
    for piece in line.chunks(11) {
        b.host().room = Some(1);
        b.serial(piece);
        b.now = b.now.wrapping_add(1);
    }
    for _ in 0..N {
        b.host().room = Some(1);
        b.wait(1);
    }
    let want: Vec<_> = (0..N).map(|i| (1, report(3, &[0, i, 0, 0]))).collect();
    assert_eq!(b.sent(), want);
    assert_eq!(b.serial(&frame(proto::T_PING, &[])), pong(true), "no report was lost");
}

/// The source takes nothing for a long time. It then gets what is held down now, and not the past.
#[test]
fn after_lost_reports_the_source_gets_the_present_state() {
    for down in [true, false] {
        bench!(b);
        b.configure();
        b.host().room = Some(0);
        b.serial(&frame(proto::T_KEYBOARD, &KEYS));
        b.serial(&frame(proto::T_MOUSE_ABS, &[1, 9, 9, 9, 9, 0]));
        for i in 0..300u16 {
            b.serial(&frame(proto::T_MOUSE_ABS, &[1, i as u8, 0, 7, 0, 1]));
        }
        if !down {
            b.serial(&frame(proto::T_KEYBOARD, &[0; 8]));
            b.serial(&frame(proto::T_MOUSE_ABS, &[0, 5, 0, 7, 0, 0]));
        }
        b.wait(STALLED_MS + 1);
        b.host().room = None;
        b.wait(2);
        let (k, m) = if down { (KEYS, [1, 43, 0, 7, 0, 0]) } else { ([0; 8], [0, 5, 0, 7, 0, 0]) };
        assert_eq!(b.sent(), [(1, report(1, &k)), (1, report(2, &m))], "the wheel does not turn again");
        assert_eq!(b.serial(&frame(proto::T_PING, &[]))[8], 255, "the count of lost reports");
        b.wait(5_000);
        assert_eq!(b.sent(), [], "once is enough");
    }
}

/// D246: the server fails or the wire breaks while a key and a button are down.
#[test]
fn a_lost_link_releases_all_keys_and_buttons_once() {
    let press = [frame(proto::T_KEYBOARD, &KEYS), frame(proto::T_MOUSE_ABS, &[1, 9, 0, 7, 0, 0])].concat();
    bench!(b);
    b.configure();
    b.serial(&[frame(proto::T_ALIVE, &[proto::LAYOUT_DEVICE]), press.clone()].concat());
    b.sent();
    b.wait(LINK_MS - 1);
    b.serial(&frame(proto::T_ALIVE, &[proto::LAYOUT_DEVICE]));
    b.wait(LINK_MS - 1);
    assert_eq!(b.sent(), [], "a long press with a good link stays");
    b.wait(1);
    assert_eq!(b.sent(), [(1, report(1, &[0; 8])), (1, report(2, &[0, 9, 0, 7, 0, 0]))]);
    b.wait(3 * LINK_MS);
    assert_eq!(b.sent(), []);
    // The link is back.
    b.serial(&press);
    assert_eq!(b.sent().len(), 2);

    // A server before 1.7.1 sends no `alive`: a long press is a long press.
    bench!(old);
    old.configure();
    old.serial(&press);
    old.sent();
    old.wait(3 * LINK_MS);
    assert_eq!(old.sent(), []);
}

#[test]
fn a_key_wakes_the_source_and_is_not_typed_later() {
    for allowed in [true, false] {
        bench!(b, proto::LAYOUT_COMPUTER);
        b.configure();
        if allowed {
            b.control([0x00, 3, 1, 0, 0, 0, 0, 0]); // SET_FEATURE (remote wakeup)
        }
        b.serial(&frame(proto::T_KEYBOARD, &KEYS));
        b.sent();
        b.host().asleep = true;
        b.wait(1);
        b.serial(&frame(proto::T_KEYBOARD, &[0; 8]));
        b.serial(&frame(proto::T_MOUSE_REL, &[0, 5, 5, 0]));
        assert!(!b.status.wake, "a movement or a release does not wake it");
        b.serial(&frame(proto::T_KEYBOARD, &KEYS));
        assert_eq!(b.status.wake, allowed, "only when the source allows it");
        b.serial(&frame(proto::T_KEYBOARD, &[0; 8]));
        assert_eq!(b.sent(), [], "nothing goes to a source that sleeps");
        {
            let mut host = b.host();
            (host.asleep, host.wakes) = (false, true);
        }
        b.wait(2);
        let sent = b.sent();
        assert_eq!(sent[0], (1, vec![0; 8]), "the key from before the sleep is up now");
        assert_eq!(sent[1], (2, report(3, &[0, 0, 0, 0])), "no old movement");
        b.serial(&frame(proto::T_KEYBOARD, &KEYS));
        assert_eq!(b.sent(), [(1, KEYS.to_vec())]);
    }
}

/// The key goes up just before the source sleeps, and the source has not taken that report yet.
#[test]
fn a_release_that_waits_when_the_source_sleeps_is_not_lost() {
    bench!(b);
    b.configure();
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    b.sent();
    b.host().room = Some(0);
    b.serial(&frame(proto::T_KEYBOARD, &[0; 8]));
    (b.host().asleep, b.host().room) = (true, None);
    b.wait(10);
    let mut host = b.host();
    (host.asleep, host.wakes) = (false, true);
    drop(host);
    b.wait(2);
    assert_eq!(b.sent(), [(1, report(1, &[0; 8]))]);
}

#[test]
fn a_wish_for_another_layout_starts_the_device_again() {
    bench!(b);
    b.configure();
    b.serial(&frame(proto::T_ALIVE, &[proto::LAYOUT_DEVICE]));
    assert_eq!(b.status.leave, None);
    b.serial(&frame(proto::T_ALIVE, &[7]));
    assert_eq!(b.status.leave, None, "a layout that this firmware does not know");
    b.serial(&frame(proto::T_ALIVE, &[]));
    assert_eq!(b.status.leave, None);
    b.serial(&frame(proto::T_ALIVE, &[proto::LAYOUT_COMPUTER]));
    b.wait(GOODBYE_MS);
    assert_eq!(b.status.leave, Some(Leave::Restart(proto::LAYOUT_COMPUTER)));
    bench!(c, proto::LAYOUT_COMPUTER);
    c.serial(&frame(proto::T_ALIVE, &[proto::LAYOUT_COMPUTER]));
    assert_eq!(c.status.leave, None);
    c.serial(&frame(proto::T_ALIVE, &[proto::LAYOUT_DEVICE]));
    c.wait(GOODBYE_MS);
    assert_eq!(c.status.leave, Some(Leave::Restart(proto::LAYOUT_DEVICE)), "also before the source sets it up");
}

/// D254: Linux before 4.18 makes one input device of each USB interface. With two mice on it, the
/// left button of the second one gets another number, and a DVR ignores the click.
#[test]
fn the_relative_layout_has_one_mouse_on_each_interface() {
    bench!(b, proto::LAYOUT_RELATIVE);
    let config = b.control([0x80, 6, 0, 2, 0, 0, 255, 0]).concat();
    assert_eq!(config[4], 3, "the number of interfaces");
    let descs = [proto::KEYBOARD_DESC, proto::MOUSE_ABS_DESC, proto::MOUSE_REL_DESC];
    assert_eq!(u16::from_le_bytes([config[2], config[3]]) as usize, 9 + 3 * 25, "three times a HID interface with one endpoint");
    for (n, desc) in descs.into_iter().enumerate() {
        // The first packet comes here.
        let got = b.control([0x81, 6, 0, 0x22, n as u8, 0, desc.len() as u8, 0]).concat();
        assert!(got.len() >= 50.min(desc.len()) && desc.starts_with(&got), "interface {n}");
        assert!(desc.windows(4).filter(|w| *w == [0x05, 0x01, 0x09, 0x02]).count() <= 1, "one mouse at most");
    }
    b.configure();
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    b.serial(&frame(proto::T_MOUSE_REL, &[1, 0, 0, 0]));
    b.serial(&frame(proto::T_MOUSE_REL, &[0, 5, 6, 0]));
    b.serial(&frame(proto::T_MOUSE_ABS, &[0, 1, 2, 3, 4, 0]));
    b.serial(&frame(proto::T_MEDIA, &[0xE9, 0]));
    let want = [(1, KEYS.to_vec()), (3, vec![1, 0, 0, 0]), (3, vec![0, 5, 6, 0]), (2, vec![0, 1, 2, 3, 4, 0])];
    assert_eq!(b.sent(), want, "no report numbers, and no media keys");
    // The other mouse type needs the other layout.
    b.serial(&frame(proto::T_ALIVE, &[proto::LAYOUT_RELATIVE]));
    assert_eq!(b.status.leave, None);
    b.serial(&frame(proto::T_ALIVE, &[proto::LAYOUT_DEVICE]));
    b.wait(GOODBYE_MS);
    assert_eq!(b.status.leave, Some(Leave::Restart(proto::LAYOUT_DEVICE)));
}

/// A BIOS takes only a keyboard with the boot protocol, on an interface with nothing else.
#[test]
fn the_computer_layout_has_a_boot_keyboard_and_media_keys() {
    bench!(b, proto::LAYOUT_COMPUTER);
    let config = b.control([0x80, 6, 0, 2, 0, 0, 255, 0]).concat();
    assert_eq!(config[4], 2, "the number of interfaces");
    assert_eq!(config[7] & 0x20, 0x20, "it can wake the source");
    assert_eq!(config[9..18], [9, 4, 0, 0, 1, 3, 1, 1, 0], "HID, boot, keyboard");
    assert_eq!(config[34..43], [9, 4, 1, 0, 1, 3, 0, 0, 0], "both mice and the media keys");
    for (at, desc) in [(25, proto::BOOT_KEYBOARD_DESC), (50, proto::POINTERS_DESC)] {
        assert_eq!(u16::from_le_bytes([config[at], config[at + 1]]) as usize, desc.len());
    }
    b.configure();
    // The BIOS asks for the boot protocol. The report has the same 8 bytes in both.
    b.control([0x21, 0x0B, 0, 0, 0, 0, 0, 0]);
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    b.serial(&frame(proto::T_MOUSE_REL, &[0x10, 1, 2, 3]));
    b.serial(&frame(proto::T_MEDIA, &[0xE9, 0]));
    assert_eq!(b.sent(), [(1, KEYS.to_vec()), (2, report(3, &[0x10, 1, 2, 3])), (2, report(4, &[0xE9, 0]))]);
    // The layout for a DVR has no media keys, and it cannot wake the source.
    bench!(d);
    let config = d.control([0x80, 6, 0, 2, 0, 0, 255, 0]).concat();
    assert_eq!(config[7] & 0x20, 0);
    d.configure();
    d.serial(&frame(proto::T_MEDIA, &[0xE9, 0]));
    assert_eq!(d.sent(), []);
}

#[test]
fn the_answer_has_the_lock_lights_of_the_source() {
    for (layout, data) in
        [(proto::LAYOUT_DEVICE, vec![1, 0b010]), (proto::LAYOUT_COMPUTER, vec![0b010]), (proto::LAYOUT_RELATIVE, vec![0b010])]
    {
        bench!(b, layout);
        b.configure();
        // SET_REPORT (output), then its data.
        let id = (layout == proto::LAYOUT_DEVICE) as u8;
        b.host().data.push_back(data.clone());
        b.host().setup.push_back([0x21, 9, id, 2, 0, 0, data.len() as u8, 0]);
        b.wait(4);
        let answer = b.serial(&frame(proto::T_PING, &[]));
        assert_eq!(answer, frame(proto::T_PONG, &[proto::VERSION, 1, 0b010, layout, 0]), "Caps Lock is on");
    }
}

/// Some DVRs take the movement of an absolute mouse from the Arduino, and from a device with
/// three interfaces only the clicks. So both show the source the same bytes.
#[test]
fn the_source_sees_the_same_reports_as_from_the_arduino() {
    let sketch = include_str!("../../arduino/tapkvm_hid_bridge/tapkvm_hid_bridge.ino");
    let list = sketch.split("REPORT_DESC[] PROGMEM = {").nth(1).unwrap().split("};").next().unwrap();
    let bytes: Vec<u8> = list
        .lines()
        .map(|l| l.split("//").next().unwrap())
        .flat_map(|l| l.split(','))
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(|w| match w {
            "ID_KEYBOARD" => 1,
            "ID_MOUSE_ABS" => 2,
            "ID_MOUSE_REL" => 3,
            hex => u8::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap(),
        })
        .collect();
    assert_eq!(bytes, proto::BRIDGE_DESC);
}

/// The answer to a frame about the firmware: its type and data.
fn reply(b: &mut Bench, kind: u8, data: &[u8]) -> Option<(u8, Vec<u8>)> {
    let mut p = proto::Parser::new();
    b.serial(&frame(kind, data)).into_iter().find_map(|byte| p.push(byte).map(|(k, d)| (k, d.to_vec())))
}
fn ask(b: &mut Bench) -> update::Here {
    let (kind, data) = reply(b, update::T_ASK, &[7; 8]).unwrap();
    assert_eq!(kind, update::T_HERE);
    update::Here::read(&data).unwrap()
}
fn result(kind: u8, status: u8) -> Option<(u8, Vec<u8>)> {
    Some((update::T_RESULT, vec![kind, status, 0, 0, 0, 0]))
}

#[test]
fn the_way_to_the_starter_needs_the_random_value_and_releases_everything_first() {
    bench!(b);
    b.configure();
    let here = ask(&mut b);
    assert_eq!((here.yours, here.who, here.chip, here.version), ([7; 8], update::WHO_FIRMWARE, update::CHIP_RP2040, 0x0107_0001));
    // Wrong, too short, and a value that was used already.
    for value in [&[0; 8][..], &here.mine] {
        assert_eq!(reply(&mut b, update::T_GO, value), result(update::T_GO, update::E_NONCE));
    }
    assert_eq!(reply(&mut b, update::T_GO, &[0; 7]), None);
    b.wait(1_000);
    assert_eq!(b.status.leave, None);
    let mine = ask(&mut b).mine;
    assert_ne!(mine, here.mine);
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    b.serial(&frame(proto::T_MOUSE_REL, &[1, 5, 5, 0]));
    b.sent();
    assert_eq!(reply(&mut b, update::T_GO, &mine), result(update::T_GO, update::OK));
    assert_eq!(b.status.leave, None, "not before the source has the releases");
    assert_eq!(b.sent(), [(1, report(1, &[0; 8])), (1, report(3, &[0; 4]))]);
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    assert_eq!(b.sent(), [], "nothing is pressed again");
    b.wait(GOODBYE_MS);
    assert_eq!(b.status.leave, Some(Leave::Starter));
}

#[test]
fn a_source_that_takes_nothing_does_not_stop_the_way_out() {
    bench!(b);
    b.configure();
    b.host().room = Some(0);
    let mine = ask(&mut b).mine;
    reply(&mut b, update::T_GO, &mine);
    b.wait(STALLED_MS - 1);
    assert_eq!(b.status.leave, None);
    b.wait(1);
    assert_eq!(b.status.leave, Some(Leave::Starter));
    // And with no source at all.
    bench!(b);
    let mine = ask(&mut b).mine;
    reply(&mut b, update::T_GO, &mine);
    b.wait(GOODBYE_MS);
    assert_eq!(b.status.leave, Some(Leave::Starter));
}

#[test]
fn the_usb_drive_needs_the_value_that_only_usb_showed() {
    bench!(b);
    b.configure();
    let mine = ask(&mut b).mine;
    assert_eq!(reply(&mut b, update::T_BOOTSEL, &mine), result(update::T_BOOTSEL, update::E_NONCE), "nothing is shown now");
    let mine = ask(&mut b).mine;
    let answer = b.serial(&frame(update::T_SHOW, &mine));
    b.wait(GOODBYE_MS);
    let Some(Leave::Show(value)) = b.status.leave else { panic!("{:?}", b.status) };
    assert!(value != mine && !answer.windows(4).any(|w| w == &value[..4]), "the serial line never has the value");
    // The next start shows it.
    for (sent, leave) in [(value, Leave::Bootsel), ([0; 8], Leave::Restart(0))] {
        let host = FakeUsb::default();
        let bus = UsbBusAllocator::new(host.clone());
        let mut b = Bench::with(&bus, host, setup(0, Some(value)));
        let status = if leave == Leave::Bootsel { update::OK } else { update::E_NONCE };
        assert_eq!(reply(&mut b, update::T_BOOTSEL, &sent), result(update::T_BOOTSEL, status));
        assert_eq!(reply(&mut b, update::T_BOOTSEL, &value), result(update::T_BOOTSEL, update::E_NONCE), "one try only");
        b.wait(GOODBYE_MS);
        assert_eq!(b.status.leave, Some(leave));
    }
    let host = FakeUsb::default();
    let bus = UsbBusAllocator::new(host.clone());
    let mut b = Bench::with(&bus, host, setup(0, Some(value)));
    b.wait(SHOWN_MS - 1);
    assert_eq!(b.status.leave, None);
    b.wait(2 + GOODBYE_MS);
    assert_eq!(b.status.leave, Some(Leave::Restart(0)), "the value is too old");
}

/// The source must have no way to change what this chip runs: each kind of request, known and
/// unknown, with and without data, and the frames of the serial line as USB data.
#[test]
fn nothing_from_usb_leads_out_of_the_firmware() {
    for layout in [proto::LAYOUT_DEVICE, proto::LAYOUT_COMPUTER, proto::LAYOUT_RELATIVE] {
        let host = FakeUsb::default();
        let bus = UsbBusAllocator::new(host.clone());
        let mut b = Bench::with(&bus, host, setup(layout, Some([5; 8])));
        b.configure();
        b.sent();
        let commands = [update::T_ASK, update::T_GO, update::T_SHOW, update::T_BOOTSEL].map(|k| frame(k, &[5; 8]));
        let mut answers = 0;
        for kind in 0..=255u8 {
            for request in 0..=255u8 {
                for (value, index, len) in [(0u16, 0u16, 0u16), (0x0301, 0x0409, 255), (0xFFFF, 0xFFFF, 12), (0x0200, 1, 12)] {
                    let [v, i, l] = [value, index, len].map(u16::to_le_bytes);
                    b.host().setup.push_back([kind, request, v[0], v[1], i[0], i[1], l[0], l[1]]);
                    // Data to the device: a command, as it would come on the serial line.
                    if kind & 0x80 == 0 && len > 0 {
                        b.host().data.push_back(commands[usize::from(request) % 4].clone());
                    }
                    for _ in 0..2 {
                        answers += b.serial(&[]).len();
                        assert_eq!(b.status.leave, None, "request {kind:#x} {request:#x} {value:#x}");
                    }
                    b.host().data.clear();
                    b.host().setup.clear();
                }
            }
            b.sent();
        }
        assert_eq!(answers, 0, "USB makes nothing on the serial line");
        assert!(b.bridge.nonce.is_none() && b.bridge.leaving.is_none());
        // The serial line still works after all this.
        assert_eq!(ask(&mut b).yours, [7; 8]);
    }
}
