//! Tests of `decode/videotoolbox.rs` with stand-ins for the functions of macOS. They count
//! the references of each object, copy what the real ones copy, and decode with OpenH264.
//! On a Mac, the last tests also use the real functions.

use super::*;
use crate::decode::tests::{SIZE, aus, nv12_of};
use std::cell::{Cell, RefCell};
use tapkvm_proto::h264::{Reader, low_delay};

/// What goes wrong.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Fault {
    #[default]
    None,
    /// An error of the function, by the first letters of its name in macOS.
    Fails(&'static str),
    /// The error comes with the picture, as for a damaged stream.
    BadPicture,
    NoPicture,
    /// The picture comes late, from another thread.
    Late,
    /// As the real one: more rows and more bytes in a row than the picture has.
    Padded,
    OtherFormat,
    SmallRows,
    TooSmall,
    NoData,
    /// No picture could be so large: the sizes only say so.
    Huge,
}

#[derive(Default)]
struct World {
    fault: Cell<Fault>,
    /// The objects that were not given back.
    alive: Cell<isize>,
    pools: Cell<isize>,
    sessions: Cell<usize>,
    locked: Cell<isize>,
    /// The options of the last session: only hardware, and the pixel format.
    asked: Cell<(bool, u32)>,
    late: RefCell<Option<std::thread::JoinHandle<()>>>,
}

thread_local!(static WORLD: World = World::default());

fn world<T>(f: impl FnOnce(&World) -> T) -> T {
    WORLD.with(f)
}

fn fails(name: &str) -> bool {
    world(|w| matches!(w.fault.get(), Fault::Fails(n) if name.starts_with(n)))
}

enum Kind {
    /// Lives as long as the program, as the constants of macOS do.
    Constant,
    Number(i32),
    Dictionary(Ref, Ref),
    /// The parameter sets with start codes.
    Format(Vec<u8>),
    Block(RefCell<Vec<u8>>),
    Sample(Ref, Ref),
    Session(RefCell<openh264::decoder::Decoder>, Ref, Callback, usize, Cell<bool>),
    Picture {
        size: Size,
        stride: usize,
        planes: [Vec<u8>; 2],
    },
}

struct Thing {
    count: Cell<isize>,
    kind: Kind,
}

fn make(kind: Kind) -> Ref {
    world(|w| w.alive.set(w.alive.get() + 1));
    Box::into_raw(Box::new(Thing { count: Cell::new(1), kind })).cast_const().cast()
}

fn thing<'a>(r: Ref) -> &'a Thing {
    assert!(!r.is_null(), "an object that is not there");
    let t = unsafe { &*r.cast::<Thing>() };
    assert!(t.count.get() > 0, "an object that was given back");
    t
}

unsafe extern "C" fn retain(r: Ref) -> Ref {
    let t = thing(r);
    t.count.set(t.count.get() + 1);
    r
}

unsafe extern "C" fn release(r: Ref) {
    let t = thing(r);
    if matches!(t.kind, Kind::Constant) {
        return;
    }
    t.count.set(t.count.get() - 1);
    if t.count.get() > 0 {
        return;
    }
    match &t.kind {
        Kind::Dictionary(a, b) | Kind::Sample(a, b) => unsafe {
            release(*a);
            release(*b);
        },
        Kind::Session(_, format, _, _, ended) => {
            assert!(ended.get(), "a session needs its end before it is given back");
            unsafe { release(*format) };
        }
        _ => {}
    }
    world(|w| w.alive.set(w.alive.get() - 1));
    drop(unsafe { Box::from_raw(r.cast_mut().cast::<Thing>()) });
}

unsafe extern "C" fn pool_push() -> *mut c_void {
    world(|w| w.pools.set(w.pools.get() + 1));
    std::ptr::without_provenance_mut(77)
}

unsafe extern "C" fn pool_pop(p: *mut c_void) {
    assert_eq!(p.addr(), 77);
    world(|w| w.pools.set(w.pools.get() - 1));
}

unsafe extern "C" fn number(_: Ref, kind: isize, value: *const c_void) -> Ref {
    assert_eq!(kind, 3, "32 bits with a sign");
    make(Kind::Number(unsafe { *value.cast::<i32>() }))
}

static KEY_CALLBACKS: u64 = 1;
static VALUE_CALLBACKS: u64 = 2;

unsafe extern "C" fn dictionary(_: Ref, keys: *const Ref, values: *const Ref, n: isize, kc: *const c_void, vc: *const c_void) -> Ref {
    assert_eq!((n, kc, vc), (1, (&raw const KEY_CALLBACKS).cast(), (&raw const VALUE_CALLBACKS).cast()));
    let (k, v) = unsafe { (retain(*keys), retain(*values)) };
    make(Kind::Dictionary(k, v))
}

unsafe extern "C" fn format(_: Ref, n: usize, sets: *const *const u8, sizes: *const usize, header: c_int, out: *mut Ref) -> i32 {
    assert_eq!(header, 4);
    if fails("CMVideoFormat") {
        return -12712;
    }
    let (sets, sizes) = unsafe { (std::slice::from_raw_parts(sets, n), std::slice::from_raw_parts(sizes, n)) };
    let mut all = vec![];
    for (s, len) in sets.iter().zip(sizes) {
        all.extend([0, 0, 0, 1]);
        all.extend_from_slice(unsafe { std::slice::from_raw_parts(*s, *len) });
    }
    unsafe { *out = make(Kind::Format(all)) };
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn block(
    _: Ref,
    memory: *mut c_void,
    len: usize,
    _: Ref,
    _: *const c_void,
    at: usize,
    used: usize,
    flags: u32,
    out: *mut Ref,
) -> i32 {
    assert!(memory.is_null() && at == 0 && used == len && flags == 1);
    if fails("CMBlockBufferCreate") {
        return -12700;
    }
    unsafe { *out = make(Kind::Block(RefCell::new(vec![0; len]))) };
    0
}

unsafe extern "C" fn block_fill(from: *const c_void, to: Ref, at: usize, len: usize) -> i32 {
    if fails("CMBlockBufferReplace") {
        return -12702;
    }
    let Kind::Block(b) = &thing(to).kind else { panic!("not a block") };
    b.borrow_mut()[at..at + len].copy_from_slice(unsafe { std::slice::from_raw_parts(from.cast(), len) });
    0
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn sample(
    _: Ref,
    data: Ref,
    format: Ref,
    n: isize,
    times: isize,
    _: *const c_void,
    sizes: isize,
    size: *const usize,
    out: *mut Ref,
) -> i32 {
    assert_eq!((n, times, sizes), (1, 0, 1));
    if fails("CMSample") {
        return -12731;
    }
    let Kind::Block(b) = &thing(data).kind else { panic!("not a block") };
    assert_eq!(b.borrow().len(), unsafe { *size });
    unsafe { *out = make(Kind::Sample(retain(data), retain(format))) };
    0
}

unsafe extern "C" fn session(_: Ref, format: Ref, hardware: Ref, output: Ref, call: *const CallbackRecord, out: *mut Ref) -> i32 {
    if fails("VTDecompressionSessionCreate") {
        return -12906;
    }
    let only = !hardware.is_null() && {
        let Kind::Dictionary(k, v) = thing(hardware).kind else { panic!("not a dictionary") };
        assert_eq!((k, v), (constant("kVTVideo"), constant("kCFBooleanTrue")));
        true
    };
    let Kind::Dictionary(k, v) = thing(output).kind else { panic!("not a dictionary") };
    assert_eq!(k, constant("kCVPixel"));
    let Kind::Number(pixels) = thing(v).kind else { panic!("not a number") };
    world(|w| {
        w.asked.set((only, pixels as u32));
        w.sessions.set(w.sessions.get() + 1);
    });
    let (call, dec) = (unsafe { &*call }, RefCell::new(openh264::decoder::Decoder::new().unwrap()));
    unsafe { *out = make(Kind::Session(dec, retain(format), call.callback, call.value.expose_provenance(), Cell::new(false))) };
    0
}

const NO_TIME: Time = Time { value: 0, timescale: 0, flags: 0, epoch: 0 };

unsafe extern "C" fn decode(s: Ref, sample: Ref, flags: u32, _: *mut c_void, _: *mut u32) -> i32 {
    assert_eq!(flags, 0, "the picture comes at once");
    if fails("VTDecompressionSessionDecode") {
        return -12909;
    }
    let Kind::Session(dec, _, callback, value, ended) = &thing(s).kind else { panic!("not a session") };
    assert!(!ended.get());
    let Kind::Sample(data, format) = thing(sample).kind else { panic!("not a sample") };
    let (Kind::Block(data), Kind::Format(sets)) = (&thing(data).kind, &thing(format).kind) else { panic!("not a sample") };
    // Lengths to start codes: a length that is wrong ends here.
    let (data, mut au) = (data.borrow(), sets.clone());
    let mut rest = &data[..];
    while let Some((len, more)) = rest.split_first_chunk::<4>() {
        let (unit, more) = more.split_at(u32::from_be_bytes(*len) as usize);
        au.extend([0, 0, 0, 1]);
        au.extend_from_slice(unit);
        rest = more;
    }
    assert!(rest.is_empty());
    let fault = world(|w| w.fault.get());
    let (callback, value) = (*callback, *value);
    let call = move |status, picture: usize| unsafe {
        callback(
            std::ptr::with_exposed_provenance_mut(value),
            null_mut(),
            status,
            0,
            std::ptr::with_exposed_provenance(picture),
            NO_TIME,
            NO_TIME,
        )
    };
    let got = nv12_of(&mut dec.borrow_mut(), &low_delay(&au, Reader::OpenH264));
    let ((w, h), nv12) = match got {
        Ok(p) if !matches!(fault, Fault::BadPicture | Fault::NoPicture) => p,
        Err(_) | Ok(_) if fault == Fault::NoPicture => {
            call(0, 0);
            return 0;
        }
        _ => {
            call(-12909, 0);
            return 0;
        }
    };
    let (stride, rows) = match fault {
        Fault::Padded | Fault::Late => (w + 64, h + 8),
        Fault::SmallRows => (w - 2, h),
        _ => (w, h),
    };
    // The space has another value than the picture: a wrong copy shows it.
    let pad = |rows_in: &[u8], rows: usize| {
        let mut out = vec![0xEE; stride * rows];
        for (to, from) in out.chunks_mut(stride).zip(rows_in.chunks(w)) {
            to[..w.min(stride)].copy_from_slice(&from[..w.min(stride)]);
        }
        out
    };
    let planes = [pad(&nv12[..w * h], rows), pad(&nv12[w * h..], rows / 2)];
    let size = match fault {
        Fault::Huge => (1 << 40, 1 << 40),
        Fault::TooSmall => (w - 1, rows),
        Fault::Padded | Fault::Late => (w + 16, rows),
        _ => (w, rows),
    };
    // The rows say the same as the size: only the limit of the size can stop it.
    let stride = if fault == Fault::Huge { size.0 } else { stride };
    let picture = make(Kind::Picture { size, stride, planes });
    if fault == Fault::Late {
        let address = picture.expose_provenance();
        let late = std::thread::spawn(move || {
            std::thread::yield_now();
            call(0, address)
        });
        world(|w| *w.late.borrow_mut() = Some(late));
    } else {
        call(0, picture.expose_provenance());
    }
    // The decoder keeps a picture until the wait.
    LAST.with(|l| l.set(picture));
    if fault != Fault::Late {
        settle();
    }
    0
}

thread_local!(static LAST: Cell<Ref> = const { Cell::new(null()) });

fn settle() {
    if let Some(l) = world(|w| w.late.borrow_mut().take()) {
        l.join().unwrap();
    }
    let p = LAST.with(|l| l.replace(null()));
    if !p.is_null() {
        unsafe { release(p) };
    }
}

unsafe extern "C" fn wait(_: Ref) -> i32 {
    settle();
    if fails("VTDecompressionSessionWait") { -12903 } else { 0 }
}

unsafe extern "C" fn invalidate(s: Ref) {
    let Kind::Session(.., ended) = &thing(s).kind else { panic!("not a session") };
    ended.set(true);
}

fn on_plane<T>(p: Ref, n: usize, f: impl Fn(Size, usize, &Vec<u8>) -> T) -> T {
    let Kind::Picture { size, stride, planes } = &thing(p).kind else { panic!("not a picture") };
    f(if n == 0 { *size } else { (size.0 / 2, size.1 / 2) }, *stride, &planes[n])
}

unsafe extern "C" fn lock(_: Ref, flags: u64) -> i32 {
    assert_eq!(flags, 1);
    if fails("CVPixelBufferLock") {
        return -6660;
    }
    world(|w| w.locked.set(w.locked.get() + 1));
    0
}
unsafe extern "C" fn unlock(_: Ref, flags: u64) -> i32 {
    assert_eq!(flags, 1);
    world(|w| w.locked.set(w.locked.get() - 1));
    0
}
unsafe extern "C" fn pixel_format(p: Ref) -> u32 {
    on_plane(p, 0, |_, _, _| if world(|w| w.fault.get()) == Fault::OtherFormat { 32 } else { world(|w| w.asked.get().1) })
}
unsafe extern "C" fn planes(p: Ref) -> usize {
    on_plane(p, 0, |_, _, _| 2)
}
unsafe extern "C" fn plane_width(p: Ref, n: usize) -> usize {
    on_plane(p, n, |s, _, _| s.0)
}
unsafe extern "C" fn plane_height(p: Ref, n: usize) -> usize {
    on_plane(p, n, |s, _, _| s.1)
}
unsafe extern "C" fn plane_stride(p: Ref, n: usize) -> usize {
    on_plane(p, n, |_, stride, _| stride)
}
unsafe extern "C" fn plane_data(p: Ref, n: usize) -> *mut c_void {
    assert_eq!(world(|w| w.locked.get()), 1, "read only while it is locked");
    if world(|w| w.fault.get()) == Fault::NoData {
        return null_mut();
    }
    on_plane(p, n, |_, _, data| data.as_ptr().cast_mut().cast())
}

/// The constants that hold an object: the address of a place that holds the object.
fn constant_place(name: &str) -> NonNull<c_void> {
    thread_local!(static PLACES: [&'static Ref; 3] = std::array::from_fn(|_| {
        let t = Box::leak(Box::new(Thing { count: Cell::new(1), kind: Kind::Constant }));
        &*Box::leak(Box::new((&raw const *t).cast()))
    }));
    let n = ["kCFBooleanTrue", "kCVPixel", "kVTVideo"].iter().position(|n| name.starts_with(n)).unwrap();
    PLACES.with(|p| NonNull::from(p[n]).cast())
}

fn constant(name: &str) -> Ref {
    unsafe { *constant_place(name).cast::<Ref>().as_ptr() }
}

/// As `dlsym`, without the function `missing`.
fn find(name: &CStr, missing: &str) -> Option<NonNull<c_void>> {
    let name = name.to_str().unwrap();
    if name == missing {
        return None;
    }
    NonNull::new(match name {
        "objc_autoreleasePoolPush" => pool_push as *mut c_void,
        "objc_autoreleasePoolPop" => pool_pop as *mut c_void,
        "CFRetain" => retain as *mut c_void,
        "CFRelease" => release as *mut c_void,
        "CFNumberCreate" => number as *mut c_void,
        "CFDictionaryCreate" => dictionary as *mut c_void,
        "CMVideoFormatDescriptionCreateFromH264ParameterSets" => format as *mut c_void,
        "CMBlockBufferCreateWithMemoryBlock" => block as *mut c_void,
        "CMBlockBufferReplaceDataBytes" => block_fill as *mut c_void,
        "CMSampleBufferCreateReady" => sample as *mut c_void,
        "VTDecompressionSessionCreate" => session as *mut c_void,
        "VTDecompressionSessionDecodeFrame" => decode as *mut c_void,
        "VTDecompressionSessionWaitForAsynchronousFrames" => wait as *mut c_void,
        "VTDecompressionSessionInvalidate" => invalidate as *mut c_void,
        "CVPixelBufferLockBaseAddress" => lock as *mut c_void,
        "CVPixelBufferUnlockBaseAddress" => unlock as *mut c_void,
        "CVPixelBufferGetPixelFormatType" => pixel_format as *mut c_void,
        "CVPixelBufferGetPlaneCount" => planes as *mut c_void,
        "CVPixelBufferGetWidthOfPlane" => plane_width as *mut c_void,
        "CVPixelBufferGetHeightOfPlane" => plane_height as *mut c_void,
        "CVPixelBufferGetBytesPerRowOfPlane" => plane_stride as *mut c_void,
        "CVPixelBufferGetBaseAddressOfPlane" => plane_data as *mut c_void,
        "kCFTypeDictionaryKeyCallBacks" => (&raw const KEY_CALLBACKS).cast_mut().cast(),
        "kCFTypeDictionaryValueCallBacks" => (&raw const VALUE_CALLBACKS).cast_mut().cast(),
        _ => constant_place(name).as_ptr(),
    })
}

pub fn chip(fault: Fault) -> VideoToolbox {
    world(|w| w.fault.set(fault));
    let api = unsafe { Api::load(&|n| find(n, "")) }.unwrap();
    VideoToolbox::new(Box::leak(Box::new(api)), "Apple M0".into(), true)
}

/// Each object was given back, each pool emptied, each picture unlocked.
fn nothing_is_left() {
    assert_eq!(world(|w| (w.alive.get(), w.pools.get(), w.locked.get())), (0, 0, 0), "objects, pools, locks");
}

/// What OpenH264 makes of the stream.
fn right() -> Vec<(Size, Vec<u8>)> {
    let mut dec = openh264::decoder::Decoder::new().unwrap();
    aus().iter().map(|au| nv12_of(&mut dec, &low_delay(au, Reader::OpenH264)).unwrap()).collect()
}

#[test]
fn each_picture_comes_at_once_and_is_right() {
    for fault in [Fault::None, Fault::Padded, Fault::Late] {
        let mut c = chip(fault);
        assert_eq!((c.api(), c.name().as_str(), c.largest()), ("videotoolbox", "Apple M0", (4096, 2304)));
        for (i, (au, right)) in aus().iter().zip(right()).enumerate() {
            let got = c.decode(au).unwrap().unwrap_or_else(|| panic!("{fault:?}: no picture {i}"));
            assert!(got == right, "{fault:?}: picture {i} is wrong");
        }
        assert_eq!(world(|w| (w.sessions.take(), w.asked.get())), (1, (true, NV12)), "one decoder, only in hardware");
        drop(c);
        nothing_is_left();
    }
}

#[test]
fn a_fault_is_an_error_with_its_number() {
    for (fault, why) in [
        (Fault::Fails("CMVideoFormat"), "VideoToolbox: the format: error -12712"),
        (Fault::Fails("VTDecompressionSessionCreate"), "VideoToolbox: no hardware decoder for this video: error -12906"),
        (Fault::Fails("CMBlockBufferCreate"), "VideoToolbox: memory: error -12700"),
        (Fault::Fails("CMBlockBufferReplace"), "VideoToolbox: memory: error -12702"),
        (Fault::Fails("CMSample"), "VideoToolbox: the sample: error -12731"),
        (Fault::Fails("VTDecompressionSessionDecode"), "VideoToolbox: error -12909"),
        (Fault::Fails("VTDecompressionSessionWait"), "VideoToolbox: error -12903"),
        (Fault::Fails("CVPixelBufferLock"), "the picture cannot be read: error -6660"),
        (Fault::BadPicture, "VideoToolbox: error -12909"),
        (Fault::OtherFormat, "a picture of an unknown kind (0x20)"),
        (Fault::SmallRows, "a picture of a wrong size (320×240)"),
        (Fault::NoData, "a picture of a wrong size (320×240)"),
        (Fault::TooSmall, "a picture of a wrong size (319×240)"),
    ] {
        let mut c = chip(fault);
        assert_eq!(c.decode(aus()[0]), Err(why.into()), "{fault:?}");
        // After the fault, the same decoder can go on.
        world(|w| w.fault.set(Fault::None));
        assert!(c.decode(aus()[0]).is_ok_and(|p| p.is_some()), "{fault:?}");
        drop(c);
        nothing_is_left();
    }
    let mut c = chip(Fault::NoPicture);
    assert_eq!(c.decode(aus()[0]), Ok(None));
    // A size that is not possible: nothing is read there.
    let mut c = chip(Fault::None);
    assert!(c.decode(aus()[0]).is_ok_and(|p| p.is_some()));
    world(|w| w.fault.set(Fault::Huge));
    c.size = None;
    assert_eq!(c.decode(aus()[1]), Err(format!("a picture of a wrong size ({0}×{0})", 1u64 << 40)));
}

/// An older or newer macOS without one of the functions: an error, never a call to nowhere.
#[test]
fn a_function_that_is_missing_is_named() {
    let names = RefCell::new(vec![]);
    let all = |n: &CStr| {
        names.borrow_mut().push(n.to_str().unwrap().to_string());
        find(n, "")
    };
    assert!(unsafe { Api::load(&all) }.is_ok());
    let names = names.into_inner();
    assert_eq!(names.len(), 27);
    for name in names {
        assert_eq!(unsafe { Api::load(&|n| find(n, &name)) }.err(), Some(format!("this macOS has no {name}")));
    }
}

/// The same parameter sets come with each keyframe: only other ones make a new decoder.
#[test]
fn a_new_decoder_only_for_new_parameters() {
    let mut c = chip(Fault::None);
    let key = aus()[0];
    let sessions = || world(|w| w.sessions.get());
    for _ in 0..3 {
        assert!(c.decode(key).unwrap().is_some());
    }
    assert_eq!(sessions(), 1);
    // The same stream from another encoder: 640x360, then back.
    let other = &crate::decode::TestClip::new(640, 360).unwrap().aus[0];
    assert_eq!(c.decode(other).unwrap().map(|p| p.0), Some((640, 360)));
    assert_eq!(sessions(), 2);
    assert_eq!(c.decode(key).unwrap().map(|p| p.0), Some(SIZE));
    assert_eq!(sessions(), 3);
    c.reset().unwrap();
    assert_eq!(c.decode(aus()[1]), Err("a picture before its parameter sets".into()));
    assert!(c.decode(key).unwrap().is_some());
    assert_eq!(sessions(), 4);
    drop(c);
    nothing_is_left();
}

/// The numbers of the picture must not be changed: VideoToolbox gets the range of the stream.
#[test]
fn a_stream_with_full_range_stays_so() {
    let sps = |au: &[u8]| h264::nals(au).map(|r| au[r].to_vec()).find(|n| n[0] & 31 == 7).unwrap();
    let mut sets = split(aus()[0]).unwrap().0;
    assert_eq!((sets.full_range, &sets.sps), (false, &vec![sps(aus()[0])]));
    sets.full_range = true;
    let c = chip(Fault::None);
    drop(Session::new(c.api, &sets, false));
    assert_eq!(world(|w| w.asked.get()), (false, NV12_FULL));
    nothing_is_left();
}

/// The access units come from the network.
#[test]
fn damaged_input_is_harmless() {
    let mut c = chip(Fault::None);
    assert_eq!(c.decode(&[]), Ok(None));
    assert_eq!(c.decode(&[0, 0, 1]), Ok(None));
    assert_eq!(c.decode(&[0, 0, 1, 0x65, 1, 2]), Err("a picture before its parameter sets".into()));
    let many = |kind: u8, n: u16| (0..n).flat_map(|i| [&[0, 0, 1, kind][..], &(i | 0x8080).to_be_bytes()].concat()).collect::<Vec<u8>>();
    assert_eq!(c.decode(&many(0x67, 32)), Ok(None));
    assert_eq!(c.decode(&many(0x67, 33)), Err("too many parameter sets".into()));
    assert_eq!(c.decode(&many(0x68, 600)), Err("too many parameter sets".into()));
    c.reset().unwrap();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as usize
    };
    for i in 0..400 {
        let mut au = aus()[i % 4].to_vec();
        for _ in 0..1 + rnd() % 3 {
            // Often in the parameter sets, at the start.
            let at = rnd() % if i % 2 == 0 { 60 } else { au.len() };
            au[at] = rnd() as u8;
        }
        au.truncate(au.len() - rnd() % au.len());
        if let Ok(Some(((w, h), p))) = c.decode(&au) {
            assert_eq!(p.len(), w * h * 3 / 2);
        }
    }
    drop(c);
    nothing_is_left();
}

/// The real functions of this Mac. A virtual Mac has no video hardware, so the software
/// decoder of macOS is good too: it takes the same way.
#[cfg(target_os = "macos")]
#[test]
fn the_real_videotoolbox_gives_the_same_pictures() {
    let api: &'static Api = Box::leak(Box::new(crate::decode::videotoolbox_sys::api().unwrap()));
    let mut c = VideoToolbox::new(api, String::new(), false);
    for round in 0..3 {
        for (i, (au, right)) in aus().iter().zip(right()).enumerate() {
            let au = low_delay(au, Reader::Standard);
            assert!(c.decode(&au).unwrap().is_some_and(|p| p == right), "round {round}: picture {i}");
        }
        c.reset().unwrap();
    }
}
