//! Windows: the client is a window program (no console window opens with it,
//! D130), yet the same program is the command-line client. When it is started
//! from a terminal it borrows that terminal for its output and its questions.
//!
//! A window program starts with no standard input, output or error. So: attach
//! to the parent's console if there is one (started by a double click, there
//! is none and nothing happens), then point each standard handle that is not
//! already set (a redirection such as `> file` or a pipe sets it) at the
//! console. Rust's standard library asks Windows for the handles on every
//! use, so this is all it takes.

use std::ffi::c_void;

type Handle = *mut c_void;
const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
const STD_INPUT: u32 = -10i32 as u32;
const STD_OUTPUT: u32 = -11i32 as u32;
const STD_ERROR: u32 = -12i32 as u32;
const GENERIC_READ_WRITE: u32 = 0x8000_0000 | 0x4000_0000;
const SHARE_READ_WRITE: u32 = 3;
const OPEN_EXISTING: u32 = 3;
const INVALID: Handle = -1isize as Handle;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(process: u32) -> i32;
    fn GetStdHandle(which: u32) -> Handle;
    fn SetStdHandle(which: u32, handle: Handle) -> i32;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *mut c_void,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Use the terminal this program was started from, if any. Call first in `main`.
pub fn attach() {
    // SAFETY: plain Win32 calls with valid arguments; the names are
    // NUL-terminated UTF-16 that outlive the calls, and the handles they
    // return are kept open for the life of the process.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        for (which, name) in [(STD_INPUT, "CONIN$"), (STD_OUTPUT, "CONOUT$"), (STD_ERROR, "CONOUT$")] {
            let now = GetStdHandle(which);
            if !now.is_null() && now != INVALID {
                continue;
            }
            let name = wide(name);
            let h = CreateFileW(
                name.as_ptr(),
                GENERIC_READ_WRITE,
                SHARE_READ_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if !h.is_null() && h != INVALID {
                SetStdHandle(which, h);
            }
        }
    }
}
