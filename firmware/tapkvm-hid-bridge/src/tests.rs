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
        host.sent.push((ep.index(), buf.to_vec()));
        Ok(buf.len())
    }
    fn read(&self, _: EndpointAddress, buf: &mut [u8]) -> Result<usize> {
        let packet = self.0.lock().unwrap().setup.pop_front().ok_or(UsbError::WouldBlock)?;
        buf[..8].copy_from_slice(&packet);
        Ok(8)
    }
    fn set_stalled(&self, _: EndpointAddress, _: bool) {}
    fn is_stalled(&self, _: EndpointAddress) -> bool {
        false
    }
    fn suspend(&self) {}
    fn resume(&self) {}
    fn poll(&self) -> PollResult {
        match self.0.lock().unwrap().setup.is_empty() {
            true => PollResult::None,
            false => PollResult::Data { ep_out: 0, ep_in_complete: 0, ep_setup: 1 },
        }
    }
}

struct Bench<'a> {
    host: FakeUsb,
    bridge: Bridge<'a, FakeUsb>,
}

impl<'a> Bench<'a> {
    fn new(bus: &'a UsbBusAllocator<FakeUsb>, host: FakeUsb) -> Self {
        Self { host, bridge: Bridge::new(bus) }
    }
    /// The source sends a control request, and the device answers with these packets.
    fn control(&mut self, setup: [u8; 8]) -> Vec<Vec<u8>> {
        self.host.0.lock().unwrap().setup.push_back(setup);
        self.serial(&[]);
        self.sent().into_iter().map(|(ep, d)| if ep == 0 { d } else { panic!("a report in a control request") }).collect()
    }
    fn configure(&mut self) {
        self.control([0x00, 9, 1, 0, 0, 0, 0, 0]);
        assert!(self.bridge.poll(|_| 0, |_| ()), "SET_CONFIGURATION did not set up the device");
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
            self.bridge.poll(read, |f| answer.extend_from_slice(f));
        }
        answer
    }
    fn sent(&self) -> Vec<(usize, Vec<u8>)> {
        std::mem::take(&mut self.host.0.lock().unwrap().sent)
    }
}

macro_rules! bench {
    ($name:ident) => {
        let host = FakeUsb::default();
        let bus = UsbBusAllocator::new(host.clone());
        let mut $name = Bench::new(&bus, host);
    };
}

/// A report as the source gets it: its number, then the data.
fn report(id: u8, data: &[u8]) -> Vec<u8> {
    [&[id], data].concat()
}
fn keys() -> (usize, Vec<u8>) {
    (1, report(1, &KEYS))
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
    let pong = frame(proto::T_PONG, &[proto::VERSION, 1]);
    assert_eq!(b.serial(&line), [pong.clone(), pong].concat());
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
    assert_eq!(b.serial(&ping), frame(proto::T_PONG, &[proto::VERSION, 0]));
    b.configure();
    assert_eq!(b.serial(&ping), frame(proto::T_PONG, &[proto::VERSION, 1]));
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
    assert_eq!(b.serial(&frame(proto::T_PING, &[])), frame(proto::T_PONG, &[proto::VERSION, 0]));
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
    let sent = b.sent();
    assert_eq!(sent.iter().map(|(ep, d)| (*ep, d.len())).collect::<Vec<_>>(), [(0, 18), (1, 9)], "the answer, then the report");
}

#[test]
fn a_busy_endpoint_gets_the_report_later_and_never_blocks_for_ever() {
    bench!(b);
    b.configure();
    b.host.0.lock().unwrap().busy = 100;
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    assert_eq!(b.sent(), [keys()]);
    b.host.0.lock().unwrap().busy = 1_000_000; // much longer than the bridge waits
    b.serial(&frame(proto::T_KEYBOARD, &KEYS));
    assert_eq!(b.sent(), []);
    assert_eq!(b.serial(&frame(proto::T_PING, &[])), frame(proto::T_PONG, &[proto::VERSION, 1]));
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
