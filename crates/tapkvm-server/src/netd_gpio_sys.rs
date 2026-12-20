//! The kernel calls behind `netd_gpio` (GPIO character device, uAPI v2):
//! the thin layer that needs a real `/dev/gpiochipN`. Everything that can be
//! checked without one stays in `netd_gpio.rs`.

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(unix)]
#[cfg(not(target_os = "linux"))]
pub use other::*;

#[cfg(target_os = "linux")]
mod linux {
    use super::super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    /// Ask the kernel for one line. Fails with "busy" if anything else
    /// (a driver, another program) is using it: TapKVM never takes a pin over.
    fn request(chip: &str, line: u32, flags: u64) -> Result<OwnedFd, String> {
        let dev =
            std::fs::OpenOptions::new().read(true).write(true).open(format!("/dev/{chip}")).map_err(|e| format!("/dev/{chip}: {e}"))?;
        // SAFETY: all-zero is a valid value for this plain-data struct.
        let mut req: LineRequest = unsafe { std::mem::zeroed() };
        req.offsets[0] = line;
        req.num_lines = 1;
        req.config.flags = flags;
        req.consumer = consumer_label();
        // SAFETY: the fd is open and `req` is the struct this ioctl expects.
        let r = unsafe { libc::ioctl(dev.as_raw_fd(), GET_LINE as _, &mut req) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            return Err(match e.raw_os_error() {
                Some(libc::EBUSY) => format!("{chip} line {line} is in use by something else on this board"),
                Some(libc::EINVAL) => format!("{chip} has no line {line} (or it cannot be used this way)"),
                _ => format!("{chip} line {line}: {e}"),
            });
        }
        // SAFETY: on success the kernel returned a new fd that we now own.
        Ok(unsafe { OwnedFd::from_raw_fd(req.fd) })
    }

    fn set(fd: &OwnedFd, active: bool) -> Result<(), String> {
        let mut v = LineValues { bits: active as u64, mask: 1 };
        // SAFETY: valid line fd and matching struct.
        if unsafe { libc::ioctl(fd.as_raw_fd(), SET_VALUES as _, &mut v) } < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }

    pub fn pulse(chip: &str, line: u32, active_low: bool, ms: u32) -> Result<(), String> {
        // Requested as an output it starts inactive (not pressed).
        let fd = request(chip, line, FLAG_OUTPUT | if active_low { FLAG_ACTIVE_LOW } else { 0 })?;
        set(&fd, true)?;
        std::thread::sleep(Duration::from_millis(ms as u64));
        // Whatever happens next, the button is let go before the line is released.
        set(&fd, false)
    }

    pub fn read(chip: &str, line: u32, active_low: bool, bias: u64) -> Result<bool, String> {
        let fd = request(chip, line, FLAG_INPUT | bias | if active_low { FLAG_ACTIVE_LOW } else { 0 })?;
        let mut v = LineValues { bits: 0, mask: 1 };
        // SAFETY: valid line fd and matching struct.
        if unsafe { libc::ioctl(fd.as_raw_fd(), GET_VALUES as _, &mut v) } < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(v.bits & 1 == 1)
    }

    fn open(chip: &str) -> Result<std::fs::File, String> {
        std::fs::OpenOptions::new().read(true).write(true).open(format!("/dev/{chip}")).map_err(|e| format!("/dev/{chip}: {e}"))
    }

    /// (label, number of lines) of a chip.
    pub fn chip_info(chip: &str) -> Result<(String, u32), String> {
        let dev = open(chip)?;
        // SAFETY: all-zero is valid for this plain-data struct.
        let mut ci: ChipInfo = unsafe { std::mem::zeroed() };
        // SAFETY: open chip fd and the struct this ioctl expects.
        if unsafe { libc::ioctl(dev.as_raw_fd(), GET_CHIPINFO as _, &mut ci) } < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok((cstr(&ci.label), ci.lines))
    }

    /// (name, used, consumer) of each line, up to MAX_LINE.
    pub fn lines(chip: &str, n: u32) -> Result<Vec<(String, bool, String)>, String> {
        let dev = open(chip)?;
        let mut out = vec![];
        for off in 0..n.min(MAX_LINE + 1) {
            // SAFETY: all-zero is valid for this plain-data struct.
            let mut li: LineInfo = unsafe { std::mem::zeroed() };
            li.offset = off;
            // SAFETY: open chip fd and the struct this ioctl expects.
            if unsafe { libc::ioctl(dev.as_raw_fd(), GET_LINEINFO as _, &mut li) } < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            out.push((cstr(&li.name), li.flags & FLAG_USED != 0, cstr(&li.consumer)));
        }
        Ok(out)
    }
}

#[cfg(not(target_os = "linux"))]
mod other {
    #[cfg(unix)]
    pub fn pulse(_: &str, _: u32, _: bool, _: u32) -> Result<(), String> {
        Err("GPIO needs Linux".into())
    }
    #[cfg(unix)]
    pub fn read(_: &str, _: u32, _: bool, _: u64) -> Result<bool, String> {
        Err("GPIO needs Linux".into())
    }
    #[cfg(unix)]
    pub fn chip_info(_: &str) -> Result<(String, u32), String> {
        Err("GPIO needs Linux".into())
    }
    #[cfg(unix)]
    pub fn lines(_: &str, _: u32) -> Result<Vec<(String, bool, String)>, String> {
        Err("GPIO needs Linux".into())
    }
}
