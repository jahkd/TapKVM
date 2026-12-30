//! Host health for the dashboard: CPU, memory, temperature, Pi throttling,
//! Wi-Fi signal, model. All Linux-specific reads fail soft (None) elsewhere.

use serde::Serialize;
use std::sync::Mutex;

#[derive(Debug, Clone, Default, Serialize)]
pub struct SysInfo {
    /// Board profile this machine matched (`boards/<id>`, D69).
    pub board: String,
    /// OS profile (`distros/<id>`); `None` = an OS TapKVM has no profile for.
    pub os: Option<String>,
    pub model: Option<String>,
    pub cpu_percent: Option<f32>,
    pub mem_used_mb: Option<u64>,
    pub mem_total_mb: Option<u64>,
    pub temp_c: Option<f32>,
    /// Raw `vcgencmd get_throttled` value, e.g. "0x0".
    pub throttled: Option<String>,
    /// Decoded throttling flags (empty = all good).
    pub throttled_flags: Vec<String>,
    /// The owner turned the low-voltage warning off (`avoid_warnings=2` in config.txt),
    /// for example for a board with a faulty sensor. Its flags are then not in the list.
    pub voltage_ignored: bool,
    pub wifi_signal_dbm: Option<i32>,
    pub uptime_s: Option<u64>,
    pub load1: Option<f32>,
}

static CPU_PREV: Mutex<Option<(u64, u64)>> = Mutex::new(None);

fn read(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

fn cpu_percent() -> Option<f32> {
    let stat = read("/proc/stat")?;
    let line = stat.lines().next()?;
    let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    let total: u64 = v.iter().sum();
    let mut prev = CPU_PREV.lock().unwrap();
    let res = prev.map(|(pt, pi)| {
        let dt = total.saturating_sub(pt).max(1);
        let di = idle.saturating_sub(pi);
        100.0 * (1.0 - di as f32 / dt as f32)
    });
    *prev = Some((total, idle));
    res
}

fn meminfo() -> (Option<u64>, Option<u64>) {
    let Some(m) = read("/proc/meminfo") else { return (None, None) };
    let get = |k: &str| m.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse::<u64>().ok());
    match (get("MemTotal:"), get("MemAvailable:")) {
        (Some(t), Some(a)) => (Some((t - a) / 1024), Some(t / 1024)),
        _ => (None, None),
    }
}

/// Decode the Pi firmware throttling bits.
pub fn decode_throttled(v: u32) -> Vec<String> {
    let bits = [
        (0, "under-voltage now"),
        (1, "ARM frequency capped now"),
        (2, "throttled now"),
        (3, "soft temperature limit now"),
        (16, "under-voltage occurred"),
        (17, "frequency capping occurred"),
        (18, "throttling occurred"),
        (19, "soft temperature limit occurred"),
    ];
    bits.iter().filter(|(b, _)| v & (1 << b) != 0).map(|(_, s)| s.to_string()).collect()
}

/// The lines of a config.txt that are for all models, without comments: a line under a
/// filter such as `[pi4]` can be for another board.
pub(crate) fn config_txt_lines(config: &str) -> impl Iterator<Item = &str> {
    let mut all = true;
    config.lines().map(|l| l.split('#').next().unwrap_or_default().trim()).filter(move |l| {
        if l.starts_with('[') {
            all = l.eq_ignore_ascii_case("[all]");
            return false;
        }
        all
    })
}

/// Does this config.txt turn the low-voltage warning off? Only `avoid_warnings=2` does.
fn voltage_warning_off(config: &str) -> bool {
    config_txt_lines(config).filter_map(|l| l.strip_prefix("avoid_warnings=")).last().is_some_and(|v| v.trim() == "2")
}

/// The bits of `get_throttled` without a low voltage, and without the slower clock that the
/// firmware sets because of it. Heat alone still counts.
fn without_voltage(v: u32) -> u32 {
    let now = if v & 1 != 0 { 0b111 } else { 0 };
    let before = if v & (1 << 16) != 0 { 0b111 << 16 } else { 0 };
    v & !(now | before)
}

pub async fn collect(wifi_iface: &str) -> SysInfo {
    let (used, total) = meminfo();
    let mut s = SysInfo {
        board: crate::board::current().id.clone(),
        os: crate::distro::current().map(|o| o.id.clone()),
        model: read("/proc/device-tree/model").map(|m| m.trim_end_matches('\0').trim().to_string()),
        cpu_percent: cpu_percent(),
        mem_used_mb: used,
        mem_total_mb: total,
        temp_c: crate::thermal::cpu_temp(),
        uptime_s: read("/proc/uptime").and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok()).map(|u| u as u64),
        load1: read("/proc/loadavg").and_then(|l| l.split_whitespace().next()?.parse().ok()),
        ..Default::default()
    };
    // Only boards whose firmware reports power problems this way (Raspberry Pi).
    if crate::board::current().power.monitor == "vcgencmd"
        && let Ok(Ok(out)) =
            tokio::time::timeout(std::time::Duration::from_secs(2), tokio::process::Command::new("vcgencmd").arg("get_throttled").output())
                .await
    {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(v) = text.trim().strip_prefix("throttled=") {
            s.throttled = Some(v.to_string());
            if let Ok(n) = u32::from_str_radix(v.trim_start_matches("0x"), 16) {
                s.voltage_ignored =
                    ["/boot/firmware/config.txt", "/boot/config.txt"].iter().find_map(|p| read(p)).is_some_and(|t| voltage_warning_off(&t));
                s.throttled_flags = decode_throttled(if s.voltage_ignored { without_voltage(n) } else { n });
            }
        }
    }
    if let Some(w) = read("/proc/net/wireless") {
        // "wlan0: 0000   54.  -56.  -256 ..."
        for line in w.lines().skip(2) {
            if line.trim_start().starts_with(&format!("{wifi_iface}:")) {
                s.wifi_signal_dbm =
                    line.split_whitespace().nth(3).and_then(|x| x.trim_end_matches('.').parse::<f32>().ok()).map(|x| x as i32);
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn throttled_bits() {
        assert!(super::decode_throttled(0).is_empty());
        let f = super::decode_throttled(0x50005);
        assert!(f.contains(&"under-voltage now".to_string()));
        assert!(f.contains(&"throttling occurred".to_string()));
        assert_eq!(f.len(), 4);
    }

    /// A faulty sensor must not send alerts or stop the system updates, if the owner says so.
    #[test]
    fn the_owner_can_turn_the_low_voltage_warning_off() {
        use super::{decode_throttled, voltage_warning_off as off, without_voltage as rest};
        assert!(off("arm_64bit=1\n[pi4]\narm_boost=1\n[all]\navoid_warnings=2 # faulty sensor\n"));
        assert!(!off("avoid_warnings=1\n"), "1 hides only the picture on the screen");
        assert!(!off("[pi4]\navoid_warnings=2\n"), "a filter: for another model");
        assert!(!off("#avoid_warnings=2\n") && !off(""));
        assert!(!off("avoid_warnings=2\navoid_warnings=0\n"), "the last line counts");

        assert!(decode_throttled(rest(0x50005)).is_empty(), "low voltage, and the slower clock because of it");
        assert_eq!(decode_throttled(rest(0x4)), ["throttled now"], "slower without a low voltage: heat");
        assert_eq!(decode_throttled(rest(0x8 | 0x50005)), ["soft temperature limit now"]);
        assert_eq!(decode_throttled(rest(0x50004)), ["throttled now"], "the low voltage was before, the heat is now");
    }
}
