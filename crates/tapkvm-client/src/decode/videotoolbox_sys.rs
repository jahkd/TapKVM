//! VideoToolbox of this Mac, looked up when it is used. No logic here.

use super::videotoolbox::{Api, VideoToolbox};
use super::worker::Chip;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{NonNull, null_mut};

// In the C library, which each program has.
unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn sysctlbyname(name: *const c_char, old: *mut c_void, old_len: *mut usize, new: *mut c_void, new_len: usize) -> c_int;
}
const RTLD_NOW: c_int = 2;

/// VideoToolbox brings CoreMedia, CoreVideo and CoreFoundation, but each one is named here:
/// a name is looked up only in the library itself and in the libraries that it needs.
const LIBRARIES: [&CStr; 5] = [
    c"/System/Library/Frameworks/VideoToolbox.framework/VideoToolbox",
    c"/System/Library/Frameworks/CoreMedia.framework/CoreMedia",
    c"/System/Library/Frameworks/CoreVideo.framework/CoreVideo",
    c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
    c"/usr/lib/libobjc.A.dylib",
];

pub fn api() -> Result<Api, String> {
    // SAFETY: the paths and names end with a zero byte. The libraries stay open.
    let libraries = LIBRARIES.map(|l| unsafe { dlopen(l.as_ptr(), RTLD_NOW) });
    let find = |name: &CStr| libraries.iter().filter(|l| !l.is_null()).find_map(|l| NonNull::new(unsafe { dlsym(*l, name.as_ptr()) }));
    // SAFETY: the names are found in the libraries of macOS, for which the types are written.
    unsafe { Api::load(&find) }
}

fn processor() -> String {
    let mut text = [0u8; 128];
    let mut len = text.len() - 1;
    // SAFETY: the system writes at most `len` bytes.
    unsafe { sysctlbyname(c"machdep.cpu.brand_string".as_ptr(), text.as_mut_ptr().cast(), &mut len, null_mut(), 0) };
    CStr::from_bytes_until_nul(&text).map(|c| c.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A Mac has one video decoder.
pub fn open(pass_over: usize) -> Option<Result<Box<dyn Chip>, String>> {
    (pass_over == 0).then(|| {
        let api: &'static Api = Box::leak(Box::new(api()?));
        Ok(Box::new(VideoToolbox::new(api, processor(), true)) as Box<dyn Chip>)
    })
}
