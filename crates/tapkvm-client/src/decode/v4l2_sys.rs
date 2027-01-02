//! The calls of the kernel for `v4l2.rs`: decoders that take an H.264 stream and give NV12 in
//! memory of their own ("stateful", with planes). No logic here: only what needs a real device.
//! The structures are those of `linux/videodev2.h` on a 64-bit system.

use super::Size;
use super::rows::packed;
use super::v4l2::{Device, Filled, Ready, Stateful};
use super::worker::{Chip, LARGEST};
use std::fs::File;
use std::io::{Error, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::ptr::null_mut;
use std::time::Duration;

const QUERYCAP: u32 = 0x8068_5600;
const ENUM_FMT: u32 = 0xc040_5602;
const G_FMT: u32 = 0xc0d0_5604;
const S_FMT: u32 = 0xc0d0_5605;
const REQBUFS: u32 = 0xc014_5608;
const QUERYBUF: u32 = 0xc058_5609;
const QBUF: u32 = 0xc058_560f;
const DQBUF: u32 = 0xc058_5611;
const STREAMON: u32 = 0x4004_5612;
const STREAMOFF: u32 = 0x4004_5613;
const G_CTRL: u32 = 0xc008_561b;
const ENUM_FRAMESIZES: u32 = 0xc02c_564a;
const DQEVENT: u32 = 0x8088_5659;
const SUBSCRIBE_EVENT: u32 = 0x4020_565a;
const G_SELECTION: u32 = 0xc040_565e;

const H264: u32 = 0x3436_3248;
const NV12: u32 = 0x3231_564e;
/// NV12 with the colour in a memory of its own.
const NV12M: u32 = 0x3231_4d4e;
/// The side for the stream, and the side for the pictures.
const INPUT: u32 = 10;
const OUTPUT: u32 = 9;
const MMAP: u32 = 1;
const M2M_MPLANE: u32 = 0x4000;
const DEVICE_CAPS: u32 = 0x8000_0000;
const SOURCE_CHANGE: u32 = 5;
const COMPOSE: u32 = 0x100;
const MIN_PICTURES: u32 = 0x0098_0927;
const BAD: u32 = 0x40;
const INPUT_BUFFERS: u32 = 4;
/// The space for one access unit, also for a keyframe of a 4K picture.
const INPUT_BYTES: u32 = 4 << 20;

#[repr(C)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus: [u8; 32],
    version: u32,
    all: u32,
    device: u32,
    reserved: [u32; 3],
}

#[repr(C)]
struct FormatName {
    index: u32,
    kind: u32,
    flags: u32,
    text: [u8; 32],
    fourcc: u32,
    reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PlaneFormat {
    bytes: u32,
    pitch: u32,
    reserved: [u16; 6],
}

#[repr(C, align(8))]
struct Format {
    kind: u32,
    _space: u32,
    width: u32,
    height: u32,
    fourcc: u32,
    field: u32,
    colours: u32,
    planes: [PlaneFormat; 8],
    count: u8,
    more: [u8; 11],
    rest: [u8; 8],
}

#[repr(C)]
struct Request {
    count: u32,
    kind: u32,
    memory: u32,
    reserved: [u32; 2],
}

#[repr(C)]
struct Buffer {
    index: u32,
    kind: u32,
    used: u32,
    flags: u32,
    field: u32,
    time: [i64; 2],
    timecode: [u32; 4],
    sequence: u32,
    memory: u32,
    planes: *mut Plane,
    length: u32,
    reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Plane {
    used: u32,
    length: u32,
    offset: u64,
    data_offset: u32,
    reserved: [u32; 11],
}

#[repr(C, align(8))]
struct Event {
    kind: u32,
    rest: [u32; 33],
}

#[repr(C)]
struct Subscription {
    kind: u32,
    rest: [u32; 7],
}

#[repr(C)]
struct Selection {
    kind: u32,
    target: u32,
    flags: u32,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    reserved: [u32; 9],
}

#[repr(C)]
struct Sizes {
    index: u32,
    fourcc: u32,
    kind: u32,
    /// The smallest, the largest and the step: of the width, then of the height.
    step: [u32; 6],
    reserved: [u32; 2],
}

/// The sizes in the C header.
const _: () = assert!(
    size_of::<Capability>() == 104
        && size_of::<FormatName>() == 64
        && size_of::<Format>() == 208
        && size_of::<Request>() == 20
        && size_of::<Buffer>() == 88
        && std::mem::offset_of!(Buffer, time) == 24
        && std::mem::offset_of!(Buffer, planes) == 64
        && size_of::<Plane>() == 64
        && size_of::<Event>() == 136
        && size_of::<Subscription>() == 32
        && size_of::<Selection>() == 64
        && size_of::<Sizes>() == 44
);

/// A structure of this file with only zeros.
fn zero<T>() -> T {
    // SAFETY: only for the structures above. They have numbers and one pointer, and zero is good for each.
    unsafe { std::mem::zeroed() }
}

fn call<T>(device: &File, request: u32, arg: &mut T) -> std::io::Result<()> {
    loop {
        // SAFETY: the device is open. Each caller passes the structure of this request, with the size that the
        // number of the request names.
        if unsafe { libc::ioctl(device.as_raw_fd(), request as _, std::ptr::from_mut(arg)) } >= 0 {
            return Ok(());
        }
        let e = Error::last_os_error();
        if e.kind() != ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// Memory of the driver in this process.
struct Mapped {
    at: *mut u8,
    len: usize,
}

impl Mapped {
    fn new(device: &File, p: &Plane) -> Result<Self, String> {
        let len = p.length as usize;
        let offset = (p.offset & 0xffff_ffff) as libc::off_t;
        // SAFETY: the kernel selects the address. It checks the offset and the length, which are from the driver.
        let at = unsafe { libc::mmap(null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, device.as_raw_fd(), offset) };
        if at == libc::MAP_FAILED { Err(text(&Error::last_os_error())) } else { Ok(Self { at: at.cast(), len }) }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `len` bytes are mapped until `drop`. The device does not write into a buffer that it gave to us.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }

    fn fill(&mut self, data: &[u8]) -> bool {
        if data.len() > self.len {
            return false;
        }
        // SAFETY: as above, and the length is checked. The device reads the buffer only after QBUF.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.at, data.len()) };
        true
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: this is the whole mapping, and nothing has a reference to it.
        unsafe { libc::munmap(self.at.cast(), self.len) };
    }
}

fn text(e: &Error) -> String {
    format!("V4L2: {e}")
}

/// Where the picture is in a buffer.
struct Layout {
    pitch: usize,
    rows: usize,
    planes: usize,
    at: Size,
    size: Size,
}

pub struct Kernel {
    device: File,
    name: String,
    largest: (u32, u32),
    input: Vec<Mapped>,
    output: Vec<Vec<Mapped>>,
    layout: Option<Layout>,
}

/// The decoder after the first `pass_over`, in the order of the devices.
pub fn open(pass_over: usize) -> Option<Result<Box<dyn Chip>, String>> {
    let kernel = (0..64).filter_map(Kernel::find).nth(pass_over)?;
    Some(Ok(Box::new(Stateful::new(kernel))))
}

impl Kernel {
    /// `None`: no such device, or it is no decoder for H.264. Most devices are cameras.
    fn find(n: usize) -> Option<Self> {
        let device = File::options().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(format!("/dev/video{n}")).ok()?;
        let mut c: Capability = zero();
        call(&device, QUERYCAP, &mut c).ok()?;
        let can = if c.all & DEVICE_CAPS != 0 { c.device } else { c.all };
        let reads_h264 = (0..64)
            .map_while(|index| {
                let mut f = FormatName { index, kind: INPUT, ..zero() };
                call(&device, ENUM_FMT, &mut f).ok().map(|()| f.fourcc)
            })
            .any(|f| f == H264);
        if can & M2M_MPLANE == 0 || !reads_h264 {
            return None;
        }
        let card: Vec<u8> = c.card.iter().copied().take_while(|b| *b != 0).collect();
        let mut s = Sizes { fourcc: H264, ..zero() };
        // 1 is a list of single sizes. A driver without an answer: the size of each such chip.
        let known = call(&device, ENUM_FRAMESIZES, &mut s).is_ok() && s.kind != 1 && s.step[1] > 0 && s.step[4] > 0;
        let largest = if known { (s.step[1].min(LARGEST.0 as u32), s.step[4].min(LARGEST.1 as u32)) } else { (1920, 1088) };
        let name = String::from_utf8_lossy(&card).trim().to_string();
        Some(Self { device, name, largest, input: vec![], output: vec![], layout: None })
    }

    fn call<T>(&self, request: u32, arg: &mut T) -> Result<(), String> {
        call(&self.device, request, arg).map_err(|e| text(&e))
    }

    /// The buffers of one side, each with its planes.
    fn buffers(&self, kind: u32, count: u32, planes: usize) -> Result<Vec<Vec<Mapped>>, String> {
        let mut r = Request { count, kind, memory: MMAP, reserved: [0; 2] };
        self.call(REQBUFS, &mut r)?;
        (0..r.count)
            .map(|index| {
                let mut p: [Plane; 8] = zero();
                let mut b = Buffer { index, kind, memory: MMAP, planes: p.as_mut_ptr(), length: planes as u32, ..zero() };
                self.call(QUERYBUF, &mut b)?;
                p.iter().take(planes).map(|p| Mapped::new(&self.device, p)).collect()
            })
            .collect()
    }

    /// The next buffer that the device is ready with: its number, its time and its flags.
    fn take(&self, kind: u32) -> Result<Option<(usize, u32, u32)>, String> {
        let mut p: [Plane; 8] = zero();
        let mut b = Buffer { kind, memory: MMAP, planes: p.as_mut_ptr(), length: 8, ..zero() };
        match call(&self.device, DQBUF, &mut b) {
            Ok(()) => {
                let empty = kind == OUTPUT && p[0].used == 0;
                Ok(Some((b.index as usize, b.time[0] as u32, if empty { b.flags | BAD } else { b.flags })))
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(text(&e)),
        }
    }

    fn off(&self, kind: u32) {
        let mut k = kind as i32;
        let _ = call(&self.device, STREAMOFF, &mut k);
    }
}

impl Device for Kernel {
    fn name(&self) -> String {
        if self.name.is_empty() { "decoder of the board".into() } else { self.name.clone() }
    }

    fn largest(&self) -> (u32, u32) {
        self.largest
    }

    fn start_input(&mut self, size: Size) -> Result<usize, String> {
        let mut f = Format { kind: INPUT, width: size.0 as u32, height: size.1 as u32, fourcc: H264, field: 1, count: 1, ..zero() };
        f.planes[0].bytes = INPUT_BYTES;
        self.call(S_FMT, &mut f)?;
        if f.fourcc != H264 {
            return Err("the decoder does not take H.264".into());
        }
        let mut s = Subscription { kind: SOURCE_CHANGE, rest: [0; 7] };
        self.call(SUBSCRIBE_EVENT, &mut s)?;
        self.input = self.buffers(INPUT, INPUT_BUFFERS, 1)?.into_iter().flatten().collect();
        let mut kind = INPUT as i32;
        self.call(STREAMON, &mut kind)?;
        Ok(self.input.len())
    }

    fn send(&mut self, slot: usize, au: &[u8], stamp: u32) -> Result<(), String> {
        let space = self.input.get_mut(slot).ok_or("a wrong buffer")?;
        if !space.fill(au) {
            return Err("an access unit that is too long for the decoder".into());
        }
        let mut p: [Plane; 8] = zero();
        p[0].used = au.len() as u32;
        p[0].length = space.len as u32;
        let time = [i64::from(stamp), 0];
        let mut b = Buffer { index: slot as u32, kind: INPUT, field: 1, time, memory: MMAP, planes: p.as_mut_ptr(), length: 1, ..zero() };
        self.call(QBUF, &mut b)
    }

    fn wait(&mut self, time: Duration) -> Result<Ready, String> {
        let mut p = libc::pollfd { fd: self.device.as_raw_fd(), events: libc::POLLIN | libc::POLLOUT | libc::POLLPRI, revents: 0 };
        // SAFETY: one structure on this stack, and the count is one.
        unsafe { libc::poll(&mut p, 1, time.as_millis().clamp(1, 1000) as _) };
        if p.revents & (p.events) == 0 && p.revents != 0 {
            // No buffer is in the device at this moment. The end of the wait decides.
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut ready = Ready::default();
        let mut e: Event = zero();
        // The first number after the kind: what changed. 1 is the size.
        while call(&self.device, DQEVENT, &mut e).is_ok() {
            ready.changed |= e.kind == SOURCE_CHANGE && e.rest[1] & 1 != 0;
        }
        ready.free = self.take(INPUT)?.map(|(slot, ..)| slot);
        if self.layout.is_some() {
            ready.picture = self.take(OUTPUT)?.map(|(slot, stamp, flags)| Filled { slot, stamp, bad: flags & BAD != 0 });
        }
        Ok(ready)
    }

    fn start_output(&mut self, size: Size) -> Result<(), String> {
        let mut f = Format { kind: OUTPUT, ..zero() };
        self.call(G_FMT, &mut f)?;
        for fourcc in [NV12, NV12M] {
            f.fourcc = fourcc;
            f.count = if fourcc == NV12 { 1 } else { 2 };
            f.planes = zero();
            self.call(S_FMT, &mut f)?;
            if f.fourcc == fourcc {
                break;
            }
        }
        let planes = match f.fourcc {
            NV12 => 1,
            NV12M if f.planes[0].pitch == f.planes[1].pitch => 2,
            _ => return Err("the decoder gives no NV12".into()),
        };
        // Kind 1 is the older name of this side, which each kernel takes here.
        let mut s = Selection { kind: 1, target: COMPOSE, ..zero() };
        let known = call(&self.device, G_SELECTION, &mut s).is_ok() && (s.width as usize, s.height as usize) == size;
        let at = if known { (s.left.max(0) as usize, s.top.max(0) as usize) } else { (0, 0) };
        self.layout = Some(Layout { pitch: f.planes[0].pitch as usize, rows: f.height as usize, planes, at, size });
        let mut least = [MIN_PICTURES, 0];
        let count = if call(&self.device, G_CTRL, &mut least).is_ok() { least[1].clamp(1, 28) + 3 } else { 8 };
        self.output = self.buffers(OUTPUT, count, planes)?;
        for slot in 0..self.output.len() {
            self.give_back(slot)?;
        }
        let mut kind = OUTPUT as i32;
        self.call(STREAMON, &mut kind)
    }

    fn read(&self, slot: usize) -> Result<Vec<u8>, String> {
        let wrong = "a picture of a wrong size";
        let (l, b) = (self.layout.as_ref().ok_or(wrong)?, self.output.get(slot).ok_or(wrong)?);
        let first = b.first().ok_or(wrong)?.bytes();
        let nv12 = if l.planes == 1 {
            packed(first, l.pitch, l.rows, l.at, l.size)
        } else {
            let light = l.pitch.checked_mul(l.rows).and_then(|n| first.get(..n)).ok_or(wrong)?;
            packed(&[light, b.get(1).ok_or(wrong)?.bytes()].concat(), l.pitch, l.rows, l.at, l.size)
        };
        nv12.ok_or_else(|| wrong.into())
    }

    fn give_back(&mut self, slot: usize) -> Result<(), String> {
        let planes = self.output.get(slot).ok_or("a wrong buffer")?;
        let mut p: [Plane; 8] = zero();
        for (p, m) in p.iter_mut().zip(planes) {
            p.length = m.len as u32;
        }
        let length = planes.len() as u32;
        let mut b = Buffer { index: slot as u32, kind: OUTPUT, memory: MMAP, planes: p.as_mut_ptr(), length, ..zero() };
        self.call(QBUF, &mut b)
    }

    fn stop(&mut self) {
        self.off(INPUT);
        self.off(OUTPUT);
        // The mappings go first: the kernel keeps the buffers as long as they are in use.
        self.input.clear();
        self.output.clear();
        self.layout = None;
        for kind in [INPUT, OUTPUT] {
            let _ = call(&self.device, REQBUFS, &mut Request { count: 0, kind, memory: MMAP, reserved: [0; 2] });
        }
        let mut e: Event = zero();
        while call(&self.device, DQEVENT, &mut e).is_ok() {}
    }
}
