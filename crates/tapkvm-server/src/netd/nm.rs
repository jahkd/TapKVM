//! Talking to NetworkManager (`nmcli`) and reading what it reports.
//!
//! Part of the root helper (`netd/mod.rs`).

use super::*;

// ------------------------------------------------------------------ nmcli helpers

/// Runs the system tools the helper uses (nmcli, iw, systemctl, ...). The
/// one seam between the helper's logic and the machine (D142): tests put a
/// scripted runner in place with [`with_runner`], so they behave the same on
/// any host, with or without NetworkManager or Wi-Fi.
pub trait CommandRunner: Send + Sync {
    fn run<'a>(&'a self, prog: &'a str, args: &'a [&'a str], timeout_s: u64)
    -> futures_util::future::BoxFuture<'a, anyhow::Result<String>>;
}

tokio::task_local! {
    static RUNNER: Arc<dyn CommandRunner>;
}

/// Run `f` with `runner` answering every command it (and nothing it spawns) runs.
#[cfg(test)]
pub async fn with_runner<F: std::future::Future>(runner: Arc<dyn CommandRunner>, f: F) -> F::Output {
    RUNNER.scope(runner, f).await
}

/// The scripted runner a test put in place, if any (never in the real helper).
pub(crate) fn scripted() -> Option<Arc<dyn CommandRunner>> {
    RUNNER.try_with(|r| r.clone()).ok()
}

/// `tokio::spawn`, keeping a test's scripted runner for the spawned task.
pub(crate) fn spawn<F>(f: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    match scripted() {
        Some(r) => tokio::spawn(RUNNER.scope(r, f)),
        None => tokio::spawn(f),
    }
}

pub(super) async fn cmd(prog: &str, args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
    if let Some(r) = scripted() {
        return r.run(prog, args, timeout_s).await;
    }
    real_cmd(prog, args, timeout_s).await
}

async fn real_cmd(prog: &str, args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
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

/// Delete every saved Wi-Fi profile called `name`, by UUID (security review
/// N1: deleting by name could remove another kind of connection with the same
/// name). A profile that stays would join the network again.
pub(super) async fn delete_wifi_profile(name: &str) -> anyhow::Result<()> {
    let listing = nmcli(&["-t", "-f", "UUID,NAME,TYPE", "connection", "show"], 10).await?;
    let uuids = wifi_profile_uuids(&listing, name);
    anyhow::ensure!(!uuids.is_empty(), "no saved Wi-Fi network called '{name}'");
    let mut result = Ok(());
    for uuid in &uuids {
        let r = nmcli(&["connection", "delete", "uuid", uuid], 15).await;
        result = result.and(r.map(|_| ()));
    }
    result
}

/// UUIDs of every saved **Wi-Fi** profile called `name` (never the setup hotspot,
/// never a wired or VPN profile that happens to share the name).
pub fn wifi_profile_uuids(listing: &str, name: &str) -> Vec<String> {
    listing
        .lines()
        .map(split_terse)
        .filter(|f| f.len() >= 3 && f[2] == "802-11-wireless" && f[1] == name && name != HOTSPOT_CON)
        .map(|f| f[0].clone())
        .collect()
}

// ------------------------------------------------------------------ profiles as files (D81)
//
// A Wi-Fi password given to `nmcli … password <psk>` is on nmcli's command
// line for as long as the join takes, where every Linux account on the device
// can read it (`ps`). So a profile that carries a password is written as a
// NetworkManager keyfile (root, 0600) and loaded from there; nmcli is only
// told the file's path and the profile's UUID.

/// Where NetworkManager keeps profiles as keyfiles, on every supported system.
pub const NM_PROFILE_DIR: &str = "/etc/NetworkManager/system-connections";

/// A random (version 4) UUID.
pub fn new_uuid() -> String {
    use rand::RngExt;
    let mut b = [0u8; 16];
    rand::rng().fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// A string value in keyfile syntax: backslash, line breaks and every space
/// escaped (unescaped leading and trailing spaces would be dropped).
pub fn keyfile_escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 8);
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ' ' => out.push_str("\\s"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// An SSID as the keyfile's list of byte values (`72;111;109;101;`): any
/// character is safe that way, including `;` and non-ASCII.
pub fn keyfile_ssid(ssid: &str) -> String {
    ssid.bytes().map(|b| format!("{b};")).collect()
}

/// The key management for a network, from what the scan said about it
/// (`WPA2`, `WPA1 WPA2`, `WPA2 WPA3`, `WPA3`, …). `None` = this kind of network
/// isn't joined from a keyfile (WEP, enterprise): the caller uses nmcli's own
/// detection. A network the scan didn't see is taken to be WPA2.
pub fn key_mgmt_for(security: Option<&str>) -> Option<&'static str> {
    let Some(s) = security else { return Some("wpa-psk") };
    let has = |w: &str| s.split_whitespace().any(|x| x.eq_ignore_ascii_case(w));
    if has("WEP") || s.contains("802.1X") || s.contains("EAP") {
        None
    } else if has("WPA3") && !has("WPA2") && !has("WPA1") && !has("WPA") {
        Some("sae")
    } else {
        Some("wpa-psk")
    }
}

/// Keyfile of a Wi-Fi network joined with a password. `hidden`: the network
/// doesn't broadcast its name, so NetworkManager probes for it by name.
pub fn wifi_keyfile(uuid: &str, ssid: &str, iface: &str, psk: &str, key_mgmt: &str, hidden: bool) -> String {
    format!(
        "[connection]\nid={}\nuuid={uuid}\ntype=wifi\ninterface-name={}\n\n[wifi]\nmode=infrastructure\nssid={}\n{}\n[wifi-security]\nkey-mgmt={key_mgmt}\npsk={}\n\n[ipv4]\nmethod=auto\n\n[ipv6]\nmethod=auto\n",
        keyfile_escape(ssid),
        keyfile_escape(iface),
        keyfile_ssid(ssid),
        if hidden { "hidden=true\n" } else { "" },
        keyfile_escape(psk),
    )
}

/// The nmcli arguments that join `ssid` by nmcli's own means (open networks,
/// and kinds a keyfile can't describe). `hidden yes`: the network doesn't
/// broadcast its name.
pub fn join_argv<'a>(ssid: &'a str, iface: &'a str, password: Option<&'a str>, hidden: bool) -> Vec<&'a str> {
    let mut v = vec!["-w", "45", "device", "wifi", "connect", ssid];
    if let Some(p) = password {
        v.extend(["password", p]);
    }
    v.extend(["ifname", iface]);
    if hidden {
        v.extend(["hidden", "yes"]);
    }
    v
}

/// Keyfile of the setup hotspot: an access point on 2.4 GHz, WPA2 (AES) only,
/// NetworkManager's shared mode for addresses (10.42.0.1), never started by
/// itself.
/// The address is fixed: the setup page and the DNS answers name it, and with another shared
/// connection NetworkManager would take the next range (D252).
pub fn hotspot_keyfile(uuid: &str, ssid: &str, iface: &str, psk: &str) -> String {
    format!(
        "[connection]\nid={HOTSPOT_CON}\nuuid={uuid}\ntype=wifi\ninterface-name={}\nautoconnect=false\n\n[wifi]\nmode=ap\nband=bg\nssid={}\n\n[wifi-security]\nkey-mgmt=wpa-psk\nproto=rsn;\npairwise=ccmp;\ngroup=ccmp;\npsk={}\n\n[ipv4]\nmethod=shared\naddress1=10.42.0.1/24\n\n[ipv6]\nmethod=ignore\n",
        keyfile_escape(iface),
        keyfile_ssid(ssid),
        keyfile_escape(psk),
    )
}

/// Write `text` as `<dir>/tapkvm-<uuid>.nmconnection`, readable by root only.
pub fn write_profile(dir: &std::path::Path, uuid: &str, text: &str) -> anyhow::Result<std::path::PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = dir.join(format!("tapkvm-{uuid}.nmconnection"));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    Ok(path)
}

/// Hand a profile to NetworkManager without its password ever being on a
/// command line (`dir`: [`NM_PROFILE_DIR`]). An error means NetworkManager did
/// not take the file (and the file is gone again); nothing was started.
pub(super) async fn load_profile(dir: &std::path::Path, uuid: &str, text: &str) -> anyhow::Result<()> {
    let path = write_profile(dir, uuid, text)?;
    crate::selinux::relabel(&[path.as_path()], false); // D109: NetworkManager is confined on Fedora/EL
    let p = path.to_string_lossy().into_owned();
    let loaded = match nmcli(&["connection", "load", &p], 15).await {
        Ok(_) => nmcli(&["-g", "connection.uuid", "connection", "show", "uuid", uuid], 10).await.map(|_| ()),
        Err(e) => Err(e),
    };
    if loaded.is_err() {
        let _ = std::fs::remove_file(&path);
    }
    loaded
}

/// Remove a profile this helper loaded (NetworkManager deletes its file).
pub(super) async fn delete_profile_uuid(dir: &std::path::Path, uuid: &str) {
    let _ = nmcli(&["connection", "delete", "uuid", uuid], 15).await;
    let _ = std::fs::remove_file(dir.join(format!("tapkvm-{uuid}.nmconnection")));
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

#[derive(Clone)]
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

/// A default route of a cable that is plugged in.
fn live_routes(out: &str) -> impl Iterator<Item = &str> {
    out.lines().filter(|l| l.starts_with("default") && !l.split_whitespace().any(|w| w == "linkdown"))
}

/// Does the kernel have a default route through `dev`?
async fn has_route(family: &str, dev: &str) -> bool {
    cmd("ip", &[family, "route", "show", "default", "dev", dev], 5).await.is_ok_and(|o| live_routes(&o).next().is_some())
}

/// Does the box reach a network without the Wi-Fi interface `wifi`?
pub(super) async fn other_network(wifi: &str) -> bool {
    for family in ["-4", "-6"] {
        let out = cmd("ip", &[family, "route", "show", "default"], 5).await.unwrap_or_default();
        if live_routes(&out).any(|l| !l.split_whitespace().any(|w| w == wifi)) {
            return true;
        }
    }
    false
}

pub(super) async fn device_state(iface: &str) -> DevState {
    let mut s = DevState { wifi_connected: false, wifi_connection: None, ethernet_connected: false, ethernet_link: false };
    if let Ok(out) = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"], 10).await {
        for line in out.lines() {
            let f = split_terse(line);
            if f.len() < 4 {
                continue;
            }
            // "connected (externally)": another program set the interface up.
            let connected = f[2].starts_with("connected");
            if f[0] == iface && connected && f[3] != HOTSPOT_CON {
                s.wifi_connected = true;
                s.wifi_connection = Some(f[3].clone());
            }
            if f[1] == "ethernet" && connected {
                s.ethernet_link = true;
                if nmcli(&["-g", "IP4.GATEWAY,IP6.GATEWAY", "device", "show", &f[0]], 10).await.is_ok_and(|o| has_gateway(&o)) {
                    s.ethernet_connected = true;
                }
            } else if f[1] == "ethernet" && f[2] == "unmanaged" && (has_route("-4", &f[0]).await || has_route("-6", &f[0]).await) {
                (s.ethernet_link, s.ethernet_connected) = (true, true);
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

/// Why NetworkManager can't be used to manage Wi-Fi here (`None` = it can).
pub(super) async fn network_manager_problem() -> Option<String> {
    network_manager_problem_in(&["/usr/bin/nmcli", "/bin/nmcli", "/usr/sbin/nmcli"], Duration::from_secs(2)).await
}

/// [`network_manager_problem`] with the places nmcli may be installed and the
/// pause between the checks whether it runs.
pub(super) async fn network_manager_problem_in(nmcli_paths: &[&str], wait: Duration) -> Option<String> {
    let has = nmcli_paths.iter().any(|p| std::path::Path::new(p).exists());
    if !has {
        return Some("NetworkManager (nmcli) is not installed".into());
    }
    // Give it a moment at boot: the helper can start before NetworkManager is up.
    for _ in 0..10 {
        if cmd("nmcli", &["-t", "-f", "RUNNING", "general"], 5).await.is_ok_and(|o| o.trim() == "running") {
            return None;
        }
        tokio::time::sleep(wait).await;
    }
    Some("NetworkManager is installed but not running (another network service manages this system)".into())
}

/// A scripted stand-in for the system tools for tests in the helper and its
/// admin jobs (D142): records every command line and answers it from rules
/// (by the start of the line), which a test can change while a flow runs.
#[cfg(test)]
pub(crate) mod script {
    use std::sync::{Arc, Mutex};

    type Reply = Result<String, String>;

    #[derive(Default)]
    pub(crate) struct Script {
        calls: Mutex<Vec<String>>,
        /// Answered once each, before the rules, in order.
        once: Mutex<Vec<(String, Reply)>>,
        rules: Mutex<Vec<(String, Reply)>>,
    }

    fn own(r: Result<&str, &str>) -> Reply {
        r.map(str::to_string).map_err(str::to_string)
    }

    impl Script {
        pub(crate) fn new(rules: &[(&str, Result<&str, &str>)]) -> Arc<Self> {
            let s = Script::default();
            *s.rules.lock().unwrap() = rules.iter().map(|(k, r)| (k.to_string(), own(*r))).collect();
            Arc::new(s)
        }

        /// Answer lines starting with `prefix` this way from now on (ahead of older rules).
        pub(crate) fn set(&self, prefix: &str, reply: Result<&str, &str>) {
            let mut rules = self.rules.lock().unwrap();
            rules.retain(|(k, _)| k != prefix);
            rules.insert(0, (prefix.to_string(), own(reply)));
        }

        /// Answer the next line starting with `prefix` this way, once.
        pub(crate) fn once(&self, prefix: &str, reply: Result<&str, &str>) {
            self.once.lock().unwrap().push((prefix.to_string(), own(reply)));
        }

        pub(crate) fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }

        /// How many command lines started with `prefix`.
        pub(crate) fn count(&self, prefix: &str) -> usize {
            self.calls().iter().filter(|c| c.starts_with(prefix)).count()
        }

        pub(crate) fn clear(&self) {
            self.calls.lock().unwrap().clear();
        }

        fn answer(&self, line: &str) -> Reply {
            let mut once = self.once.lock().unwrap();
            if let Some(i) = once.iter().position(|(k, _)| line.starts_with(k.as_str())) {
                return once.remove(i).1;
            }
            drop(once);
            self.rules
                .lock()
                .unwrap()
                .iter()
                .find(|(k, _)| line.starts_with(k.as_str()))
                .map(|(_, r)| r.clone())
                .unwrap_or(Err("not scripted".into()))
        }
    }

    impl super::CommandRunner for Script {
        fn run<'a>(&'a self, prog: &'a str, args: &'a [&'a str], _t: u64) -> futures_util::future::BoxFuture<'a, anyhow::Result<String>> {
            let line = format!("{prog} {}", args.join(" "));
            self.calls.lock().unwrap().push(line.clone());
            let r = self.answer(&line);
            Box::pin(async move { r.map_err(|e| anyhow::anyhow!("{e}")) })
        }
    }
}
