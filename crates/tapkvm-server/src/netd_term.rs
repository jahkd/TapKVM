//! Web terminal, root-helper side (DECISIONS.md D66).
//!
//! `tapkvm-netd` (root) opens a pseudo-terminal, starts a **login shell as the
//! configured Linux account** (never as the server's own account, never root
//! unless the owner chose `root`), and passes bytes between the shell and the
//! server over the request's Unix socket:
//!
//! * helper → server: a JSON header line, then the shell's raw output;
//! * server → helper: frames `[kind u8][len u16 BE][payload]`, kind 0 = input
//!   bytes, kind 1 = window size (`cols u16 BE, rows u16 BE`).
//!
//! The session ends when the shell exits (the socket is closed) or the server
//! closes the socket (the shell's process group gets SIGHUP).

#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

#[cfg(unix)]
/// Largest input frame accepted from the server.
const MAX_FRAME: usize = 16 * 1024;

/// A Linux account a terminal may run as: exists, has a real shell, and is
/// either root or a normal user (uid ≥ 1000): never a system account.
#[derive(Debug, Clone)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    // Parsed everywhere (the settings check the accounts); read only to start
    // a shell, which needs the Unix root helper.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub gid: u32,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub home: String,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub shell: String,
}

pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// Look up `name` in the passwd database and check it may be used.
pub fn account(name: &str) -> anyhow::Result<Account> {
    anyhow::ensure!(valid_name(name), "not a valid Linux user name");
    let line = std::fs::read_to_string("/etc/passwd")?
        .lines()
        .find(|l| l.split(':').next() == Some(name))
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("no Linux account '{name}'"))?;
    // Only root can read the shadow file; the server's own pre-check skips this.
    if let Ok(shadow) = std::fs::read_to_string("/etc/shadow") {
        let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0);
        anyhow::ensure!(!expired(&shadow, name, days), "the Linux account '{name}' has expired");
    }
    parse_passwd(&line)
}

/// The accounts in `passwd` a terminal could run as under `policy`, for the
/// page's account list: normal login accounts, and root only when root's
/// policy names it (D113). With the terminal not allowed at all, the list is
/// what `terminal allow` would permit.
pub fn choices(passwd: &str, policy: &crate::config::TerminalCfg) -> Vec<String> {
    let open = crate::config::TerminalCfg { allowed: true, users: policy.users.clone() };
    let mut v: Vec<String> =
        passwd.lines().filter_map(|l| parse_passwd(l).ok()).filter(|a| open.permits(&a.name, a.uid).is_ok()).map(|a| a.name).collect();
    v.sort();
    v.dedup();
    v
}

/// Has the account passed its expiry date (shadow field 8, days since 1970;
/// `chage -E`)? A locked *password* is not an expired account: key-only
/// accounts have one and stay usable.
pub fn expired(shadow: &str, name: &str, today: u64) -> bool {
    shadow
        .lines()
        .find(|l| l.split(':').next() == Some(name))
        .and_then(|l| l.split(':').nth(7))
        .and_then(|f| f.parse::<u64>().ok())
        .is_some_and(|exp| today >= exp)
}

pub fn parse_passwd(line: &str) -> anyhow::Result<Account> {
    let f: Vec<&str> = line.split(':').collect();
    anyhow::ensure!(f.len() >= 7, "bad passwd entry");
    let (uid, gid): (u32, u32) = (f[2].parse()?, f[3].parse()?);
    let shell = f[6].to_string();
    anyhow::ensure!(uid == 0 || uid >= 1000, "'{}' is a system account", f[0]);
    anyhow::ensure!(!shell.is_empty() && !shell.ends_with("nologin") && !shell.ends_with("/false"), "'{}' has no login shell", f[0]);
    Ok(Account { name: f[0].into(), uid, gid, home: f[5].into(), shell })
}

#[cfg(unix)]
fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_row: rows.clamp(2, 500), ws_col: cols.clamp(10, 1000), ws_xpixel: 0, ws_ypixel: 0 }
}

#[cfg(unix)]
/// May the root helper start a shell as `user` now (D113)? The account must
/// be one a terminal may use, and the root-owned policy must allow it. Called
/// by the helper for every terminal request, whatever the server asked for.
pub fn verdict(user: &str) -> Result<(), String> {
    let a = account(user).map_err(|e| e.to_string())?;
    crate::config::terminal_policy_now().permits(user, a.uid)
}

/// Run a terminal session on `sock` (blocking; call from a blocking thread).
/// Writes the header line first. Returns when the session is over.
#[cfg(unix)]
pub fn run(user: &str, cols: u16, rows: u16, mut sock: std::os::unix::net::UnixStream) -> anyhow::Result<()> {
    let header = |ok: bool, msg: &str| {
        let mut s = serde_json::json!({ "ok": ok, "error": if ok { None } else { Some(msg) } }).to_string();
        s.push('\n');
        s
    };
    let acc = match account(user) {
        Ok(a) => a,
        Err(e) => {
            let _ = sock.write_all(header(false, &e.to_string()).as_bytes());
            return Ok(());
        }
    };
    // The pseudo-terminal.
    let (mut master, mut slave) = (0, 0);
    let ws = winsize(cols, rows);
    // macOS declares the settings and size arguments `*mut`, Linux `*const`
    // (a `*mut` is accepted there too); openpty only reads them.
    let ws_ptr = std::ptr::from_ref(&ws).cast_mut();
    // SAFETY: openpty fills two fds; the pointers are valid for the call.
    let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), ws_ptr) };
    if rc != 0 {
        let e = std::io::Error::last_os_error();
        let _ = sock.write_all(header(false, &format!("openpty: {e}")).as_bytes());
        return Ok(());
    }
    // SAFETY: both fds were just returned by openpty and are owned here.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    let child = spawn_shell(&acc, &slave)?;
    drop(slave); // only the child holds the slave now: its exit makes reads fail
    let pid = child.id() as i32;
    let _ = sock.write_all(header(true, "").as_bytes());

    let mut out = std::fs::File::from(master.try_clone()?);
    let mut inp = std::fs::File::from(master);
    let mut sock_r = sock.try_clone()?;
    // Shell output → server.
    let reader = std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match out.read(&mut buf) {
                Ok(0) | Err(_) => break, // EIO once the shell and its children are gone
                Ok(n) => {
                    if sock.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = sock.shutdown(std::net::Shutdown::Both);
    });
    // Server → shell (frames). Ends when the server closes the socket.
    let fd = inp.as_raw_fd();
    loop {
        let mut h = [0u8; 3];
        if sock_r.read_exact(&mut h).is_err() {
            break;
        }
        let len = u16::from_be_bytes([h[1], h[2]]) as usize;
        if len > MAX_FRAME {
            break;
        }
        let mut p = vec![0u8; len];
        if sock_r.read_exact(&mut p).is_err() {
            break;
        }
        match h[0] {
            0 => {
                if inp.write_all(&p).is_err() {
                    break;
                }
            }
            1 if p.len() == 4 => {
                let ws = winsize(u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]]));
                // SAFETY: fd is the open pty master; ws is a valid winsize.
                unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &ws) };
            }
            _ => {}
        }
    }
    // Hang up the shell's whole process group, then reap it.
    // SAFETY: plain kill(2) on the session's process group.
    unsafe { libc::kill(-pid, libc::SIGHUP) };
    let mut child = child;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while child.try_wait()?.is_none() {
        if std::time::Instant::now() > deadline {
            // SAFETY: as above.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = child.wait();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = reader.join();
    Ok(())
}

/// The groups of account `name` (primary group `gid` included), from the
/// system's account database (NSS: files, LDAP and so on). Found before the
/// fork: these lookups take locks and allocate, so they are not safe between
/// fork and exec (1.1.7 audit). The child only calls `setgroups`.
#[cfg(unix)]
pub(crate) fn groups_of(name: &str, gid: libc::gid_t) -> anyhow::Result<Vec<libc::gid_t>> {
    let cname = std::ffi::CString::new(name)?;
    let mut n: libc::c_int = 32;
    loop {
        let mut buf: Vec<libc::gid_t> = vec![0; n as usize];
        let mut got = n;
        // SAFETY: `buf` holds `got` entries; getgrouplist writes at most that
        // many and sets `got` to the number found (or needed).
        let r = unsafe { libc::getgrouplist(cname.as_ptr(), gid as _, buf.as_mut_ptr() as *mut _, &mut got) };
        if r >= 0 {
            buf.truncate(got.max(0) as usize);
            return Ok(buf);
        }
        anyhow::ensure!(n < 65_536, "{name}: too many groups");
        n = got.max(n * 2);
    }
}

/// Start `acc`'s login shell on the pty `slave`: new session with the pty as
/// controlling terminal, the account's groups, uid and gid, a clean
/// environment, the home directory.
#[cfg(unix)]
fn spawn_shell(acc: &Account, slave: &OwnedFd) -> anyhow::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    let base = acc.shell.rsplit('/').next().unwrap_or("sh").to_string();
    let (uid, gid) = (acc.uid, acc.gid);
    // SAFETY: geteuid(2) cannot fail.
    let switch = unsafe { libc::geteuid() } != uid;
    let groups = if switch { groups_of(&acc.name, gid as _)? } else { vec![] };
    let mut cmd = std::process::Command::new(&acc.shell);
    cmd.arg0(format!("-{base}")) // a login shell
        .env_clear()
        .env("HOME", &acc.home)
        .env("USER", &acc.name)
        .env("LOGNAME", &acc.name)
        .env("SHELL", &acc.shell)
        .env("TERM", "xterm-256color")
        .env("LANG", std::env::var("LANG").unwrap_or_else(|_| "C.UTF-8".into()))
        .env("PATH", if uid == 0 { "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" } else { "/usr/local/bin:/usr/bin:/bin" })
        .current_dir(if std::path::Path::new(&acc.home).is_dir() { acc.home.as_str() } else { "/" })
        .stdin(std::process::Stdio::from(slave.try_clone()?))
        .stdout(std::process::Stdio::from(slave.try_clone()?))
        .stderr(std::process::Stdio::from(slave.try_clone()?));
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // Already that account (tests, a helper run by hand): nothing to
            // change. setgroups, setgid and setuid are plain system calls.
            if switch && (libc::setgroups(groups.len() as _, groups.as_ptr()) != 0 || libc::setgid(gid) != 0 || libc::setuid(uid) != 0) {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd.spawn()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D113: the helper refuses a shell unless the root-owned policy allows it,
    /// however the server asks.
    #[test]
    fn the_helper_refuses_shells_the_policy_does_not_allow() {
        use crate::config::{TerminalCfg, set_test_terminal_policy};
        set_test_terminal_policy(Some(TerminalCfg::default()));
        assert!(verdict("root").unwrap_err().contains("not allowed"), "off by default");
        set_test_terminal_policy(Some(TerminalCfg { allowed: true, users: vec![] }));
        assert!(verdict("root").unwrap_err().contains("by name"), "root only when named");
        assert!(verdict("daemon").is_err(), "never a system account");
        set_test_terminal_policy(Some(TerminalCfg { allowed: true, users: vec!["root".into()] }));
        assert!(verdict("root").is_ok());
        set_test_terminal_policy(None);
    }

    /// 1.1.7 audit: the account's groups are found before the fork (NSS
    /// lookups are not safe between fork and exec); the child only calls
    /// `setgroups`. The list is the same as `id -G` gives.
    #[cfg(unix)]
    #[test]
    fn groups_are_resolved_before_the_fork() {
        let me = std::process::Command::new("id").arg("-un").output().unwrap();
        let name = String::from_utf8_lossy(&me.stdout).trim().to_string();
        // SAFETY: getgid(2) cannot fail.
        let gid = unsafe { libc::getgid() };
        let mut got = groups_of(&name, gid).unwrap();
        got.sort_unstable();
        got.dedup();
        let id = std::process::Command::new("id").args(["-G", &name]).output().unwrap();
        let mut want: Vec<libc::gid_t> = String::from_utf8_lossy(&id.stdout).split_whitespace().map(|g| g.parse().unwrap()).collect();
        want.sort_unstable();
        want.dedup();
        assert_eq!(got, want);
        assert!(groups_of("no-such-user-tapkvm", 4242).unwrap() == vec![4242], "an unknown name: only its own group");
    }

    #[test]
    fn expired_accounts() {
        let shadow = "root:*:19000:0:99999:7:::\nold:!:19000:0:99999:7::19500:\nkeyonly:!:19000:0:99999:7:::\n";
        assert!(expired(shadow, "old", 19500) && expired(shadow, "old", 20000));
        assert!(!expired(shadow, "old", 19499), "not before its date");
        assert!(!expired(shadow, "keyonly", 30000), "a locked password is not an expired account");
        assert!(!expired(shadow, "root", 30000) && !expired(shadow, "nobody-here", 30000));
    }

    #[test]
    fn accounts() {
        assert!(parse_passwd("rpi:x:1000:1000:,,,:/home/rpi:/bin/bash").is_ok());
        assert!(parse_passwd("root:x:0:0:root:/root:/bin/bash").is_ok());
        assert!(parse_passwd("daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin").is_err(), "system account");
        assert!(parse_passwd("tapkvm:x:998:998::/var/lib/tapkvm:/usr/sbin/nologin").is_err());
        // The page's account list: login accounts only, root only when named (D113).
        let passwd = "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\nrpi:x:1000:1000::/home/rpi:/bin/bash\nann:x:1001:1001::/home/ann:/bin/zsh\nsvc:x:1002:1002::/home/svc:/usr/sbin/nologin";
        let any = crate::config::TerminalCfg { allowed: true, users: vec![] };
        assert_eq!(choices(passwd, &any), ["ann", "rpi"]);
        assert_eq!(choices(passwd, &crate::config::TerminalCfg::default()), ["ann", "rpi"], "shown before root allows it");
        let named = crate::config::TerminalCfg { allowed: true, users: vec!["root".into(), "rpi".into()] };
        assert_eq!(choices(passwd, &named), ["root", "rpi"]);
        assert!(parse_passwd("bob:x:1001:1001::/home/bob:/bin/false").is_err(), "no shell");
        assert!(valid_name("rpi") && valid_name("_svc-1") && !valid_name("Root") && !valid_name("a b") && !valid_name("../x"));
    }

    /// A real login shell on a real pseudo-terminal, as the current user: run a
    /// command, resize, read the output, exit.
    #[test]
    fn shell_round_trip() {
        let uid = unsafe { libc::geteuid() };
        let Some(me) = std::fs::read_to_string("/etc/passwd")
            .ok()
            .and_then(|p| p.lines().find(|l| l.split(':').nth(2) == Some(&uid.to_string())).and_then(|l| parse_passwd(l).ok()))
        else {
            panic!("no account with a shell for this process's user in /etc/passwd");
        };
        let (a, mut b) = std::os::unix::net::UnixStream::pair().unwrap();
        let name = me.name.clone();
        let t = std::thread::spawn(move || run(&name, 100, 30, a));
        b.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        // Header first.
        while !got.contains(&b'\n') {
            let n = b.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..n]);
        }
        let nl = got.iter().position(|c| *c == b'\n').unwrap();
        assert!(String::from_utf8_lossy(&got[..nl]).contains("\"ok\":true"), "{}", String::from_utf8_lossy(&got));
        let send = |b: &mut std::os::unix::net::UnixStream, kind: u8, p: &[u8]| {
            let mut f = vec![kind];
            f.extend_from_slice(&(p.len() as u16).to_be_bytes());
            f.extend_from_slice(p);
            b.write_all(&f).unwrap();
        };
        send(&mut b, 1, &[0, 77, 0, 22]); // 77 x 22
        send(&mut b, 0, b"stty size; echo TAPKVM_OK_$((6*7))\r");
        let mut out = String::new();
        // A login shell reads the user's profile first; on a loaded machine (the full
        // gate) that has taken more than 20 s. Read in short steps until the deadline.
        b.set_read_timeout(Some(std::time::Duration::from_secs(1))).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !(out.contains("TAPKVM_OK_42") && out.contains("22 77")) && std::time::Instant::now() < deadline {
            match b.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.push_str(&String::from_utf8_lossy(&buf[..n])),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
        assert!(out.contains("TAPKVM_OK_42"), "command output missing: {out:?}");
        assert!(!out.contains("TAPKVM_OK_$((6*7))\r\nTAPKVM_OK_$"), "the shell must evaluate, not just echo");
        assert!(out.contains("22 77"), "resize not applied: {out:?}");
        // Closing our end hangs up the shell; run() returns.
        drop(b);
        t.join().unwrap().unwrap();
    }
}
