//! Windows: the entry of the setup program in Settings > Apps (D219).
//!
//! The setup program writes its version there. The client then updates its own
//! program ([`crate::update`]), so the client corrects the version when it starts.

use std::ffi::c_void;
use std::path::Path;

/// The key of `packaging/windows/tapkvm.iss` (its AppId, and what Inno Setup adds).
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B0C2F3E-7D0B-4E57-9A43-2C1F5B8E7A60}_is1";
const CURRENT_USER: *mut c_void = 0x8000_0001_u32 as i32 as isize as *mut c_void;
const STRING: u32 = 1;
const ONLY_STRINGS: u32 = 2;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: *mut c_void,
        sub: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn RegSetKeyValueW(key: *mut c_void, sub: *const u16, value: *const u16, kind: u32, data: *const c_void, size: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn get(name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: the names end with a zero, and `size` is the size of `buf` in bytes.
    let r = unsafe {
        RegGetValueW(
            CURRENT_USER,
            wide(KEY).as_ptr(),
            wide(name).as_ptr(),
            ONLY_STRINGS,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let text = buf.get(..size as usize / 2)?;
    (r == 0).then(|| String::from_utf16_lossy(text).trim_end_matches('\0').to_string())
}

/// Correct the version in the list of apps, if the setup program installed `exe`.
pub fn note_version(exe: &Path) {
    let version = env!("CARGO_PKG_VERSION");
    let here = get("InstallLocation").is_some_and(|dir| exe.parent().is_some_and(|p| same_folder(&dir, &p.to_string_lossy())));
    if !here || get("DisplayVersion").is_none_or(|v| v == version) {
        return;
    }
    let data = wide(version);
    // SAFETY: the names and the value end with a zero, and the size is that of the value in bytes.
    let r = unsafe {
        RegSetKeyValueW(
            CURRENT_USER,
            wide(KEY).as_ptr(),
            wide("DisplayVersion").as_ptr(),
            STRING,
            data.as_ptr().cast(),
            size_of_val(data.as_slice()) as u32,
        )
    };
    if r != 0 {
        tracing::debug!("the version in the list of apps could not be changed (error {r})");
    }
}

/// Inno Setup ends the folder with `\`, and Windows does not compare the case.
fn same_folder(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_folder_of_the_setup_program_is_recognized() {
        assert!(super::same_folder(r"C:\Users\A\AppData\Local\Programs\TapKVM\", r"c:\users\a\AppData\Local\Programs\TapKVM"));
        assert!(!super::same_folder(r"C:\Users\A\Downloads", r"C:\Users\A\AppData\Local\Programs\TapKVM"));
    }

    #[test]
    fn the_key_is_that_of_the_setup_script() {
        let iss = include_str!("../../../packaging/windows/tapkvm.iss");
        let id = super::KEY.rsplit('\\').next().unwrap().trim_end_matches("_is1");
        assert!(iss.contains(&format!("AppId={{{id}")), "{id}");
    }
}
