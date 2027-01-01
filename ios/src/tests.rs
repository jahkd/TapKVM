//! The C functions with stand-ins for the app, as Swift calls them.

use super::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

static SEALED: AtomicUsize = AtomicUsize::new(0);
static OPEN: AtomicIsize = AtomicIsize::new(0);
static SHOWN: Mutex<Vec<(usize, usize, u8)>> = Mutex::new(vec![]);

extern "C" fn seal(_open: bool, data: *const u8, len: usize, out: *mut u8, room: usize) -> isize {
    assert!(room >= len);
    SEALED.fetch_add(1, Ordering::Relaxed);
    for i in 0..len {
        unsafe { *out.add(i) = *data.add(i) ^ 0x5a };
    }
    len as isize
}
extern "C" fn picture(rgba: *const u8, w: usize, h: usize) {
    SHOWN.lock().unwrap().push((w, h, unsafe { *rgba.add(w * h * 4 - 1) }));
}
extern "C" fn log_line(line: *const c_char) {
    assert!(!line.is_null());
}
extern "C" fn sound_open() -> u32 {
    OPEN.fetch_add(1, Ordering::Relaxed);
    48_000
}
extern "C" fn no_sound() -> u32 {
    0
}
extern "C" fn sound_close() {
    OPEN.fetch_sub(1, Ordering::Relaxed);
}
extern "C" fn opus_new() -> *mut c_void {
    Box::into_raw(Box::new(7u8)).cast()
}
extern "C" fn opus_decode(d: *mut c_void, _packet: *const u8, len: usize, out: *mut f32, room: usize) -> isize {
    assert_eq!(unsafe { *d.cast::<u8>() }, 7);
    match len {
        1 => -1,
        2 => room as isize + 1, // an answer that cannot be
        _ => {
            for i in 0..1_920 {
                unsafe { *out.add(i) = 0.5 };
            }
            1_920
        }
    }
}
extern "C" fn opus_free(d: *mut c_void) {
    drop(unsafe { Box::from_raw(d.cast::<u8>()) });
}

extern "C" fn video_open() -> *mut c_void {
    std::ptr::null_mut()
}
extern "C" fn video_decode(_: *mut c_void, _: *const u8, _: usize) -> i32 {
    -1
}
extern "C" fn video_close(_: *mut c_void) {}

const APP: TapkvmApp = TapkvmApp {
    seal,
    picture,
    log: log_line,
    sound_open,
    sound_close,
    opus_new,
    opus_decode,
    opus_free,
    video_open,
    video_decode,
    video_close,
};

fn ask(name: &str, args: serde_json::Value) -> Option<String> {
    let (n, a) = (CString::new(name).unwrap(), CString::new(args.to_string()).unwrap());
    let p = unsafe { tapkvm_call(n.as_ptr(), a.as_ptr()) };
    let s = (!p.is_null()).then(|| unsafe { text(p) });
    unsafe { tapkvm_free(p) };
    s
}

#[test]
fn swift_starts_the_engine_and_its_calls_answer() {
    let d = std::env::temp_dir().join(format!("tapkvm-ios-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    assert_eq!(ask("boxes", serde_json::json!({})), None, "nothing before the start");
    let (folder, model) = (CString::new(d.to_str().unwrap()).unwrap(), c"iPad mini");
    unsafe { tapkvm_start(folder.as_ptr(), model.as_ptr(), c"iPadOS 18.0, iPad14,1".as_ptr(), APP) };
    unsafe { tapkvm_start(folder.as_ptr(), model.as_ptr(), c"iPadOS 18.0, iPad14,1".as_ptr(), APP) }; // a second time changes nothing
    assert!(ask("deviceName", serde_json::json!({})).unwrap().starts_with("iPad mini"));
    assert_eq!(ask("no such call", serde_json::json!({})), None);
    let r = ask("trust", serde_json::json!({ "address": "192.0.2.5", "name": "Küche", "fingerprint": "ab".repeat(32) }));
    assert_eq!(r.as_deref(), Some(""));
    assert!(ask("boxes", serde_json::json!({})).unwrap().contains("Küche"));
    assert!(std::fs::read_to_string(d.join("boxes.json")).unwrap().contains("Küche"), "kept in the folder of the app");
    let about = ask("diagnostics", serde_json::json!({})).unwrap();
    assert!(about.starts_with(concat!("TapKVM ", env!("CARGO_PKG_VERSION"))), "{about}");
    let null = unsafe { tapkvm_call(std::ptr::null(), std::ptr::null()) };
    assert!(null.is_null());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_token_is_sealed_by_the_app() {
    use tapkvm_mobile::store::Sealer;
    extern "C" fn refuses(_: bool, _: *const u8, _: usize, _: *mut u8, _: usize) -> isize {
        -1
    }
    extern "C" fn too_long(_: bool, _: *const u8, _: usize, _: *mut u8, room: usize) -> isize {
        room as isize + 1
    }
    let k = Keychain(APP);
    let sealed = k.seal(b"token").unwrap();
    assert_ne!(sealed, b"token");
    assert_eq!(k.unseal(&sealed).unwrap(), b"token");
    assert!(SEALED.load(Ordering::Relaxed) >= 2);
    assert_eq!(Keychain(TapkvmApp { seal: refuses, ..APP }).seal(b"token"), None);
    assert_eq!(Keychain(TapkvmApp { seal: too_long, ..APP }).seal(b"token"), None);
}

#[test]
fn only_a_whole_picture_goes_to_the_app() {
    use tapkvm_mobile::{decoder::Screen, live::Frame};
    let p = Pictures(APP);
    let frame = |w, h, len| Frame { w, h, rgba: vec![9; len], seq: 0 };
    p.draw(&frame(4, 2, 32));
    p.draw(&frame(4, 2, 31));
    p.draw(&frame(0, 0, 0));
    p.draw(&frame(usize::MAX, 2, 8));
    assert_eq!(*SHOWN.lock().unwrap(), [(4, 2, 9)]);
}

#[test]
fn sound_goes_from_a_packet_to_the_device() {
    use tapkvm_mobile::sound::Phone;
    let s = Speaker(APP);
    let mut out = [1.0f32; 64];
    unsafe { tapkvm_sound(out.as_mut_ptr(), 32) };
    assert_eq!(out, [0.0; 64], "silence without a device");
    let d = s.device().unwrap();
    assert_eq!((d.rate, OPEN.load(Ordering::Relaxed)), (48_000, 1));
    let mut decoder = s.decoder().unwrap();
    let mut pcm = vec![];
    for _ in 0..10 {
        decoder.decode(&[1, 2, 3], &mut pcm).unwrap();
    }
    assert!(decoder.decode(&[1], &mut pcm).is_err());
    assert!(decoder.decode(&[1, 2], &mut pcm).is_err(), "more samples than there is room for");
    assert_eq!(pcm.len(), 10 * 1_920);
    d.queue.lock().unwrap().push(&pcm);
    let mut out = vec![0.0f32; 9_600];
    unsafe { tapkvm_sound(out.as_mut_ptr(), 4_800) };
    assert_eq!(out.last(), Some(&0.5));
    tapkvm_sound_lost();
    assert!(d.lost.load(Ordering::Relaxed));
    drop(d);
    assert_eq!(OPEN.load(Ordering::Relaxed), 0, "closed with the engine's device");
    assert!(Speaker(TapkvmApp { sound_open: no_sound, ..APP }).device().is_err());
    unsafe { tapkvm_sound(std::ptr::null_mut(), 32) };
}

#[test]
fn the_video_hardware_shows_or_fails() {
    use tapkvm_mobile::decoder::{HwError, Screen, Shown};
    static OPENED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
    extern "C" fn open() -> *mut c_void {
        OPENED.fetch_add(1, Ordering::Relaxed);
        std::ptr::dangling_mut()
    }
    // The first byte of the unit says what the hardware does.
    extern "C" fn decode(_: *mut c_void, unit: *const u8, _: usize) -> i32 {
        i32::from(unsafe { *unit }) - 1
    }
    extern "C" fn close(_: *mut c_void) {
        OPENED.fetch_sub(1, Ordering::Relaxed);
    }
    let info = tapkvm_proto::h264::info(tapkvm_proto::samples::AMD_300).unwrap();
    let app = TapkvmApp { video_open: open, video_decode: decode, video_close: close, ..APP };
    let wait = std::time::Duration::ZERO;
    let mut v = Pictures(app).open("VideoToolbox", &info, tapkvm_mobile::memory::Way::Surface).unwrap();
    assert_eq!((v.put(&[1], 1), v.take(wait)), (Ok(true), Ok(None)), "no picture yet");
    assert_eq!((v.put(&[2], 2), v.put(&[2], 3)), (Ok(true), Ok(true)));
    assert_eq!(v.take(wait), Ok(Some(Shown { w: info.width, h: info.height, packet: 3, count: 2 })));
    assert_eq!(v.take(wait), Ok(None), "each picture counts once");
    assert!(matches!(v.put(&[0], 4), Err(HwError::Failed(_))));
    drop(v);
    assert_eq!(OPENED.load(Ordering::Relaxed), 0);
    assert!(Pictures(APP).open("VideoToolbox", &info, tapkvm_mobile::memory::Way::Surface).is_err(), "a device without it");
}

/// Swift reads the header, Rust the code: both must have the same functions, in the same order.
#[test]
fn the_header_has_the_functions_of_this_library() {
    let h = include_str!("../tapkvm.h");
    let lib = include_str!("lib.rs");
    let ours: Vec<&str> = lib.split("extern \"C\" fn ").skip(1).map(|s| s.split('(').next().unwrap()).collect();
    assert_eq!(ours.len(), 5);
    for f in ours {
        assert!(h.contains(&format!("{f}(")), "{f} is not in tapkvm.h");
    }
    let field = |l: &str| l.trim().strip_prefix("pub ").and_then(|l| l.split_once(": extern")).map(|(n, _)| n.to_string());
    let rust: Vec<String> = include_str!("app.rs").lines().filter_map(field).collect();
    let c: Vec<String> = h.lines().filter_map(|l| Some(l.split_once("(*")?.1.split(')').next()?.to_string())).collect();
    assert_eq!(rust, c);
}
