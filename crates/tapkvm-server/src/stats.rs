//! System statistics for the dashboard (DECISIONS.md D78): CPU per core,
//! load, memory and swap, temperature, network throughput per interface,
//! storage, and this program's own memory, with a few minutes of history for
//! the graphs.
//!
//! Built for a Pi Zero: everything is read from `/proc` and `/sys` (no
//! external program, no extra dependency), and the sampler **only runs while
//! somebody is looking**. A request to `/api/system/stats` keeps it awake for
//! 90 seconds; after that nothing is read and, a while later, the history is
//! dropped.
//!
//! The parsers are pure functions over the files' text, tested with fixtures.

use crate::app::App;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Seconds between samples.
pub const INTERVAL: u64 = 5;
/// Samples kept: 12 minutes.
pub const HISTORY: usize = 144;
/// How long one request keeps the sampler running.
const AWAKE: Duration = Duration::from_secs(90);
/// History is dropped after this long without a viewer.
const FORGET: Duration = Duration::from_secs(15 * 60);

/// Counters as read, before they are turned into rates.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Raw {
    /// (total, idle) jiffies: all CPUs first, then each core.
    pub cpu: Vec<(u64, u64)>,
    /// (interface, received bytes, sent bytes).
    pub net: Vec<(String, u64, u64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Net {
    pub iface: String,
    /// Bytes per second.
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Disk {
    /// `system` (the root filesystem) or `data` (TapKVM's data directory, when it is on another one).
    pub name: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Sample {
    /// Unix seconds.
    pub t: u64,
    /// Percent busy, all CPUs together. `None` in the very first sample.
    pub cpu: Option<f32>,
    pub cores: Vec<f32>,
    pub load: [f32; 3],
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub swap_used_mb: u64,
    pub swap_total_mb: u64,
    pub temp_c: Option<f32>,
    pub net: Vec<Net>,
    pub disks: Vec<Disk>,
    /// Memory of the TapKVM server itself.
    pub tapkvm_rss_mb: Option<u64>,
    pub viewers: u32,
}

/// `/proc/stat`: the `cpu` line, then `cpu0`, `cpu1`, …
pub fn parse_stat(text: &str) -> Vec<(u64, u64)> {
    text.lines()
        .take_while(|l| l.starts_with("cpu"))
        .filter_map(|l| {
            let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
            // user nice system idle iowait irq softirq steal: idle + iowait count as idle.
            (v.len() >= 4).then(|| (v.iter().take(8).sum(), v[3] + v.get(4).copied().unwrap_or(0)))
        })
        .collect()
}

/// `/proc/meminfo` → (total, available, swap total, swap free) in kB.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64, u64, u64)> {
    let get =
        |k: &str| text.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse::<u64>().ok());
    Some((get("MemTotal:")?, get("MemAvailable:")?, get("SwapTotal:").unwrap_or(0), get("SwapFree:").unwrap_or(0)))
}

/// Loopback and the virtual interfaces of containers and bridges: noise on a
/// dashboard. VPN interfaces (wg0, tailscale0, tun0) are kept: that is real traffic.
pub fn virtual_iface(name: &str) -> bool {
    name == "lo" || ["veth", "docker", "br-", "virbr", "lxc", "cni", "flannel", "dummy"].iter().any(|p| name.starts_with(p))
}

/// `/proc/net/dev` → (interface, rx bytes, tx bytes), without loopback.
pub fn parse_netdev(text: &str) -> Vec<(String, u64, u64)> {
    text.lines()
        .skip(2)
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            let v: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            let name = name.trim();
            (!virtual_iface(name) && v.len() >= 9).then(|| (name.to_string(), v[0], v[8]))
        })
        .collect()
}

pub fn parse_loadavg(text: &str) -> [f32; 3] {
    let mut it = text.split_whitespace().filter_map(|x| x.parse().ok());
    [it.next().unwrap_or(0.0), it.next().unwrap_or(0.0), it.next().unwrap_or(0.0)]
}

/// `VmRSS:` from `/proc/self/status`, in MB.
pub fn parse_rss_mb(status: &str) -> Option<u64> {
    status.lines().find(|l| l.starts_with("VmRSS:"))?.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb / 1024)
}

/// Busy percentages from two readings of the CPU counters.
pub fn cpu_percent(prev: &[(u64, u64)], cur: &[(u64, u64)]) -> Vec<f32> {
    prev.iter()
        .zip(cur)
        .map(|(p, c)| {
            let dt = c.0.saturating_sub(p.0);
            let di = c.1.saturating_sub(p.1);
            if dt == 0 { 0.0 } else { (100.0 * (1.0 - di as f32 / dt as f32)).clamp(0.0, 100.0) }
        })
        .collect()
}

/// Bytes per second from two readings `secs` apart. An interface that
/// appeared in between, or whose counters went backwards (it was re-created),
/// reports 0 once.
pub fn net_rates(prev: &[(String, u64, u64)], cur: &[(String, u64, u64)], secs: f64) -> Vec<Net> {
    cur.iter()
        .map(|(name, rx, tx)| {
            let p = prev.iter().find(|p| &p.0 == name);
            let rate = |now: u64, before: Option<u64>| match before {
                Some(b) if now >= b && secs > 0.0 => ((now - b) as f64 / secs) as u64,
                _ => 0,
            };
            Net { iface: name.clone(), rx: rate(*rx, p.map(|p| p.1)), tx: rate(*tx, p.map(|p| p.2)) }
        })
        .collect()
}

fn read(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

#[cfg(unix)]
fn fs_space(dir: &std::path::Path) -> Option<(u64, u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs writes into the zeroed struct; c is a valid C string.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let bs = s.f_frsize as u64;
    Some((s.f_blocks as u64 * bs, s.f_bavail as u64 * bs, s.f_fsid as u64))
}
#[cfg(not(unix))]
fn fs_space(_dir: &std::path::Path) -> Option<(u64, u64, u64)> {
    None
}

fn disks(data_dir: &std::path::Path) -> Vec<Disk> {
    let root = fs_space(std::path::Path::new("/"));
    let data = fs_space(data_dir);
    let mut v = vec![];
    if let Some((total, free, _)) = root {
        v.push(Disk { name: "system".into(), total, free });
    }
    // Only when the data directory is on another filesystem (a share, a second disk).
    if let Some((total, free, id)) = data
        && root.is_none_or(|r| r.2 != id || r.0 != total)
    {
        v.push(Disk { name: "data".into(), total, free });
    }
    v
}

fn read_raw() -> Raw {
    Raw {
        cpu: read("/proc/stat").map(|t| parse_stat(&t)).unwrap_or_default(),
        net: read("/proc/net/dev").map(|t| parse_netdev(&t)).unwrap_or_default(),
    }
}

struct State {
    prev: Option<(Raw, Instant)>,
    samples: VecDeque<Sample>,
    last_request: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State { prev: None, samples: VecDeque::new(), last_request: None });

/// Take one sample now and add it to the history.
fn sample(app: &App) {
    let raw = read_raw();
    let now = Instant::now();
    let (total, avail, swap_total, swap_free) = read("/proc/meminfo").and_then(|t| parse_meminfo(&t)).unwrap_or_default();
    let mut st = STATE.lock().unwrap();
    let (cpu, cores, net) = match &st.prev {
        Some((p, at)) => {
            let pct = cpu_percent(&p.cpu, &raw.cpu);
            (
                pct.first().copied(),
                pct.iter().skip(1).copied().collect(),
                net_rates(&p.net, &raw.net, now.duration_since(*at).as_secs_f64()),
            )
        }
        None => (None, vec![], net_rates(&[], &raw.net, 0.0)),
    };
    let s = Sample {
        t: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        cpu,
        cores,
        load: read("/proc/loadavg").map(|t| parse_loadavg(&t)).unwrap_or_default(),
        mem_used_mb: total.saturating_sub(avail) / 1024,
        mem_total_mb: total / 1024,
        swap_used_mb: swap_total.saturating_sub(swap_free) / 1024,
        swap_total_mb: swap_total / 1024,
        temp_c: crate::thermal::cpu_temp(),
        net,
        disks: disks(&app.cfg.server.data_dir),
        tapkvm_rss_mb: read("/proc/self/status").and_then(|t| parse_rss_mb(&t)),
        viewers: app.hub.viewer_count(),
    };
    st.prev = Some((raw, now));
    st.samples.push_back(s);
    while st.samples.len() > HISTORY {
        st.samples.pop_front();
    }
}

/// Background task: samples while the dashboard is being looked at.
pub async fn run(app: Arc<App>) {
    loop {
        tokio::time::sleep(Duration::from_secs(INTERVAL)).await;
        let since = STATE.lock().unwrap().last_request.map(|t| t.elapsed());
        match since {
            Some(d) if d < AWAKE => sample(&app),
            Some(d) if d > FORGET => {
                let mut st = STATE.lock().unwrap();
                st.samples.clear();
                st.prev = None;
                st.last_request = None;
            }
            // Idle: nothing is read. The next first sample has no rates.
            Some(_) => STATE.lock().unwrap().prev = None,
            None => {}
        }
    }
}

/// Things that don't change while the system runs.
#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub model: Option<String>,
    pub board: String,
    /// D136: tested on this board, or from documentation with the number of values not confirmed.
    pub board_status: String,
    pub os: Option<String>,
    pub kernel: Option<String>,
    pub arch: &'static str,
    pub cpu_model: Option<String>,
    pub cores: usize,
    pub hostname: Option<String>,
    pub version: &'static str,
}

/// PC firmware often has a placeholder where the product name should be.
pub fn real_model(m: &str) -> bool {
    let l = m.to_ascii_lowercase();
    !m.is_empty()
        && !["system product name", "to be filled", "default string", "not specified", "o.e.m", "unknown"].iter().any(|p| l.contains(p))
}

/// `PRETTY_NAME` from os-release text.
pub fn os_pretty(text: &str) -> Option<String> {
    text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
}

/// The CPU's name from `/proc/cpuinfo` (the field differs per architecture).
pub fn cpu_model(text: &str) -> Option<String> {
    ["model name", "Model", "Hardware", "uarch", "isa"].iter().find_map(|k| {
        text.lines().find_map(|l| {
            let (key, v) = l.split_once(':')?;
            (key.trim() == *k && !v.trim().is_empty()).then(|| v.trim().to_string())
        })
    })
}

pub fn info() -> Info {
    Info {
        model: read("/proc/device-tree/model")
            .or_else(|| read("/sys/class/dmi/id/product_name"))
            .map(|m| m.trim_end_matches('\0').trim().to_string())
            .filter(|m| real_model(m)),
        board: crate::board::current().id.clone(),
        board_status: crate::board::status_text(crate::board::current()),
        os: read("/etc/os-release").and_then(|t| os_pretty(&t)),
        kernel: read("/proc/sys/kernel/osrelease").map(|s| s.trim().to_string()),
        arch: std::env::consts::ARCH,
        cpu_model: read("/proc/cpuinfo").and_then(|t| cpu_model(&t)),
        cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        hostname: read("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()),
        version: env!("CARGO_PKG_VERSION"),
    }
}

/// What the dashboard asks for. Wakes the sampler; the first call returns one
/// sample taken on the spot (without rates).
pub fn snapshot(app: &App) -> serde_json::Value {
    let empty = {
        let mut st = STATE.lock().unwrap();
        st.last_request = Some(Instant::now());
        st.samples.is_empty()
    };
    if empty {
        sample(app);
    }
    let st = STATE.lock().unwrap();
    serde_json::json!({
        "info": info(),
        "uptime_s": read("/proc/uptime").and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok()).map(|u| u as u64),
        "interval_s": INTERVAL,
        "history_max": HISTORY,
        "samples": st.samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT_A: &str =
        "cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\ncpu1 50 0 50 300 100 0 0 0 0 0\nintr 12345\nctxt 1\n";
    const STAT_B: &str = "cpu  200 0 200 800 100 0 0 0 0 0\ncpu0 150 0 150 400 0 0 0 0 0 0\ncpu1 50 0 50 400 100 0 0 0 0 0\nintr 12399\n";

    #[test]
    fn cpu_counters_become_percentages() {
        let (a, b) = (parse_stat(STAT_A), parse_stat(STAT_B));
        assert_eq!(a, [(1000, 800), (500, 400), (500, 400)]);
        let p = cpu_percent(&a, &b);
        // All: 300 more jiffies, 100 of them idle. cpu0: 200 more, none idle. cpu1: 100 more, all idle.
        assert!((p[0] - 66.67).abs() < 0.1 && (p[1] - 100.0).abs() < 0.01 && p[2].abs() < 0.01, "{p:?}");
        assert_eq!(cpu_percent(&a, &a), [0.0, 0.0, 0.0], "no time passed");
        assert!(parse_stat("garbage\n").is_empty());
    }

    #[test]
    fn memory_load_and_own_size() {
        let m = "MemTotal:         437364 kB\nMemFree:           51000 kB\nMemAvailable:     237364 kB\nSwapTotal:        204796 kB\nSwapFree:         104796 kB\n";
        assert_eq!(parse_meminfo(m), Some((437364, 237364, 204796, 104796)));
        assert_eq!(parse_meminfo("MemTotal: 1 kB\nMemAvailable: 1 kB\n"), Some((1, 1, 0, 0)), "no swap");
        assert_eq!(parse_meminfo("nothing"), None);
        assert_eq!(parse_loadavg("0.52 1.10 0.98 2/153 4242\n"), [0.52, 1.10, 0.98]);
        assert_eq!(parse_loadavg(""), [0.0; 3]);
        assert_eq!(parse_rss_mb("Name:\ttapkvm-server\nVmRSS:\t   20480 kB\n"), Some(20));
    }

    #[test]
    fn network_counters_become_rates() {
        let dev = |wlan_rx: u64, wlan_tx: u64| {
            format!(
                "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo:  999 9 0 0 0 0 0 0 999 9 0 0 0 0 0 0\n wlan0: {wlan_rx} 10 0 0 0 0 0 0 {wlan_tx} 12 0 0 0 0 0 0\n"
            )
        };
        let (a, b) = (parse_netdev(&dev(1000, 5000)), parse_netdev(&dev(6000, 105_000)));
        assert_eq!(a, [("wlan0".to_string(), 1000, 5000)], "loopback is left out");
        assert!(virtual_iface("lo") && virtual_iface("veth1a2b") && virtual_iface("docker0") && virtual_iface("br-9f3c"));
        assert!(
            !virtual_iface("wlan0")
                && !virtual_iface("eth0")
                && !virtual_iface("end0")
                && !virtual_iface("tailscale0")
                && !virtual_iface("wg0")
        );
        assert_eq!(net_rates(&a, &b, 5.0), [Net { iface: "wlan0".into(), rx: 1000, tx: 20_000 }]);
        assert_eq!(net_rates(&[], &b, 5.0)[0].rx, 0, "a new interface has no rate yet");
        assert_eq!(net_rates(&b, &a, 5.0)[0].tx, 0, "counters that went backwards");
        assert_eq!(net_rates(&a, &b, 0.0)[0].rx, 0);
    }

    #[test]
    fn names_of_the_os_and_cpu() {
        assert_eq!(
            os_pretty("NAME=x\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nID=debian\n").as_deref(),
            Some("Debian GNU/Linux 13 (trixie)")
        );
        assert_eq!(os_pretty("ID=arch\n"), None);
        assert!(
            real_model("Raspberry Pi Zero W Rev 1.1")
                && !real_model("System Product Name")
                && !real_model("To Be Filled By O.E.M.")
                && !real_model("")
        );
        assert_eq!(
            cpu_model("processor\t: 0\nmodel name\t: ARMv6-compatible processor rev 7 (v6l)\nModel\t: Raspberry Pi Zero W Rev 1.1\n")
                .as_deref(),
            Some("ARMv6-compatible processor rev 7 (v6l)")
        );
        assert_eq!(
            cpu_model("processor\t: 0\nBogoMIPS\t: 108.00\nModel\t\t: Raspberry Pi 4 Model B\n").as_deref(),
            Some("Raspberry Pi 4 Model B")
        );
        assert_eq!(cpu_model("processor : 0\nhart : 1\nisa : rv64imafdc\n").as_deref(), Some("rv64imafdc"));
        assert_eq!(cpu_model(""), None);
    }
}
