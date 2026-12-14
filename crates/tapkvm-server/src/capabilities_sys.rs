//! The kernel's device events (netlink `NETLINK_KOBJECT_UEVENT`) for
//! `capabilities`: the thin layer that needs a real kernel socket. What an
//! event means is decided in `capabilities.rs` (`subsystem_of`, tested there).

/// Call `on` with each raw kernel event until the socket fails. Returns why it
/// stopped (or could not start: a container without netlink, another system).
#[cfg(target_os = "linux")]
pub fn listen(on: impl Fn(&[u8])) -> String {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: plain socket(2) call; the result is checked before use.
    let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_KOBJECT_UEVENT) };
    if fd < 0 {
        return format!("netlink socket: {}", std::io::Error::last_os_error());
    }
    // SAFETY: fd is a new, valid descriptor that nothing else owns.
    let sock = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: all-zero is a valid sockaddr_nl; group 1 = kernel events.
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    addr.nl_groups = 1;
    // SAFETY: addr is a valid sockaddr_nl of the size given.
    let r = unsafe {
        libc::bind(sock.as_raw_fd(), &addr as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_nl>() as u32)
    };
    if r < 0 {
        return format!("netlink bind: {}", std::io::Error::last_os_error());
    }
    let mut buf = vec![0u8; 8192];
    loop {
        // SAFETY: buf is valid for buf.len() bytes.
        let n = unsafe { libc::recv(sock.as_raw_fd(), buf.as_mut_ptr() as *mut libc::c_void, buf.len(), 0) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return format!("netlink recv: {e}");
        }
        on(&buf[..n as usize]);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn listen(_on: impl Fn(&[u8])) -> String {
    "no kernel device events on this system".into()
}
