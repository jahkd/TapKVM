//! Talking to NetworkManager (`nmcli`) and reading what it reports.
//!
//! Part of the root helper (`netd/mod.rs`).

use super::*;

// ------------------------------------------------------------------ nmcli helpers

pub(super) async fn cmd(prog: &str, args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
    let fut = Command::new(prog).args(args).kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_secs(timeout_s), fut)
        .await
        // Never the arguments: they can contain a Wi-Fi password (security review N2).
        .map_err(|_| anyhow::anyhow!("{prog} {} timed out", args.first().copied().unwrap_or("")))??;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        anyhow::bail!("{}", if err.is_empty() { stdout.trim().to_string() } else { err });
    }
    Ok(stdout)
}

pub(super) async fn nmcli(args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
    cmd("nmcli", args, timeout_s).await
}

/// UUID of the saved **Wi-Fi** profile called `name` (never the setup hotspot,
/// never a wired or VPN profile that happens to share the name).
pub fn wifi_profile_uuid(listing: &str, name: &str) -> Option<String> {
    listing
        .lines()
        .map(split_terse)
        .find_map(|f| (f.len() >= 3 && f[2] == "802-11-wireless" && f[1] == name && name != HOTSPOT_CON).then(|| f[0].clone()))
}

/// Delete a saved Wi-Fi profile by UUID (security review N1: deleting by name
/// could remove another kind of connection with the same name).
pub(super) async fn delete_wifi_profile(name: &str) -> anyhow::Result<()> {
    let listing = nmcli(&["-t", "-f", "UUID,NAME,TYPE", "connection", "show"], 10).await?;
    let uuid = wifi_profile_uuid(&listing, name).ok_or_else(|| anyhow::anyhow!("no saved Wi-Fi network called '{name}'"))?;
    nmcli(&["connection", "delete", "uuid", &uuid], 15).await.map(|_| ())
}

/// Split one line of `nmcli -t` output (':' separated, '\:' and '\\' escaped).
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut esc = false;
    for c in line.chars() {
        if esc {
            out.last_mut().unwrap().push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == ':' {
            out.push(String::new());
        } else {
            out.last_mut().unwrap().push(c);
        }
    }
    out
}

pub(super) struct DevState {
    pub(super) wifi_connected: bool,
    pub(super) wifi_connection: Option<String>,
    /// Ethernet that leads somewhere (has a default gateway): counts as online.
    pub(super) ethernet_connected: bool,
    /// Any Ethernet link, including a direct cable to a DVR with no gateway.
    pub(super) ethernet_link: bool,
}

/// `nmcli -g IP4.GATEWAY,IP6.GATEWAY device show <dev>` → does it have a gateway?
/// A point-to-point cable (e.g. straight to a DVR, static IP, no gateway) has
/// none and must not stop the Wi-Fi watchdog / setup hotspot.
pub(super) fn has_gateway(out: &str) -> bool {
    out.lines().map(str::trim).any(|l| !l.is_empty() && l != "--")
}

pub(super) async fn device_state(iface: &str) -> DevState {
    let mut s = DevState { wifi_connected: false, wifi_connection: None, ethernet_connected: false, ethernet_link: false };
    if let Ok(out) = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"], 10).await {
        for line in out.lines() {
            let f = split_terse(line);
            if f.len() < 4 {
                continue;
            }
            let connected = f[2] == "connected";
            if f[0] == iface && connected && f[3] != HOTSPOT_CON {
                s.wifi_connected = true;
                s.wifi_connection = Some(f[3].clone());
            }
            if f[1] == "ethernet" && connected {
                s.ethernet_link = true;
                if nmcli(&["-g", "IP4.GATEWAY,IP6.GATEWAY", "device", "show", &f[0]], 10).await.is_ok_and(|o| has_gateway(&o)) {
                    s.ethernet_connected = true;
                }
            }
        }
    }
    s
}

pub(super) async fn saved_wifi() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(out) = nmcli(&["-t", "-f", "NAME,TYPE", "connection", "show"], 10).await {
        for line in out.lines() {
            let f = split_terse(line);
            if f.len() >= 2 && f[1] == "802-11-wireless" && f[0] != HOTSPOT_CON {
                v.push(f[0].clone());
            }
        }
    }
    v
}

pub(super) async fn scan(iface: &str, saved: &[String]) -> anyhow::Result<Vec<WifiNetwork>> {
    let out = nmcli(&["-t", "-f", "SSID,SIGNAL,SECURITY", "device", "wifi", "list", "ifname", iface, "--rescan", "yes"], 30).await?;
    let mut nets: Vec<WifiNetwork> = Vec::new();
    for line in out.lines() {
        let f = split_terse(line);
        if f.len() < 3 || f[0].is_empty() {
            continue;
        }
        let signal = f[1].parse().unwrap_or(0);
        match nets.iter_mut().find(|n| n.ssid == f[0]) {
            Some(n) => n.signal = n.signal.max(signal),
            None => nets.push(WifiNetwork {
                ssid: f[0].clone(),
                signal,
                security: if f[2].is_empty() { "open".into() } else { f[2].clone() },
                saved: saved.contains(&f[0]),
            }),
        }
    }
    nets.sort_by_key(|n| std::cmp::Reverse(n.signal));
    Ok(nets)
}

pub(super) async fn active_wifi_info(iface: &str) -> (Option<String>, Option<u8>, Option<String>) {
    let mut ssid = None;
    let mut signal = None;
    if let Ok(out) = nmcli(&["-t", "-f", "ACTIVE,SSID,SIGNAL", "device", "wifi", "list", "ifname", iface, "--rescan", "no"], 10).await {
        for line in out.lines() {
            let f = split_terse(line);
            if f.len() >= 3 && f[0] == "yes" {
                ssid = Some(f[1].clone());
                signal = f[2].parse().ok();
            }
        }
    }
    let ip = nmcli(&["-g", "IP4.ADDRESS", "device", "show", iface], 10)
        .await
        .ok()
        .and_then(|s| s.lines().next().map(|l| l.split('/').next().unwrap_or("").to_string()))
        .filter(|s| !s.is_empty());
    (ssid, signal, ip)
}

pub(super) async fn hotspot_clients(iface: &str) -> u32 {
    match cmd("iw", &["dev", iface, "station", "dump"], 5).await {
        Ok(out) => out.lines().filter(|l| l.starts_with("Station")).count() as u32,
        // Without `iw` we can't tell; assume someone is there (never drop a user mid-setup).
        Err(_) => 1,
    }
}
