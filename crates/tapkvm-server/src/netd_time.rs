//! Root-side time handling for netd (D40).
//!
//! * **Set the clock** (`clock_settime`) when the server found a trusted time
//!   source while NTP is not synchronised. Refused while the kernel reports
//!   NTP sync (NTP always wins) and for implausible targets. After a
//!   correction, `fake-hwclock save` (if installed) stores it so the next boot
//!   starts close to the right time — one small write per correction.
//! * **NTP servers from the local network.** Air-gapped and VPN-only sites
//!   usually have a router that serves NTP and/or announces NTP servers via
//!   DHCP (option 42). We add those (and the default gateway) to
//!   systemd-timesyncd, before the public pool, in
//!   `/etc/systemd/timesyncd.conf.d/50-tapkvm.conf` — rewritten only when the
//!   list changes (rare SD writes).

#[cfg(unix)]
use serde_json::{Value, json};
#[cfg(unix)]
use std::time::Duration;
// Linux: fake-hwclock; not Unix: programs run directly (Unix uses netd_tools::host).
#[cfg(unix)]
#[cfg(any(target_os = "linux", not(unix)))]
use tokio::process::Command;

#[cfg(unix)]
pub const TIMESYNCD_DROPIN: &str = "/etc/systemd/timesyncd.conf.d/50-tapkvm.conf";
#[cfg(unix)]
/// chrony's reloadable sources (Debian, Ubuntu, Raspberry Pi OS: `sourcedir
/// /etc/chrony/sources.d` in chrony.conf).
pub const CHRONY_SOURCES: &str = "/etc/chrony/sources.d/tapkvm.sources";
#[cfg(unix)]
/// How long a forced sync waits for the kernel's "synchronised" flag.
pub const SYNC_WAIT: Duration = Duration::from_secs(20);
#[cfg(unix)]
/// How long the local-only fallback waits after the internet servers failed.
pub const LOCAL_WAIT: Duration = Duration::from_secs(15);
#[cfg(unix)]
/// Public servers, tried right after the admin's own (timesyncd only uses
/// `FallbackNTP` when `NTP=` is empty, so they must be listed in `NTP=`).
const PUBLIC: &[&str] = &["0.debian.pool.ntp.org", "1.debian.pool.ntp.org", "time.cloudflare.com"];

#[cfg(unix)]
/// Is `target_ms` acceptable as a new wall-clock time?
pub fn validate_target(target_ms: i64, kernel_synced: Option<bool>) -> Result<(), String> {
    if kernel_synced == Some(true) {
        return Err("the clock is synchronised by NTP; not overriding it".into());
    }
    if target_ms / 1000 < crate::clock::EARLIEST_SANE {
        return Err("refusing an implausible time (before 2026)".into());
    }
    if target_ms / 1000 > crate::clock::EARLIEST_SANE + 100 * 365 * 86_400 {
        return Err("refusing an implausible time (too far in the future)".into());
    }
    Ok(())
}

#[cfg(unix)]
/// Set the system clock (root only). Returns the applied correction.
pub async fn set_clock(target_ms: i64, source: &str) -> anyhow::Result<Value> {
    validate_target(target_ms, crate::clock::kernel_synced()).map_err(|e| anyhow::anyhow!(e))?;
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (target_ms, source);
        anyhow::bail!("setting the clock is only supported on Linux");
    }
    #[cfg(target_os = "linux")]
    set_clock_linux(target_ms, source).await
}

/// Milliseconds since 1970 → `timespec`. The field types come from the
/// platform (64-bit everywhere TapKVM is built, D109); a time that doesn't fit
/// would be an error, never a wrap.
// D109: 32-bit musl builds must use 64-bit time (see .cargo/config.toml).
#[cfg(all(target_env = "musl", target_pointer_width = "32"))]
const _: () =
    assert!(std::mem::size_of::<libc::time_t>() == 8, "build 32-bit musl targets with --cfg libc_unstable_musl_v1_2 (.cargo/config.toml)");

#[cfg(target_os = "linux")]
#[allow(clippy::useless_conversion)] // a no-op on 64-bit, narrowing on the Pi
fn timespec_from_ms(ms: i64) -> anyhow::Result<libc::timespec> {
    let range = || anyhow::anyhow!("time {ms} ms is outside what this system's clock can hold");
    // Not a struct literal: with 64-bit time on 32-bit musl, libc's timespec
    // has a private padding field, so start from zero and set the two fields.
    // SAFETY: timespec is plain integers; all-zero is a valid value.
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    ts.tv_sec = ms.div_euclid(1000).try_into().map_err(|_| range())?;
    ts.tv_nsec = (ms.rem_euclid(1000) * 1_000_000).try_into().map_err(|_| range())?;
    Ok(ts)
}

#[cfg(target_os = "linux")]
async fn set_clock_linux(target_ms: i64, source: &str) -> anyhow::Result<Value> {
    let before = crate::events::now_ms();
    let ts = timespec_from_ms(target_ms)?;
    // SAFETY: plain syscall with a valid timespec; needs CAP_SYS_TIME (root).
    let r = unsafe { libc::clock_settime(libc::CLOCK_REALTIME, &ts) };
    if r != 0 {
        anyhow::bail!("clock_settime failed: {}", std::io::Error::last_os_error());
    }
    let delta = target_ms - before;
    if sys_path("/sbin/fake-hwclock").exists() || sys_path("/usr/sbin/fake-hwclock").exists() {
        let _ = Command::new("fake-hwclock").arg("save").kill_on_drop(true).output().await;
    }
    tracing::warn!("system clock corrected by {:+.1} s (source: {source})", delta as f64 / 1000.0);
    Ok(json!({ "delta_ms": delta, "source": source }))
}

#[cfg(unix)]
/// NTP servers announced by DHCP, from `nmcli -t -g DHCP4.OPTION device show <iface>`
/// (lines like `ntp_servers = 192.168.1.1 192.168.1.2`).
pub fn parse_dhcp_ntp(nmcli: &str) -> Vec<String> {
    nmcli
        .split(['\n', '|'])
        .filter_map(|l| l.trim().strip_prefix("ntp_servers"))
        .filter_map(|r| r.trim_start().strip_prefix('='))
        .flat_map(|v| v.split_whitespace().map(String::from).collect::<Vec<_>>())
        .filter(|s| valid_server(s))
        .fold(vec![], |mut v: Vec<String>, s| {
            if !v.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                v.push(s);
            }
            v
        })
}

#[cfg(unix)]
/// Default gateway from `ip -4 route show default` (`default via 192.168.1.1 dev wlan0 …`).
pub fn parse_gateway(ip_route: &str) -> Option<String> {
    ip_route.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next() == Some("default") && w.next() == Some("via")).then(|| w.next().map(String::from)).flatten()
    })
}

/// A host name (letters, digits and inner hyphens per label), an IPv4 or an
/// IPv6 address (bracketed or not): nothing else reaches a config file.
pub fn valid_server(s: &str) -> bool {
    crate::lists::valid_host(s)
}

#[cfg(unix)]
fn dedup<'a>(it: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut list: Vec<String> = vec![];
    for s in it {
        if valid_server(s) && !list.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            list.push(s.to_string());
        }
    }
    list
}

#[cfg(unix)]
fn conf(list: &[String], what: &str) -> String {
    format!("# Written by tapkvm-server netd (docs/OPERATIONS.md § Time). {what}\n[Time]\nNTP={}\n", list.join(" "))
}

#[cfg(unix)]
/// The normal drop-in (owner: "if internet ntp sync fails then try with local
/// routers/network"): the admin's servers, the public pool, then the local
/// network — DHCP-announced servers and the router. timesyncd falls through
/// the list in order when a server doesn't answer.
pub fn timesyncd_conf(dhcp: &[String], extra: &[String], gateway: Option<&str>) -> String {
    conf(&servers(dhcp, extra, gateway), "Order: admin-configured, public pool, then DHCP-announced servers, then the router.")
}

#[cfg(unix)]
/// The servers in the order they are tried: the admin's, the public pool,
/// the DHCP-announced ones, the router; each once.
pub fn servers(dhcp: &[String], extra: &[String], gateway: Option<&str>) -> Vec<String> {
    dedup(extra.iter().map(String::as_str).chain(PUBLIC.iter().copied()).chain(dhcp.iter().map(String::as_str)).chain(gateway))
}

#[cfg(unix)]
/// chrony's sources file for the same list.
pub fn chrony_sources(list: &[String]) -> String {
    let mut s = String::from("# Written by tapkvm-server netd (docs/OPERATIONS.md § Time). Same order as timesyncd's list.\n");
    for x in list {
        s.push_str(&format!("server {} iburst\n", x.trim_start_matches('[').trim_end_matches(']')));
    }
    s
}

#[cfg(unix)]
/// The NTP client this system runs, found by what is active (not by the
/// distribution's name).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Client {
    Timesyncd,
    Chrony,
    Other(&'static str),
    None,
}

#[cfg(unix)]
impl Client {
    #[cfg(unix)]
    fn name(self) -> &'static str {
        match self {
            Client::Timesyncd => "systemd-timesyncd",
            Client::Chrony => "chrony",
            Client::Other(n) => n,
            Client::None => "none",
        }
    }
}

#[cfg(unix)]
async fn ntp_client() -> Client {
    for (unit, c) in [
        ("chrony", Client::Chrony),
        ("chronyd", Client::Chrony),
        ("ntpsec", Client::Other("ntpsec")),
        ("ntp", Client::Other("ntpd")),
        ("ntpd", Client::Other("ntpd")),
    ] {
        if out("systemctl", &["is-active", unit]).await.trim() == "active" {
            return c;
        }
    }
    #[cfg(unix)]
    let enabled = crate::netd_tools::host::output("systemctl", &["is-enabled", "systemd-timesyncd"], Some(10))
        .await
        .map(|o| o.stdout + &o.stderr)
        .unwrap_or_default();
    #[cfg(not(unix))]
    let enabled = String::new();
    if enabled.contains("not-found") || enabled.contains("No such file") { Client::None } else { Client::Timesyncd }
}

#[cfg(unix)]
/// Local-only list for the fallback after the internet servers failed: DHCP-
/// announced servers, the admin's (often on the LAN), the router. `None` when
/// there is nothing local to try.
pub fn local_servers(dhcp: &[String], extra: &[String], gateway: Option<&str>) -> Option<Vec<String>> {
    let list = dedup(dhcp.iter().chain(extra.iter()).map(String::as_str).chain(gateway));
    (!list.is_empty()).then_some(list)
}

#[cfg(unix)]
async fn wait_synced(max: Duration) -> (bool, u64) {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < max {
        if crate::clock::kernel_synced() == Some(true) {
            return (true, t0.elapsed().as_millis() as u64);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    (false, t0.elapsed().as_millis() as u64)
}

#[cfg(unix)]
/// A system path, under a test's root (`netd_tools::host`) when there is one.
fn sys_path(p: &str) -> std::path::PathBuf {
    #[cfg(unix)]
    return crate::netd_tools::host::path(p);
    #[cfg(not(unix))]
    std::path::PathBuf::from(p)
}

#[cfg(unix)]
fn write_dropin(conf: &str) -> std::io::Result<()> {
    write_atomic(TIMESYNCD_DROPIN, conf)
}

#[cfg(unix)]
/// Write a system file whole or not at all (temporary file, then rename).
fn write_atomic(path: &str, text: &str) -> std::io::Result<()> {
    let p = sys_path(path);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &p)
}

#[cfg(unix)]
/// A program's standard output, whatever its exit status ("" if it didn't run).
async fn out(prog: &str, args: &[&str]) -> String {
    #[cfg(unix)]
    return crate::netd_tools::host::output(prog, args, Some(10)).await.map(|o| o.stdout).unwrap_or_default();
    #[cfg(not(unix))]
    match tokio::time::timeout(Duration::from_secs(10), Command::new(prog).args(args).kill_on_drop(true).output()).await {
        Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    }
}

#[cfg(unix)]
/// Recompute the NTP server list and apply it if it changed. With `sync`,
/// restart timesyncd anyway (it queries at once on start) and wait up to
/// [`SYNC_WAIT`] for the kernel's "synchronised" flag.
pub async fn refresh_ntp(iface: &str, extra: &[String], sync: bool) -> anyhow::Result<Value> {
    let mut dhcp = parse_dhcp_ntp(&out("nmcli", &["-t", "-g", "DHCP4.OPTION", "device", "show", iface]).await);
    if dhcp.is_empty() {
        // Wired Pis: look at every device.
        dhcp = parse_dhcp_ntp(&out("nmcli", &["-t", "-g", "DHCP4.OPTION", "device", "show"]).await);
    }
    let gw = parse_gateway(&out("ip", &["-4", "route", "show", "default"]).await);
    let list = servers(&dhcp, extra, gw.as_deref());
    let local = local_servers(&dhcp, extra, gw.as_deref()).unwrap_or_default();
    let client = ntp_client().await;
    let base = json!({ "dhcp": dhcp, "gateway": gw, "extra": extra, "servers": list, "local": local, "client": client.name() });
    let with = |mut v: Value, k: &str, x: Value| {
        v[k] = x;
        v
    };
    match client {
        Client::Timesyncd => {}
        Client::Chrony => {
            if !sys_path(CHRONY_SOURCES).parent().is_some_and(|d| d.is_dir()) {
                let note = "chrony keeps the time here but has no /etc/chrony/sources.d folder: add TapKVM's servers to its configuration";
                return Ok(with(with(base, "changed", json!(false)), "note", json!(note)));
            }
            let text = chrony_sources(&list);
            let changed = std::fs::read_to_string(sys_path(CHRONY_SOURCES)).ok().as_deref() != Some(text.as_str());
            if changed {
                write_atomic(CHRONY_SOURCES, &text)?;
                let _ = out("chronyc", &["reload", "sources"]).await;
                tracing::info!("NTP servers for chrony updated: {}", list.join(" "));
            }
            let mut synced = Value::Null;
            if sync {
                let (ok, ms) = wait_synced(SYNC_WAIT).await;
                synced = json!({ "synced": ok, "waited_ms": ms, "via": if ok { "internet" } else { "" } });
            }
            return Ok(with(with(base, "changed", json!(changed)), "sync", synced));
        }
        Client::Other(n) => {
            let note = format!("{n} keeps the time here; TapKVM's NTP servers are not applied to it (set them in its own configuration)");
            return Ok(with(with(base, "changed", json!(false)), "note", json!(note)));
        }
        Client::None => {
            let note =
                "no NTP client is installed (systemd-timesyncd, chrony or ntpd): the clock is only corrected from HTTPS time sources";
            return Ok(with(with(base, "changed", json!(false)), "note", json!(note)));
        }
    }
    let conf = timesyncd_conf(&dhcp, extra, gw.as_deref());
    let changed = std::fs::read_to_string(sys_path(TIMESYNCD_DROPIN)).ok().as_deref() != Some(conf.as_str());
    if changed {
        write_dropin(&conf)?;
        tracing::info!("NTP servers updated: {}", conf.lines().last().unwrap_or(""));
    }
    let mut synced = Value::Null;
    if changed || sync {
        // `restart`, not `try-restart`: also starts it if something stopped it.
        let _ = out("systemctl", &["restart", "systemd-timesyncd"]).await;
    }
    if sync {
        let (ok, ms) = wait_synced(SYNC_WAIT).await;
        synced = json!({ "synced": ok, "waited_ms": ms, "via": if ok { "internet" } else { "" } });
        // Internet servers didn't answer: try only the local network.
        if !ok && let Some(local) = local_servers(&dhcp, extra, gw.as_deref()) {
            tracing::warn!("NTP: no answer from the internet servers; trying the local network ({})", local.join(", "));
            write_dropin(&self::conf(&local, "Temporary local-only list (internet NTP failed)."))?;
            let _ = out("systemctl", &["restart", "systemd-timesyncd"]).await;
            let (ok, ms2) = wait_synced(LOCAL_WAIT).await;
            // Put the normal list back without a restart: timesyncd keeps
            // the local servers until the next forced sync, which tries the
            // internet again (hourly, or within 10 min once timefix sees the
            // internet is reachable); the 5-minute refresh sees no change.
            write_dropin(&conf)?;
            synced = json!({ "synced": ok, "waited_ms": ms + ms2, "via": if ok { "local" } else { "" }, "local": local });
        }
    }
    Ok(with(with(base, "changed", json!(changed)), "sync", synced))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Item 12: servers announced on two interfaces are listed once, and a
    /// server name must be a real host name or address.
    #[test]
    fn announced_servers_once_and_real_hosts_only() {
        assert_eq!(parse_dhcp_ntp("ntp_servers = 192.168.1.1\nntp_servers = 192.168.1.1 192.168.1.2"), ["192.168.1.1", "192.168.1.2"]);
        for bad in ["...", "-", ":", "[]", ".a", "a..b", "a-", "-a.lan", "a_b"] {
            assert!(!valid_server(bad), "{bad}");
        }
        for good in ["ntp.lan", "192.168.1.1", "fe80::1", "[fe80::1]", "pool.ntp.org", "time-a.lan"] {
            assert!(valid_server(good), "{good}");
        }
        // The gateway also announced by DHCP is listed once.
        let c = timesyncd_conf(&["192.168.1.1".into()], &["NTP.lan".into(), "ntp.lan".into()], Some("192.168.1.1"));
        let line = c.lines().find(|l| l.starts_with("NTP=")).unwrap();
        let words: Vec<&str> = line[4..].split(' ').collect();
        assert_eq!(words.iter().filter(|w| w.eq_ignore_ascii_case("ntp.lan")).count(), 1, "{line}");
        assert_eq!(words.iter().filter(|w| **w == "192.168.1.1").count(), 1, "{line}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn timespec_conversion_is_exact_or_an_error() {
        let ts = timespec_from_ms(1_796_911_299_941).unwrap();
        assert_eq!((ts.tv_sec as i64, ts.tv_nsec as i64), (1_796_911_299, 941_000_000));
        let ts = timespec_from_ms(-1).unwrap(); // just before 1970: floor, positive nanoseconds
        assert_eq!((ts.tv_sec as i64, ts.tv_nsec as i64), (-1, 999_000_000));
        // 2040 doesn't fit 32-bit seconds: an error there, exact on 64-bit.
        let r = timespec_from_ms(2_208_988_800_000);
        if std::mem::size_of_val(&ts.tv_sec) == 4 {
            assert!(r.is_err());
        } else {
            assert_eq!(r.unwrap().tv_sec as i64, 2_208_988_800);
        }
    }

    #[test]
    fn targets() {
        let ok = (crate::clock::EARLIEST_SANE + 86_400) * 1000;
        assert!(validate_target(ok, Some(false)).is_ok());
        assert!(validate_target(ok, None).is_ok());
        assert!(validate_target(ok, Some(true)).unwrap_err().contains("NTP"));
        assert!(validate_target(1_600_000_000_000, Some(false)).is_err());
        assert!(validate_target(i64::MAX / 2, Some(false)).is_err());
    }

    #[test]
    fn internet_first_then_local() {
        let c = timesyncd_conf(&["192.168.1.1".into()], &["ntp.example".into()], Some("192.168.1.254"));
        let line = c.lines().find(|l| l.starts_with("NTP=")).unwrap();
        let order: Vec<&str> = line[4..].split(' ').collect();
        assert_eq!(order.first(), Some(&"ntp.example"), "admin's servers first");
        let pool = order.iter().position(|s| s.contains("pool.ntp.org")).unwrap();
        let dhcp = order.iter().position(|s| *s == "192.168.1.1").unwrap();
        assert!(pool < dhcp, "internet before local: {line}");
        assert_eq!(order.last(), Some(&"192.168.1.254"), "router last");
        assert_eq!(local_servers(&["192.168.1.1".into()], &[], Some("192.168.1.1")), Some(vec!["192.168.1.1".to_string()]));
        assert_eq!(local_servers(&[], &[], None), None);
        assert!(local_servers(&["bad value".into()], &[], None).is_none());
    }

    #[test]
    fn dhcp_and_gateway_parsing() {
        let n = "dhcp_server_identifier = 192.168.1.1\nntp_servers = 192.168.1.1 10.0.0.5\nrouters = 192.168.1.1";
        assert_eq!(parse_dhcp_ntp(n), vec!["192.168.1.1", "10.0.0.5"]);
        assert_eq!(parse_dhcp_ntp("ntp_servers = 1.2.3.4|domain_name = lan"), vec!["1.2.3.4"]);
        assert!(parse_dhcp_ntp("ntp_servers = evil\nNTP=x").iter().all(|s| valid_server(s)));
        assert!(parse_dhcp_ntp("").is_empty());
        assert_eq!(parse_gateway("default via 192.168.1.1 dev wlan0 proto dhcp metric 600\n"), Some("192.168.1.1".into()));
        assert_eq!(parse_gateway("10.0.0.0/8 dev tailscale0\n"), None);
    }

    #[test]
    fn conf_order_dedup_and_sanitising() {
        let c = timesyncd_conf(&["192.168.1.1".into()], &["ntp.lan".into(), "bad value".into()], Some("192.168.1.1"));
        let line = c.lines().last().unwrap();
        assert_eq!(line, "NTP=ntp.lan 0.debian.pool.ntp.org 1.debian.pool.ntp.org time.cloudflare.com 192.168.1.1");
        assert!(!c.contains("bad value"));
        let c = timesyncd_conf(&[], &[], Some("10.0.0.1"));
        assert!(c.trim_end().ends_with("time.cloudflare.com 10.0.0.1"), "gateway last: {c}");
    }
}
