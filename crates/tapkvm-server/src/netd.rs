//! `tapkvm-server netd` — the small root helper (DECISIONS.md D9, D10, D11).
//!
//! Responsibilities:
//! 1. **Wi-Fi watchdog.** If `wlan0` is not connected:
//!    * no saved Wi-Fi networks at all → start the setup hotspot immediately;
//!    * offline 30 s → ask NetworkManager to reconnect;
//!    * offline 60 s → toggle the Wi-Fi radio;
//!    * offline `offline_timeout_s` (120 s) → start the setup hotspot.
//!
//!    In hotspot mode, every `hotspot_retry_s` (300 s) **if nobody is connected
//!    to the hotspot**, it tries the saved networks again.
//!    No hotspot is started while Ethernet is connected (e.g. a wired Pi 3).
//! 2. **Hotspot.** SSID `<prefix>-<last 4 hex of MAC>`, WPA2 password from
//!    `/etc/tapkvm/hotspot.psk`. NetworkManager's shared mode gives 10.42.0.1 +
//!    DHCP; `/etc/NetworkManager/dnsmasq-shared.d/tapkvm-captive.conf` (installed
//!    by setup-pi.sh) answers every DNS name with 10.42.0.1 so phones pop up the
//!    setup page automatically.
//! 3. **Privileged actions** for the server: Wi-Fi changes, capture-module
//!    reload, reboot, service restart.
//!
//! Requests arrive on a Unix socket (see `netctl.rs`). Recent netd events are
//! returned in `status` so the server can show them in the admin log.

use crate::config::Config;
use crate::netctl::{NetdRequest, NetdResponse, WifiNetwork};
use crate::netd_admin as admin;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Mutex;
use tracing::{info, warn};

const HOTSPOT_CON: &str = "tapkvm-hotspot";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Client,
    Hotspot,
}

struct State {
    mode: Mode,
    offline_since: Option<Instant>,
    tried_reconnect: bool,
    tried_radio: bool,
    hotspot_since: Option<Instant>,
    last_retry: Option<Instant>,
    last_error: Option<String>,
    connecting: Option<String>,
    networks: Vec<WifiNetwork>,
    events: VecDeque<serde_json::Value>,
    seq: u64,
    first_check: bool,
    /// Wi-Fi capability (present, AP mode), re-probed every few minutes.
    cap: Option<(Instant, crate::wifi_cap::WifiCap)>,
    /// The "no hotspot here" note was logged (once, not every tick).
    cap_noted: bool,
    /// Wi-Fi self-repair state (D61, `netd_repair.rs`).
    repair: crate::netd_repair::Repair,
}

struct Netd {
    cfg: Config,
    st: Mutex<State>,
    /// Serialises NetworkManager operations (watchdog vs. API requests).
    op: Mutex<()>,
    /// Admin-configured NTP servers (sent by the server, D40).
    ntp_extra: Mutex<Vec<String>>,
}

impl Netd {
    fn new(cfg: Config) -> Self {
        Netd {
            cfg,
            st: Mutex::new(State {
                mode: Mode::Client,
                offline_since: None,
                tried_reconnect: false,
                tried_radio: false,
                hotspot_since: None,
                last_retry: None,
                last_error: None,
                connecting: None,
                networks: Vec::new(),
                events: VecDeque::new(),
                repair: Default::default(),
                seq: 0,
                first_check: true,
                cap: None,
                cap_noted: false,
            }),
            op: Mutex::new(()),
            ntp_extra: Mutex::new(Vec::new()),
        }
    }

    /// An event for something done automatically: also goes to the audit
    /// trail as actor "system" (D61: anything done without asking is recorded).
    async fn audited(&self, level: &str, action: &str, msg: String) {
        self.event(level, msg.clone()).await;
        if let Some(ev) = self.st.lock().await.events.back_mut() {
            ev["audit"] = action.into();
        }
    }

    /// Wi-Fi self-repair tick (D61): gateway ping, driver reload, rate-limited reboot.
    async fn repair_tick(&self) {
        use crate::netd_repair::{Action, MAX_REBOOTS_PER_DAY, REBOOT_LOG, recent_reboots};
        let now = Instant::now();
        if !self.st.lock().await.repair.due(now) {
            return;
        }
        let iface = self.iface().to_string();
        let chip_ok = cmd("iw", &["dev", &iface, "info"], 5).await.is_ok();
        let link_ok = if self.st.lock().await.mode == Mode::Client && device_state(&iface).await.wifi_connected {
            let routes = cmd("ip", &["-4", "route", "show", "default"], 5).await.unwrap_or_default();
            match crate::netd_time::parse_gateway(&routes) {
                Some(gw) => Some(cmd("ping", &["-c", "1", "-W", "3", "-I", &iface, &gw], 6).await.is_ok()),
                None => None,
            }
        } else {
            None
        };
        let log = std::fs::read_to_string(REBOOT_LOG).unwrap_or_default();
        let now_s = crate::db::unix_now();
        let recent = recent_reboots(&log, now_s);
        let action = self.st.lock().await.repair.observe(now, link_ok, chip_ok, recent.len());
        match action {
            Action::None => {}
            Action::ReloadDriver => {
                self.audited(
                    "warn",
                    "wifi.driver_reload",
                    format!(
                        "Wi-Fi chip not answering (chip {}, router {}): reloading the driver",
                        if chip_ok { "ok" } else { "silent" },
                        match link_ok {
                            Some(true) => "ok",
                            Some(false) => "unreachable",
                            None => "n/a",
                        }
                    ),
                )
                .await;
                // Which module: the kernel knows while the chip is still listed;
                // the board profile says it when the chip has vanished.
                let Some(driver) = wifi_driver(&iface, &crate::board::current().wifi.driver) else {
                    self.event(
                        "warn",
                        "Wi-Fi driver reload skipped: this board's Wi-Fi driver is not known (set wifi.driver in its boards/ profile)"
                            .into(),
                    )
                    .await;
                    return;
                };
                let _ = cmd("modprobe", &["-r", "--", &driver], 20).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                let r = cmd("modprobe", &["--", &driver], 20).await;
                tokio::time::sleep(Duration::from_secs(5)).await;
                let _ = cmd("iw", &["dev", &iface, "set", "power_save", "off"], 5).await;
                if let Err(e) = r {
                    self.event("error", format!("Wi-Fi driver reload failed: {e}")).await;
                }
            }
            Action::Reboot => {
                self.audited("error", "system.auto_reboot", format!("Wi-Fi still broken after {} min, driver reload didn't help: rebooting ({} of {MAX_REBOOTS_PER_DAY} allowed per day)", crate::netd_repair::REBOOT_AFTER.as_secs() / 60, recent.len() + 1)).await;
                let mut keep: Vec<String> = recent.iter().map(|t| t.to_string()).collect();
                keep.push(now_s.to_string());
                if let Some(d) = std::path::Path::new(REBOOT_LOG).parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(REBOOT_LOG, keep.join("\n") + "\n");
                // Give the server a poll (5 s) to copy the audit event, then reboot
                // cleanly: systemd stops tapkvm-server, which saves its database.
                tokio::time::sleep(Duration::from_secs(12)).await;
                let _ = cmd("systemctl", &["reboot"], 30).await;
            }
            Action::RebootRefused => {
                self.audited("error", "system.auto_reboot_refused", format!("Wi-Fi still broken but already rebooted {MAX_REBOOTS_PER_DAY} times in 24 h: not rebooting again; power-cycle the device")).await;
            }
        }
    }

    async fn event(&self, level: &str, msg: String) {
        match level {
            "warn" => warn!("{msg}"),
            "error" => tracing::error!("{msg}"),
            _ => info!("{msg}"),
        }
        let mut st = self.st.lock().await;
        st.seq += 1;
        let ev = json!({"seq": st.seq, "ts": crate::events::now_ms(), "level": level, "message": msg});
        st.events.push_back(ev);
        while st.events.len() > 100 {
            st.events.pop_front();
        }
    }

    fn iface(&self) -> &str {
        &self.cfg.network.wifi_iface
    }

    fn hotspot_ssid(&self) -> String {
        if let Ok(s) = std::fs::read_to_string("/etc/tapkvm/hotspot.ssid") {
            let s = s.trim();
            if !s.is_empty() {
                return s.to_string();
            }
        }
        let mac = std::fs::read_to_string(format!("/sys/class/net/{}/address", self.iface())).unwrap_or_default();
        let suffix: String = mac.trim().replace(':', "").chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        format!("{}-{}", self.cfg.network.hotspot_ssid_prefix, suffix.to_uppercase())
    }

    fn hotspot_password(&self) -> String {
        std::fs::read_to_string(&self.cfg.network.hotspot_password_file)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() >= 8)
            .unwrap_or_else(|| "pi-jaCk3r".to_string())
    }
}

// ------------------------------------------------------------------ nmcli helpers

async fn cmd(prog: &str, args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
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

async fn nmcli(args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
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
async fn delete_wifi_profile(name: &str) -> anyhow::Result<()> {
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

struct DevState {
    wifi_connected: bool,
    wifi_connection: Option<String>,
    /// Ethernet that leads somewhere (has a default gateway): counts as online.
    ethernet_connected: bool,
    /// Any Ethernet link, including a direct cable to a DVR with no gateway.
    ethernet_link: bool,
}

/// `nmcli -g IP4.GATEWAY,IP6.GATEWAY device show <dev>` → does it have a gateway?
/// A point-to-point cable (e.g. straight to a DVR, static IP, no gateway) has
/// none and must not stop the Wi-Fi watchdog / setup hotspot.
fn has_gateway(out: &str) -> bool {
    out.lines().map(str::trim).any(|l| !l.is_empty() && l != "--")
}

async fn device_state(iface: &str) -> DevState {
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

async fn saved_wifi() -> Vec<String> {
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

async fn scan(iface: &str, saved: &[String]) -> anyhow::Result<Vec<WifiNetwork>> {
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

async fn active_wifi_info(iface: &str) -> (Option<String>, Option<u8>, Option<String>) {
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

async fn hotspot_clients(iface: &str) -> u32 {
    match cmd("iw", &["dev", iface, "station", "dump"], 5).await {
        Ok(out) => out.lines().filter(|l| l.starts_with("Station")).count() as u32,
        // Without `iw` we can't tell; assume someone is there (never drop a user mid-setup).
        Err(_) => 1,
    }
}

/// Start of the error when the hotspot can't exist on this hardware.
const NO_HOTSPOT: &str = "no hotspot here: ";

impl Netd {
    /// Does this machine have Wi-Fi, and can it be an access point? Probed
    /// (sysfs + `iw`), cached for five minutes: a USB adapter can be plugged in.
    async fn wifi_cap(&self) -> crate::wifi_cap::WifiCap {
        if let Some((at, c)) = &self.st.lock().await.cap
            && at.elapsed() < Duration::from_secs(300)
        {
            return c.clone();
        }
        let iface = self.iface().to_string();
        let present = crate::wifi_cap::present_in("/sys/class/net", &iface);
        let iw = if present {
            match crate::wifi_cap::phy_in("/sys/class/net", &iface) {
                Some(phy) => cmd("iw", &["phy", &phy, "info"], 5).await.ok(),
                None => cmd("iw", &["list"], 5).await.ok(),
            }
        } else {
            None
        };
        let c = crate::wifi_cap::judge(&iface, present, iw.as_deref());
        self.st.lock().await.cap = Some((Instant::now(), c.clone()));
        c
    }

    /// A failed automatic hotspot start. "Can't exist here" is said once, as a
    /// note; real failures are errors every time.
    async fn hotspot_failed(&self, what: &str, e: anyhow::Error) {
        let msg = e.to_string();
        match msg.strip_prefix(NO_HOTSPOT) {
            Some(why) => {
                let first = !std::mem::replace(&mut self.st.lock().await.cap_noted, true);
                if first {
                    self.event("warn", format!("setup hotspot not available: {why}")).await;
                }
            }
            None => self.event("error", format!("could not {what} hotspot: {msg}")).await,
        }
    }

    async fn hotspot_up(&self, reason: &str) -> anyhow::Result<()> {
        if let Some(why) = self.wifi_cap().await.hotspot_unavailable {
            anyhow::bail!("{NO_HOTSPOT}{why}");
        }
        let iface = self.iface().to_string();
        // Cache a scan first: with one radio we cannot scan while the AP is up.
        let saved = saved_wifi().await;
        if let Ok(n) = scan(&iface, &saved).await {
            self.st.lock().await.networks = n;
        }
        let _ = nmcli(&["connection", "delete", "id", HOTSPOT_CON], 15).await;
        let ssid = self.hotspot_ssid();
        let psk = self.hotspot_password();
        nmcli(&["device", "wifi", "hotspot", "ifname", &iface, "con-name", HOTSPOT_CON, "ssid", &ssid, "band", "bg", "password", &psk], 40)
            .await?;
        let _ = nmcli(&["connection", "modify", HOTSPOT_CON, "connection.autoconnect", "no"], 10).await;
        {
            let mut st = self.st.lock().await;
            st.mode = Mode::Hotspot;
            st.hotspot_since = Some(Instant::now());
            st.last_retry = Some(Instant::now());
        }
        self.event("warn", format!("setup hotspot '{ssid}' started ({reason}); join it and open http://10.42.0.1")).await;
        Ok(())
    }

    async fn hotspot_down(&self) {
        let _ = nmcli(&["connection", "down", "id", HOTSPOT_CON], 20).await;
    }

    /// Try saved networks. Returns true if Wi-Fi is now connected.
    async fn try_saved(&self) -> bool {
        let iface = self.iface().to_string();
        let _ = nmcli(&["-w", "40", "device", "connect", &iface], 50).await;
        device_state(&iface).await.wifi_connected
    }

    async fn enter_client_mode(&self, ssid: Option<String>) {
        let mut st = self.st.lock().await;
        st.mode = Mode::Client;
        st.offline_since = None;
        st.tried_reconnect = false;
        st.tried_radio = false;
        st.hotspot_since = None;
        drop(st);
        self.event("info", format!("Wi-Fi connected{}", ssid.map(|s| format!(" to '{s}'")).unwrap_or_default())).await;
    }

    async fn watchdog_tick(&self) {
        let Ok(_op) = self.op.try_lock() else { return };
        let iface = self.iface().to_string();
        let dev = device_state(&iface).await;
        let (mode, first) = {
            let mut st = self.st.lock().await;
            let f = st.first_check;
            st.first_check = false;
            (st.mode, f)
        };
        match mode {
            Mode::Client => {
                if dev.wifi_connected {
                    let was_offline = self.st.lock().await.offline_since.is_some();
                    if was_offline {
                        self.enter_client_mode(dev.wifi_connection).await;
                    }
                    return;
                }
                if dev.ethernet_connected {
                    self.st.lock().await.offline_since = None;
                    return;
                }
                if first && saved_wifi().await.is_empty() {
                    if let Err(e) = self.hotspot_up("no saved Wi-Fi networks").await {
                        self.hotspot_failed("start", e).await;
                    }
                    return;
                }
                let (offline, tried_reconnect, tried_radio) = {
                    let mut st = self.st.lock().await;
                    if st.offline_since.is_none() {
                        drop(st);
                        self.event("warn", "Wi-Fi disconnected".into()).await;
                        st = self.st.lock().await;
                        st.offline_since = Some(Instant::now());
                    }
                    (st.offline_since.unwrap().elapsed(), st.tried_reconnect, st.tried_radio)
                };
                if offline >= Duration::from_secs(self.cfg.network.offline_timeout_s) {
                    if let Err(e) = self.hotspot_up(&format!("no Wi-Fi for {} s", offline.as_secs())).await {
                        self.hotspot_failed("start", e).await;
                    }
                } else if offline >= Duration::from_secs(60) && !tried_radio {
                    self.st.lock().await.tried_radio = true;
                    self.audited("info", "wifi.radio_restart", "Wi-Fi still down after 60 s: restarting the radio".into()).await;
                    let _ = nmcli(&["radio", "wifi", "off"], 10).await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let _ = nmcli(&["radio", "wifi", "on"], 10).await;
                    let _ = cmd("iw", &["dev", &iface, "set", "power_save", "off"], 5).await;
                } else if offline >= Duration::from_secs(30) && !tried_reconnect {
                    self.st.lock().await.tried_reconnect = true;
                    self.audited("info", "wifi.reconnect", "Wi-Fi down for 30 s: asking NetworkManager to reconnect".into()).await;
                    let _ = nmcli(&["-w", "20", "device", "connect", &iface], 30).await;
                }
            }
            Mode::Hotspot => {
                let due = {
                    let st = self.st.lock().await;
                    st.last_retry.map(|t| t.elapsed() >= Duration::from_secs(self.cfg.network.hotspot_retry_s)).unwrap_or(true)
                };
                if !due {
                    return;
                }
                self.st.lock().await.last_retry = Some(Instant::now());
                if hotspot_clients(&iface).await > 0 || saved_wifi().await.is_empty() {
                    return;
                }
                self.event("info", "hotspot idle: retrying saved Wi-Fi networks".into()).await;
                self.hotspot_down().await;
                if self.try_saved().await {
                    let d = device_state(&iface).await;
                    self.enter_client_mode(d.wifi_connection).await;
                } else if let Err(e) = self.hotspot_up("saved networks still unreachable").await {
                    self.hotspot_failed("restart", e).await;
                }
            }
        }
    }

    async fn status(&self) -> serde_json::Value {
        let iface = self.iface().to_string();
        self.wifi_cap().await;
        let dev = device_state(&iface).await;
        let (ssid, signal, ip) = active_wifi_info(&iface).await;
        let saved = saved_wifi().await;
        let st = self.st.lock().await;
        let clients = if st.mode == Mode::Hotspot { Some(hotspot_clients(&iface).await) } else { None };
        let cap = st.cap.as_ref().map(|(_, c)| c.clone());
        json!({
            "wifi_present": cap.as_ref().map(|c| c.present),
            "hotspot_available": cap.as_ref().map(|c| c.hotspot_ok()),
            "hotspot_unavailable": cap.as_ref().and_then(|c| c.hotspot_unavailable.clone()),
            "mode": if st.mode == Mode::Hotspot { "hotspot" } else { "client" },
            "connected": dev.wifi_connected,
            "ethernet": dev.ethernet_connected,
            "ethernet_link": dev.ethernet_link,
            "ssid": if dev.wifi_connected { ssid } else { None },
            "signal": if dev.wifi_connected { signal } else { None },
            "ip": ip,
            "offline_secs": st.offline_since.map(|t| t.elapsed().as_secs()),
            "hotspot_ssid": self.hotspot_ssid(),
            "hotspot_clients": clients,
            "connecting": st.connecting,
            "last_error": st.last_error,
            "networks": st.networks,
            "saved": saved,
            "events": st.events,
        })
    }

    async fn connect(self: Arc<Self>, ssid: String, password: Option<String>) {
        let _op = self.op.lock().await;
        self.st.lock().await.connecting = Some(ssid.clone());
        let iface = self.iface().to_string();
        let was_hotspot = self.st.lock().await.mode == Mode::Hotspot;
        if was_hotspot {
            self.hotspot_down().await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        self.event("info", format!("connecting to Wi-Fi '{ssid}'")).await;
        let mut args = vec!["-w", "45", "device", "wifi", "connect", ssid.as_str()];
        if let Some(p) = password.as_deref().filter(|p| !p.is_empty()) {
            args.extend(["password", p]);
        }
        args.extend(["ifname", iface.as_str()]);
        let res = nmcli(&args, 60).await;
        self.st.lock().await.connecting = None;
        match res {
            Ok(_) if device_state(&iface).await.wifi_connected => {
                self.st.lock().await.last_error = None;
                self.enter_client_mode(Some(ssid)).await;
            }
            other => {
                let err = match other {
                    Err(e) => e.to_string(),
                    Ok(_) => "not connected after joining".into(),
                };
                // Don't leave a broken profile behind (it would be retried forever).
                let _ = delete_wifi_profile(&ssid).await;
                self.st.lock().await.last_error = Some(format!("could not join '{ssid}': {err}"));
                self.event("warn", format!("could not join Wi-Fi '{ssid}': {err}")).await;
                let dev = device_state(&iface).await;
                if !dev.wifi_connected
                    && !dev.ethernet_connected
                    && !self.try_saved().await
                    && let Err(e) = self.hotspot_up("joining the chosen network failed").await
                {
                    self.hotspot_failed("restart", e).await;
                }
            }
        }
    }

    async fn handle(self: Arc<Self>, req: NetdRequest) -> NetdResponse {
        match req {
            NetdRequest::Status => NetdResponse::ok(self.status().await),
            NetdRequest::Scan => {
                let _op = self.op.lock().await;
                let iface = self.iface().to_string();
                let in_hotspot = self.st.lock().await.mode == Mode::Hotspot;
                if in_hotspot {
                    self.hotspot_down().await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                let saved = saved_wifi().await;
                let res = scan(&iface, &saved).await;
                if in_hotspot && let Err(e) = self.hotspot_up("rescan finished").await {
                    return NetdResponse::err(format!("hotspot restart failed: {e}"));
                }
                match res {
                    Ok(n) => {
                        self.st.lock().await.networks = n.clone();
                        NetdResponse::ok(json!({ "networks": n }))
                    }
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::Connect { ssid, password } => {
                if ssid.is_empty() || ssid.len() > 32 {
                    return NetdResponse::err("invalid SSID");
                }
                if let Some(p) = &password
                    && !p.is_empty()
                    && !(8..=63).contains(&p.len())
                {
                    return NetdResponse::err("Wi-Fi passwords are 8–63 characters");
                }
                let me = self.clone();
                tokio::spawn(me.connect(ssid, password));
                NetdResponse::ok(json!({"started": true}))
            }
            NetdRequest::Forget { ssid } => match delete_wifi_profile(&ssid).await {
                Ok(_) => {
                    self.event("info", format!("forgot Wi-Fi '{ssid}'")).await;
                    NetdResponse::ok(json!({}))
                }
                Err(e) => NetdResponse::err(e),
            },
            NetdRequest::SetHotspot { password, ssid } => {
                if let Some(p) = &password {
                    if !(8..=63).contains(&p.len()) {
                        return NetdResponse::err("hotspot password must be 8–63 characters");
                    }
                    if let Err(e) = write_secret(&self.cfg.network.hotspot_password_file, p) {
                        return NetdResponse::err(e);
                    }
                }
                if let Some(s) = &ssid {
                    if s.is_empty() || s.len() > 32 {
                        return NetdResponse::err("invalid hotspot SSID");
                    }
                    if let Err(e) = write_secret("/etc/tapkvm/hotspot.ssid", s) {
                        return NetdResponse::err(e);
                    }
                }
                self.event("info", "hotspot settings changed".into()).await;
                if self.st.lock().await.mode == Mode::Hotspot {
                    let _op = self.op.lock().await;
                    if let Err(e) = self.hotspot_up("settings changed").await {
                        return NetdResponse::err(e);
                    }
                }
                NetdResponse::ok(json!({}))
            }
            NetdRequest::StartHotspot => {
                let _op = self.op.lock().await;
                match self.hotspot_up("started by admin").await {
                    Ok(_) => NetdResponse::ok(json!({})),
                    Err(e) => NetdResponse::err(e.to_string().trim_start_matches(NO_HOTSPOT)),
                }
            }
            NetdRequest::StopHotspot => {
                let _op = self.op.lock().await;
                self.hotspot_down().await;
                if self.try_saved().await {
                    let d = device_state(self.iface()).await;
                    self.enter_client_mode(d.wifi_connection).await;
                    NetdResponse::ok(json!({}))
                } else {
                    let _ = self.hotspot_up("saved networks unreachable").await;
                    NetdResponse::err("no saved network reachable; hotspot restarted")
                }
            }
            NetdRequest::ReloadCaptureModules => match reload_capture_modules().await {
                Ok(list) => {
                    self.event("warn", format!("reloaded capture kernel modules: {list}")).await;
                    NetdResponse::ok(json!({ "modules": list }))
                }
                Err(e) => {
                    self.event("error", format!("capture module reload failed: {e}")).await;
                    NetdResponse::err(e)
                }
            },
            NetdRequest::Reboot => {
                self.event("warn", "reboot requested by admin".into()).await;
                tokio::spawn(async {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    let _ = cmd("systemctl", &["reboot"], 10).await;
                });
                NetdResponse::ok(json!({}))
            }
            NetdRequest::RestartServer => {
                tokio::spawn(async {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let _ = cmd("systemctl", &["restart", "tapkvm-server"], 30).await;
                });
                NetdResponse::ok(json!({}))
            }
            // ---- privileged admin operations (netd_admin.rs)
            NetdRequest::LinuxUsers => admin::respond(admin::linux_users().await),
            NetdRequest::ShareSave { share, password } => {
                let r = crate::netd_shares::save(&share, password.as_deref()).await;
                if r.is_ok() {
                    self.event("info", format!("network share '{}' mounted at {}", share.name, share.mount_point())).await;
                }
                admin::respond(r)
            }
            NetdRequest::ShareRemove { name } => {
                let r = crate::netd_shares::remove(&name).await;
                if r.is_ok() {
                    self.event("info", format!("network share '{name}' removed")).await;
                }
                admin::respond(r)
            }
            NetdRequest::ShareStatus { names } => admin::respond(crate::netd_shares::status(&names).await),
            NetdRequest::ComplianceProbe => {
                let mut r = crate::netd_compliance::probe().await;
                if let Ok(v) = &mut r {
                    v["hotspot_default_password"] = json!(self.hotspot_password() == "pi-jaCk3r");
                }
                admin::respond(r)
            }
            NetdRequest::ComplianceFix { id } => {
                let r = match id.as_str() {
                    // Package installs can outlast a request: run them in the background.
                    "lynis_install" => crate::netd_compliance::in_background("lynis_install", crate::netd_compliance::install_lynis()),
                    "lynis_scan" => crate::netd_compliance::start_lynis().await,
                    "updates_on" => {
                        crate::netd_compliance::in_background("updates_on", crate::netd_compliance::enable_unattended_upgrades())
                    }
                    "wifi_unblock" => crate::netd_compliance::unblock_wifi().await,
                    other => Err(anyhow::anyhow!("unknown fix '{other}'")),
                };
                if r.is_ok() {
                    self.event("info", format!("compliance fix applied: {id}")).await;
                }
                admin::respond(r)
            }
            NetdRequest::SetSudoNopasswd { name, on } => {
                let r = crate::netd_compliance::set_sudo_nopasswd(&name, on).await;
                if r.is_ok() {
                    self.event("info", format!("passwordless sudo {} for {name}", if on { "on" } else { "off" })).await;
                }
                admin::respond(r)
            }
            NetdRequest::CreateLinuxUser { name, password, sudo } => {
                admin::respond(admin::create_linux_user(&name, password.as_deref(), sudo).await)
            }
            NetdRequest::DeleteLinuxUser { name, remove_home } => admin::respond(admin::delete_linux_user(&name, remove_home).await),
            NetdRequest::SetLinuxPassword { name, password } => admin::respond(admin::set_linux_password(&name, &password).await),
            NetdRequest::SshKeys { user } => admin::respond(admin::ssh_keys(&user)),
            NetdRequest::AddSshKey { user, key } => admin::respond(admin::add_ssh_key(&user, &key)),
            NetdRequest::RemoveSshKey { user, fingerprint } => admin::respond(admin::remove_ssh_key(&user, &fingerprint)),
            NetdRequest::SshKeygen { user, comment, authorize, key_type, passphrase } => {
                admin::respond(admin::ssh_keygen(&user, &comment, authorize, &key_type, &passphrase).await)
            }
            NetdRequest::SetSshSettings { password_auth, root_login } => {
                admin::respond(admin::set_ssh_settings(password_auth, root_login.as_deref()).await)
            }
            NetdRequest::SetClock { unix_ms, source } => {
                let r = crate::netd_time::set_clock(unix_ms, &source).await;
                if let Ok(v) = &r {
                    self.event(
                        "warn",
                        format!("system clock corrected by {:+.1} s (source: {source})", v["delta_ms"].as_f64().unwrap_or(0.0) / 1000.0),
                    )
                    .await;
                }
                admin::respond(r)
            }
            NetdRequest::ModuleSet { name, load, persist } => {
                use crate::modules as m;
                if !m::valid_name(&name) {
                    return NetdResponse::err("not a valid module name");
                }
                if !load && m::protected(&name) {
                    return NetdResponse::err(format!("{name} is needed by TapKVM and can't be unloaded from here"));
                }
                let r = async {
                    if load {
                        cmd("modprobe", &["--", &name], 60).await?;
                    } else {
                        cmd("modprobe", &["-r", "--", &name], 60).await?;
                    }
                    if persist {
                        std::fs::create_dir_all("/etc/modules-load.d")?;
                        let tmp = format!("{}.tmp", m::PERSIST_FILE);
                        std::fs::write(&tmp, m::persist_text(&m::persisted(), &name, load))?;
                        std::fs::rename(&tmp, m::PERSIST_FILE)?;
                    }
                    anyhow::Ok(())
                }
                .await;
                match r {
                    Ok(()) => NetdResponse::ok(json!({ "name": name, "loaded": load })),
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::PackageUpdates => {
                let pm = crate::modules::package_manager();
                let out = match pm {
                    "apt" => cmd("apt", &["list", "--upgradable"], 120).await,
                    // check-update exits 100 when there are updates: read stdout either way.
                    "dnf" => cmd("sh", &["-c", "dnf -q check-update --cacheonly; true"], 120).await,
                    "pacman" => cmd("sh", &["-c", "pacman -Qu; true"], 120).await,
                    _ => Ok(String::new()),
                };
                match out {
                    Ok(o) => {
                        let list: Vec<_> =
                            crate::modules::parse_updates(pm, &o).into_iter().map(|(n, v)| json!({ "name": n, "version": v })).collect();
                        NetdResponse::ok(json!({ "pm": pm, "updates": list }))
                    }
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::SetJournal { on_sd, sync_minutes, max_mb } => {
                let text = crate::storage::journal_dropin(on_sd, sync_minutes, max_mb);
                let r = async {
                    std::fs::create_dir_all("/etc/systemd/journald.conf.d")?;
                    let tmp = format!("{}.tmp", crate::storage::JOURNAL_DROPIN);
                    std::fs::write(&tmp, &text)?;
                    std::fs::rename(&tmp, crate::storage::JOURNAL_DROPIN)?;
                    cmd("systemctl", &["restart", "systemd-journald"], 30).await?;
                    // Move what's in RAM to the card now (no-op when volatile).
                    if on_sd {
                        let _ = cmd("journalctl", &["--flush"], 30).await;
                    }
                    anyhow::Ok(())
                }
                .await;
                match r {
                    Ok(()) => {
                        self.event("info", format!("system log: {}", if on_sd { "kept on the SD card" } else { "kept in RAM" })).await;
                        NetdResponse::ok(json!({ "on_sd": on_sd }))
                    }
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::NtpRefresh { extra, sync } => {
                let extra: Vec<String> = extra.into_iter().filter(|s| crate::netd_time::valid_server(s)).take(10).collect();
                *self.ntp_extra.lock().await = extra.clone();
                admin::respond(crate::netd_time::refresh_ntp(self.iface(), &extra, sync).await)
            }
            NetdRequest::HidGadget { enable, mouse, speed, bus_powered, max_ma } => match crate::kvm::MouseMode::parse(&mouse) {
                None => NetdResponse::err("mouse must be absolute or relative"),
                Some(m) => {
                    let r = crate::netd_kvm::apply(enable, m, crate::netd_kvm::UsbOpts { speed, bus_powered, max_ma }).await;
                    match &r {
                        Ok(_) => {
                            self.event(
                                "info",
                                format!(
                                    "USB keyboard/mouse gadget {}",
                                    if enable { format!("ready ({mouse} mouse)") } else { "removed".into() }
                                ),
                            )
                            .await
                        }
                        Err(e) => self.event("warn", format!("USB keyboard/mouse gadget: {e:#}")).await,
                    }
                    admin::respond(r)
                }
            },
            NetdRequest::BackupToDir { db_snapshot, dir, keep } => admin::respond(admin::backup_to_dir(&db_snapshot, &dir, keep).await),
            NetdRequest::ListDir { path } => admin::respond(admin::list_dir(&path)),
            NetdRequest::Mkdir { path } => admin::respond(admin::mkdir(&path)),
            NetdRequest::Rename { from, to } => admin::respond(admin::rename(&from, &to)),
            NetdRequest::Delete { path, recursive } => admin::respond(admin::delete(&path, recursive)),
            NetdRequest::Download { .. }
            | NetdRequest::Terminal { .. }
            | NetdRequest::Upload { .. }
            | NetdRequest::Backup { .. }
            | NetdRequest::Restore { .. }
            | NetdRequest::Diagnostics { .. }
            | NetdRequest::Update { .. } => NetdResponse::err("streaming request on the wrong path"),
        }
    }
}

fn write_secret(path: &str, value: &str) -> anyhow::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    o.mode(0o600);
    let mut f = o.open(path)?;
    f.write_all(value.as_bytes())?;
    f.write_all(b"\n")?;
    Ok(())
}

/// The kernel module behind a network interface (`/sys/class/net/<iface>/device/driver/module`),
/// or the board profile's when the interface is gone. `None` = unknown: don't guess.
fn wifi_driver(iface: &str, from_board: &str) -> Option<String> {
    wifi_driver_in("/sys/class/net", iface, from_board)
}

fn wifi_driver_in(root: &str, iface: &str, from_board: &str) -> Option<String> {
    let live = std::fs::read_link(format!("{root}/{iface}/device/driver/module"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    live.or_else(|| (!from_board.is_empty()).then(|| from_board.to_string())).filter(|m| crate::modules::valid_name(m))
}

/// Remove and re-insert the capture drivers of this board (receiver, then bridge;
/// `capture.modules` in its boards/ profile).
async fn reload_capture_modules() -> anyhow::Result<String> {
    let loaded = std::fs::read_to_string("/proc/modules").unwrap_or_default();
    let candidates = &crate::board::current().capture.modules;
    let present: Vec<&str> =
        candidates.iter().map(String::as_str).filter(|m| loaded.lines().any(|l| l.starts_with(&format!("{m} ")))).collect();
    anyhow::ensure!(!present.is_empty(), "no capture modules loaded");
    for m in &present {
        let _ = cmd("modprobe", &["-r", m], 20).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    for m in present.iter().rev() {
        cmd("modprobe", &[m], 20).await?;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    Ok(present.join(", "))
}

/// Give a device node to group `tapkvm` (mode 0660) so the unprivileged server can use it.
#[cfg(unix)]
pub(crate) fn give_to_tapkvm(path: &str) {
    chown_group(path, "tapkvm");
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660));
}
#[cfg(not(unix))]
pub(crate) fn give_to_tapkvm(_path: &str) {}

#[cfg(unix)]
fn chown_group(path: &str, group: &str) {
    let gid = std::fs::read_to_string("/etc/group").ok().and_then(|g| {
        g.lines().find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() > 2 && f[0] == group).then(|| f[2].parse::<u32>().ok()).flatten()
        })
    });
    if let Some(gid) = gid {
        let c = std::ffi::CString::new(path).unwrap();
        // SAFETY: valid C string; uid -1 keeps owner.
        unsafe {
            libc::chown(c.as_ptr(), u32::MAX, gid);
        }
    }
}

#[cfg(unix)]
pub async fn run(cfg: Config) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let path = cfg.network.netd_socket.clone();
    anyhow::ensure!(!path.is_empty(), "network.netd_socket is empty");
    if let Some(dir) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660))?;
    chown_group(&path, "tapkvm");

    let iface = cfg.network.wifi_iface.clone();
    let _ = cmd("iw", &["dev", &iface, "set", "power_save", "off"], 5).await;

    let netd = Arc::new(Netd::new(cfg));
    // A stale hotspot from before a restart: take it down and start in client mode.
    if netd.cfg.network.manage_wifi {
        let _ = nmcli(&["connection", "down", "id", HOTSPOT_CON], 15).await;
    }
    netd.event("info", format!("tapkvm-netd started (interface {iface})")).await;

    let wd = netd.clone();
    let manage = wd.cfg.network.manage_wifi;
    if !manage {
        netd.event("info", "Wi-Fi management disabled (network.manage_wifi = false)".into()).await;
    }
    tokio::spawn(async move {
        if !manage {
            return;
        }
        // Give NetworkManager time to auto-connect at boot.
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            wd.watchdog_tick().await;
            wd.repair_tick().await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    // NTP servers from the local network (D40): at start and every 5 minutes;
    // the timesyncd drop-in is only rewritten when the list changes.
    if netd.cfg.network.manage_wifi {
        let n = netd.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            loop {
                let extra = n.ntp_extra.lock().await.clone();
                if let Err(e) = crate::netd_time::refresh_ntp(n.iface(), &extra, false).await {
                    warn!("NTP server refresh failed: {e:#}");
                }
                tokio::time::sleep(Duration::from_secs(300)).await;
            }
        });
    }
    info!("listening on {path}");
    // systemd (G1): ready now; watchdog pings prove the runtime still schedules
    // tasks. Wi-Fi operations can legitimately hold locks for tens of seconds,
    // so netd's liveness test is deliberately just "the executor runs".
    crate::sdnotify::notify("READY=1");
    if let Some(every) = crate::sdnotify::watchdog_interval() {
        tokio::spawn(async move {
            loop {
                crate::sdnotify::notify("WATCHDOG=1");
                tokio::time::sleep(every).await;
            }
        });
    }
    loop {
        let (sock, _) = listener.accept().await?;
        let n = netd.clone();
        tokio::spawn(async move {
            let (r, mut w) = sock.into_split();
            let mut br = BufReader::new(r);
            let mut line = String::new();
            if br.read_line(&mut line).await.is_err() {
                return;
            }
            let req = match serde_json::from_str::<NetdRequest>(&line) {
                Ok(req) => req,
                Err(e) => {
                    let mut out = serde_json::to_string(&NetdResponse::err(format!("bad request: {e}"))).unwrap_or_default();
                    out.push('\n');
                    let _ = w.write_all(out.as_bytes()).await;
                    return;
                }
            };
            // Streaming downloads write their own header + body.
            let resp = match req {
                // Web terminal (D66): the connection becomes the terminal.
                NetdRequest::Terminal { user, cols, rows } => {
                    let Ok(sock) = br.into_inner().reunite(w) else { return };
                    let Ok(sock) = sock.into_std() else { return };
                    let _ = sock.set_nonblocking(false);
                    // The helper keeps its own record (actor "system"), next
                    // to the server's `terminal.open`: a shell that the server
                    // did not log would still show up in the audit trail.
                    n.audited("warn", "terminal.shell", format!("root helper started a shell as {user}")).await;
                    match tokio::task::spawn_blocking(move || crate::netd_term::run(&user, cols, rows, sock)).await {
                        Ok(Err(e)) => warn!("web terminal: {e:#}"),
                        _ => info!("web terminal closed"),
                    }
                    return;
                }
                NetdRequest::Download { path } => {
                    let _ = admin::download(&path, &mut w).await;
                    return;
                }
                NetdRequest::Backup { db_snapshot } => {
                    let _ = admin::backup(&db_snapshot, &mut w).await;
                    return;
                }
                NetdRequest::Diagnostics { extra } => {
                    let _ = admin::diagnostics(extra.as_deref(), &mut w).await;
                    return;
                }
                NetdRequest::Upload { path, size, overwrite } => admin::respond(admin::upload(&mut br, &path, size, overwrite).await),
                NetdRequest::Restore { size } => admin::respond(admin::restore(&mut br, size).await),
                NetdRequest::Update { size } => admin::respond(admin::update(&mut br, size).await),
                other => n.handle(other).await,
            };
            let mut out = serde_json::to_string(&resp).unwrap_or_default();
            out.push('\n');
            let _ = w.write_all(out.as_bytes()).await;
        });
    }
}

#[cfg(not(unix))]
pub async fn run(_cfg: Config) -> anyhow::Result<()> {
    anyhow::bail!("netd is only supported on Linux")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terse_split_handles_escapes() {
        assert_eq!(split_terse("My\\:Net:80:WPA2"), vec!["My:Net", "80", "WPA2"]);
        assert_eq!(split_terse("a\\\\b::c"), vec!["a\\b", "", "c"]);
        assert_eq!(split_terse("wlan0:wifi:connected:Home"), vec!["wlan0", "wifi", "connected", "Home"]);
    }

    #[test]
    fn ethernet_without_gateway_is_not_an_uplink() {
        assert!(has_gateway("192.168.1.1\n\n"));
        assert!(has_gateway("\nfe80::1\n"));
        assert!(!has_gateway("\n\n"), "direct cable to a DVR: static IP, no gateway");
        assert!(!has_gateway("--\n--\n"));
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn only_wifi_profiles_are_matched_by_name() {
        let listing = "1111:Wired connection 1:802-3-ethernet\n2222:Home:802-11-wireless\n3333:tapkvm-hotspot:802-11-wireless\n4444:Café\\: 5G:802-11-wireless\n";
        assert_eq!(wifi_profile_uuid(listing, "Home").as_deref(), Some("2222"));
        assert_eq!(wifi_profile_uuid(listing, "Wired connection 1"), None, "wired profile is never deleted");
        assert_eq!(wifi_profile_uuid(listing, "tapkvm-hotspot"), None, "the setup hotspot is never deleted");
        assert_eq!(wifi_profile_uuid(listing, "Café: 5G").as_deref(), Some("4444"), "escaped ':' in names");
    }
}

/// What the helper refuses before it runs anything. These paths never start a
/// command, so they are safe to run in a test (and without root).
#[cfg(all(test, unix))]
mod refusal_tests {
    use super::*;

    fn helper() -> Arc<Netd> {
        Arc::new(Netd::new(Config::default()))
    }

    async fn refused(req: NetdRequest) -> String {
        let r = helper().handle(req).await;
        assert!(!r.ok, "must be refused");
        r.error.unwrap_or_default()
    }

    #[tokio::test]
    async fn wifi_names_and_passwords_are_checked_first() {
        assert!(refused(NetdRequest::Connect { ssid: String::new(), password: None }).await.contains("SSID"));
        assert!(refused(NetdRequest::Connect { ssid: "x".repeat(33), password: None }).await.contains("SSID"));
        assert!(refused(NetdRequest::Connect { ssid: "Home".into(), password: Some("short".into()) }).await.contains("8–63"));
        assert!(refused(NetdRequest::Connect { ssid: "Home".into(), password: Some("p".repeat(64)) }).await.contains("8–63"));
        assert!(refused(NetdRequest::SetHotspot { password: Some("1234567".into()), ssid: None }).await.contains("8–63"));
        assert!(refused(NetdRequest::SetHotspot { password: None, ssid: Some(String::new()) }).await.contains("SSID"));
        assert!(refused(NetdRequest::SetHotspot { password: None, ssid: Some("s".repeat(33)) }).await.contains("SSID"));
    }

    #[tokio::test]
    async fn kernel_module_rules_hold_in_the_helper_too() {
        // The API checks these as well; the helper must not rely on that.
        for bad in ["", "-r", "--remove", "a b", "x;reboot", "../m"] {
            let e = refused(NetdRequest::ModuleSet { name: bad.into(), load: true, persist: false }).await;
            assert!(e.contains("not a valid module name"), "{bad:?}: {e}");
        }
        for needed in ["tc358743", "brcmfmac", "dwc2", "bcm2835-codec", "usb_f_hid"] {
            let e = refused(NetdRequest::ModuleSet { name: needed.into(), load: false, persist: false }).await;
            assert!(e.contains("needed by TapKVM"), "{needed}: {e}");
        }
    }

    #[tokio::test]
    async fn gadget_needs_a_known_mouse_type() {
        let req: NetdRequest = serde_json::from_value(json!({ "cmd": "hid_gadget", "enable": true, "mouse": "trackball" })).unwrap();
        assert!(refused(req).await.contains("absolute or relative"));
    }

    #[tokio::test]
    async fn streaming_requests_are_not_served_as_plain_ones() {
        let e = refused(NetdRequest::Terminal { user: "root".into(), cols: 80, rows: 24 }).await;
        assert!(e.contains("wrong path"), "{e}");
        let e = refused(NetdRequest::Download { path: "/etc/shadow".into() }).await;
        assert!(e.contains("wrong path"), "{e}");
    }

    /// D61: what the helper does by itself is marked for the audit trail, and
    /// its event list stays bounded (it lives in RAM for as long as the box runs).
    #[tokio::test]
    async fn automatic_actions_are_marked_for_the_audit_trail() {
        let n = helper();
        n.event("info", "plain event".into()).await;
        n.audited("warn", "wifi.reconnect", "asked NetworkManager to reconnect".into()).await;
        {
            let st = n.st.lock().await;
            assert_eq!(st.events.len(), 2);
            assert!(st.events[0].get("audit").is_none());
            assert_eq!(st.events[1]["audit"], "wifi.reconnect");
            assert!(st.events[1]["seq"].as_u64() > st.events[0]["seq"].as_u64(), "sequence numbers grow");
        }
        for i in 0..150 {
            n.event("info", format!("e{i}")).await;
        }
        let st = n.st.lock().await;
        assert_eq!(st.events.len(), 100, "bounded");
        assert_eq!(st.events.back().unwrap()["message"], "e149");
    }
}

#[cfg(all(test, unix))]
mod driver_tests {
    use super::*;

    /// The Wi-Fi self-repair reloads the module the kernel names for the
    /// interface; the board profile is the fallback; nothing is guessed.
    #[test]
    fn wifi_driver_comes_from_the_kernel_then_the_board() {
        let d = std::env::temp_dir().join(format!("tapkvm-wifi-driver-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("wlan0/device/driver")).unwrap();
        std::fs::create_dir_all(d.join("modules/rtw88_8821cu")).unwrap();
        std::os::unix::fs::symlink(d.join("modules/rtw88_8821cu"), d.join("wlan0/device/driver/module")).unwrap();
        let root = d.to_str().unwrap();
        assert_eq!(wifi_driver_in(root, "wlan0", "brcmfmac").as_deref(), Some("rtw88_8821cu"), "a USB Wi-Fi stick on a Pi");
        assert_eq!(wifi_driver_in(root, "wlan9", "brcmfmac").as_deref(), Some("brcmfmac"), "chip vanished: the board knows");
        assert_eq!(wifi_driver_in(root, "wlan9", ""), None, "unknown board, no interface: don't guess");
        assert_eq!(wifi_driver_in(root, "wlan9", "-r"), None, "never an option");
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[cfg(all(test, unix))]
mod hotspot_cap_tests {
    use super::*;

    /// A machine without Wi-Fi: the admin's request is refused with the reason,
    /// and the automatic fallback says so once instead of failing every tick.
    #[tokio::test]
    async fn no_wifi_means_no_hotspot_and_no_error_spam() {
        let mut cfg = Config::default();
        cfg.network.wifi_iface = "tapkvm-no-such-wifi0".into();
        let n = Arc::new(Netd::new(cfg));
        let cap = n.wifi_cap().await;
        assert!(!cap.present && !cap.hotspot_ok());
        let r = n.clone().handle(NetdRequest::StartHotspot).await;
        assert!(!r.ok);
        let e = r.error.unwrap();
        assert!(e.starts_with("this device has no Wi-Fi interface (tapkvm-no-such-wifi0)"), "{e}");
        for _ in 0..3 {
            let e = n.hotspot_up("no Wi-Fi for 120 s").await.unwrap_err();
            n.hotspot_failed("start", e).await;
        }
        let st = n.st.lock().await;
        assert_eq!(st.events.len(), 1, "said once: {:?}", st.events);
        assert_eq!(st.events[0]["level"], "warn");
        assert!(st.events[0]["message"].as_str().unwrap().starts_with("setup hotspot not available"));
        assert_ne!(st.mode, Mode::Hotspot);
        drop(st);
        let s = n.status().await;
        assert_eq!(s["wifi_present"], false);
        assert_eq!(s["hotspot_available"], false);
    }
}
