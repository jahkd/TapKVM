//! TapKVM for iPhone and iPad: the way from Swift to the engine (D231). The screens are
//! SwiftUI (ios/app). They call the C functions below, which `ios/tapkvm.h` declares. The
//! engine, with its rules and tests, is crates/tapkvm-mobile, which the Android app shares.
//!
//! No panic goes through a C function: it would end the app. The call then answers with an error.

mod app;

pub use app::TapkvmApp;

use app::{Keychain, Pictures, Speaker};
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use tapkvm_mobile::{calls, engine::Engine, pairing, scan, sound::Sound};

static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();

/// # Safety
/// `p` is NULL or a text that ends with 0 and is valid during the call.
unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: as the caller says.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// A text for Swift, which gives it back with [`tapkvm_free`].
fn give(s: Option<String>) -> *mut c_char {
    // A 0 inside a text would end it: the engine's JSON has none.
    s.map_or(std::ptr::null_mut(), |s| CString::new(s.replace('\0', "")).unwrap_or_default().into_raw())
}

/// Start the engine, once.
///
/// # Safety
/// The texts are valid during the call, and the functions of `app` as long as the app runs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapkvm_start(folder: *const c_char, model: *const c_char, app: TapkvmApp) {
    // SAFETY: as the caller says.
    let (folder, model) = unsafe { (text(folder), text(model)) };
    let _ = catch_unwind(|| {
        ENGINE.get_or_init(|| {
            app::log_to(app);
            tapkvm_mobile::app::set(tapkvm_mobile::app::App { system: "iOS", version: env!("CARGO_PKG_VERSION") });
            tapkvm_reach::route::set_finder(Arc::new(|fp, full| tapkvm_mobile::nearby::find(fp, full).unwrap_or_default()));
            let mut e = Engine::new(Some(Path::new(&folder).join("boxes.json")), Box::new(Keychain(app)), Arc::new(Pictures(app)));
            e.name_device(&model);
            e.sound = Arc::new(Sound::new(Box::new(Speaker(app))));
            Mutex::new(e)
        });
    });
}

/// A call of the engine with JSON arguments. NULL: no such call, or the engine did not start.
///
/// # Safety
/// The texts are valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapkvm_call(name: *const c_char, arguments: *const c_char) -> *mut c_char {
    // SAFETY: as the caller says.
    let (name, arguments) = unsafe { (text(name), text(arguments)) };
    let Some(engine) = ENGINE.get() else { return std::ptr::null_mut() };
    give(catch_unwind(AssertUnwindSafe(|| calls::call(engine, &name, &arguments))).unwrap_or_else(|_| Some(calls::failed())))
}

/// # Safety
/// `answer` is NULL or comes from a function of this file, and is not used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapkvm_free(answer: *mut c_char) {
    if !answer.is_null() {
        // SAFETY: `give` made it.
        drop(unsafe { CString::from_raw(answer) });
    }
}

/// Fill `out` for the sound device: silence when nothing plays.
///
/// # Safety
/// `out` has room for `frames` frames of two samples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapkvm_sound(out: *mut f32, frames: usize) {
    if out.is_null() || frames > 1 << 20 {
        return;
    }
    // SAFETY: as the caller says. The memory gets a value first, because the device does not say that it has one.
    let out = unsafe {
        out.write_bytes(0, frames * 2);
        std::slice::from_raw_parts_mut(out, frames * 2)
    };
    let _ = catch_unwind(AssertUnwindSafe(|| app::fill(out)));
}

/// The sound device is gone, for example with the headphones: the engine opens the new one.
#[unsafe(no_mangle)]
pub extern "C" fn tapkvm_sound_lost() {
    app::lost();
}

/// The pairing link in a picture of the camera, or NULL.
///
/// # Safety
/// `luma` has `h` rows of `stride` bytes, valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapkvm_scan(luma: *const u8, w: usize, h: usize, stride: usize) -> *mut c_char {
    let Some(len) = stride.checked_mul(h).filter(|n| *n > 0 && *n <= 1 << 28) else { return std::ptr::null_mut() };
    if luma.is_null() || w > stride {
        return std::ptr::null_mut();
    }
    // SAFETY: as the caller says.
    let y = unsafe { std::slice::from_raw_parts(luma, len) };
    let code =
        catch_unwind(|| scan::camera_frame(y, w, h, stride, 0).and_then(|(_, codes)| codes.into_iter().find(|c| pairing::is_link(c))));
    give(code.ok().flatten())
}

#[cfg(test)]
mod tests;
