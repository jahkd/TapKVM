//! `tapkvm-server netd`: the small root helper (DECISIONS.md D9, D10, D11).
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

// One file per area (ROADMAP 3.8): `nm` talks to NetworkManager, `wifi` is the
// hotspot/client state machine, `handle` answers the server's requests.
/// A WPA password's length in bytes, for joining Wi-Fi and for the setup
/// hotspot (the page checks the same, pure.js HOTSPOT_PASS).
pub const HOTSPOT_PASS_LEN: (usize, usize) = (8, 63);

#[cfg(test)]
mod core_tests;
mod handle;
pub(crate) mod nm;
mod radio;
pub(crate) mod shutdown;
mod wifi;

use nm::*;

pub(super) const HOTSPOT_CON: &str = "tapkvm-hotspot";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Client,
    Hotspot,
}

/// How long `status` answers from what it read before. The server asks every
/// 5 s for the events, and each nmcli run costs a small board much processor time.
const STATUS_FOR: Duration = Duration::from_secs(30);

/// The part of the status that nmcli gives.
#[derive(Clone)]
pub(super) struct Seen {
    at: Instant,
    /// The last event before the reading: every change of network is an event,
    /// so a newer one means that this is old.
    seq: u64,
    dev: DevState,
    ssid: Option<String>,
    signal: Option<u8>,
    ip: Option<String>,
    saved: Vec<String>,
}

pub(super) struct State {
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
    /// What `status` last read with nmcli.
    seen: Option<Seen>,
    first_check: bool,
    /// Wi-Fi capability (present, AP mode), re-probed every few minutes.
    cap: Option<(Instant, crate::wifi_cap::WifiCap)>,
    /// The "no hotspot here" note was logged (once, not every tick).
    cap_noted: bool,
    /// Wi-Fi self-repair state (D61, `netd_repair.rs`).
    repair: crate::netd_repair::Repair,
}

/// Where the helper finds what it reads and writes on the system, and whether
/// it really waits between steps that give the hardware time. Production
/// values in [`Host::system`]; tests point them into a temporary folder.
pub(super) struct Host {
    /// The hotspot name chosen by the admin (`/etc/tapkvm/hotspot.ssid`).
    pub(super) ssid_file: std::path::PathBuf,
    /// NetworkManager's keyfile folder ([`nm::NM_PROFILE_DIR`]).
    pub(super) profile_dir: std::path::PathBuf,
    /// Network interfaces in sysfs (`/sys/class/net`).
    pub(super) net_root: String,
    /// The Wi-Fi self-repair's reboot record (`netd_repair::REBOOT_LOG`).
    pub(super) reboot_log: std::path::PathBuf,
    /// The journald drop-in of the storage settings (`storage::JOURNAL_DROPIN`).
    pub(super) journal_dropin: std::path::PathBuf,
    /// journald's folder on the card (`/var/log/journal`): there, the log is kept on the card.
    pub(super) journal_persistent_dir: std::path::PathBuf,
    /// Loaded kernel modules (`/proc/modules`).
    pub(super) proc_modules: std::path::PathBuf,
    /// Pause between steps (driver reload, radio restart, reboot delay).
    pub(super) wait: bool,
}

impl Host {
    pub(super) fn system() -> Self {
        Host {
            ssid_file: "/etc/tapkvm/hotspot.ssid".into(),
            profile_dir: nm::NM_PROFILE_DIR.into(),
            net_root: "/sys/class/net".into(),
            reboot_log: crate::netd_repair::REBOOT_LOG.into(),
            journal_dropin: crate::storage::JOURNAL_DROPIN.into(),
            journal_persistent_dir: "/var/log/journal".into(),
            proc_modules: "/proc/modules".into(),
            wait: true,
        }
    }
}

pub(super) struct Netd {
    cfg: Config,
    host: Host,
    st: Mutex<State>,
    /// Serialises NetworkManager operations (watchdog vs. API requests).
    op: Mutex<()>,
    /// Admin-configured NTP servers (sent by the server, D40).
    ntp_extra: Mutex<Vec<String>>,
    /// When the journal was last saved for a reboot TapKVM asked for: the
    /// stop that follows doesn't save it again (item 7, `shutdown.rs`).
    saved_for_reboot: std::sync::Mutex<Option<std::time::Instant>>,
}

impl Netd {
    pub(super) fn new(cfg: Config) -> Self {
        Netd {
            cfg,
            host: Host::system(),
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
                seen: None,
                first_check: true,
                cap: None,
                cap_noted: false,
            }),
            op: Mutex::new(()),
            ntp_extra: Mutex::new(Vec::new()),
            saved_for_reboot: std::sync::Mutex::new(None),
        }
    }

    /// Give the hardware or a service time before the next step.
    pub(super) async fn pause(&self, d: Duration) {
        if self.host.wait {
            tokio::time::sleep(d).await;
        }
    }

    /// An event for something done automatically: also goes to the audit
    /// trail as actor "system" (D61: anything done without asking is recorded).
    pub(super) async fn audited(&self, level: &str, action: &str, msg: String) {
        self.event(level, msg.clone()).await;
        if let Some(ev) = self.st.lock().await.events.back_mut() {
            ev["audit"] = action.into();
        }
    }

    /// Why the automatic restart of the device must wait.
    fn reboot_blocked(&self) -> Option<String> {
        crate::netd_packages::restart_blocked(&self.cfg.server.data_dir)
    }

    /// Did the Wi-Fi chip answer on this box before? A box that never had Wi-Fi has nothing to
    /// repair (D242). The mark stays, so that a chip that is dead after a start is repaired too.
    fn wifi_known(&self, chip_ok: bool) -> bool {
        let mark = self.host.reboot_log.with_file_name("netd-wifi-seen");
        if mark.exists() {
            return true;
        }
        if chip_ok {
            if let Some(d) = mark.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(&mark, "");
        }
        chip_ok
    }

    /// Wi-Fi self-repair tick (D61): gateway ping, driver reload, rate-limited reboot.
    pub(super) async fn repair_tick(&self) {
        use crate::netd_repair::{Action, MAX_REBOOTS_PER_DAY, recent_reboots};
        let now = Instant::now();
        if !self.st.lock().await.repair.due(now) {
            return;
        }
        let iface = self.iface().to_string();
        let chip_ok = cmd("iw", &["dev", &iface, "info"], 5).await.is_ok();
        if !self.wifi_known(chip_ok) {
            self.st.lock().await.repair = crate::netd_repair::Repair { last_check: Some(now), ..Default::default() };
            return;
        }
        let link_ok = if self.st.lock().await.mode == Mode::Client && device_state(&iface).await.wifi_connected {
            let routes = cmd("ip", &["-4", "route", "show", "default"], 5).await.unwrap_or_default();
            match crate::netd_time::parse_gateway(&routes) {
                Some(gw) => Some(cmd("ping", &["-c", "1", "-W", "3", "-I", &iface, &gw], 6).await.is_ok()),
                None => None,
            }
        } else {
            None
        };
        let log = std::fs::read_to_string(&self.host.reboot_log).unwrap_or_default();
        let now_s = crate::db::unix_now();
        let recent = recent_reboots(&log, now_s);
        let action = self.st.lock().await.repair.observe(now, link_ok, chip_ok, recent.len());
        match action {
            Action::None => {}
            // The box works without Wi-Fi: a restart only cuts off the people who use it (D242).
            Action::Reboot | Action::RebootRefused if nm::other_network(&iface).await => {
                if !std::mem::replace(&mut self.st.lock().await.repair.reboot_waits, true) {
                    self.event("warn", "Wi-Fi is still broken. The device does not restart, because another network works".into()).await;
                }
            }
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
                let Some(driver) = wifi_driver_in(&self.host.net_root, &iface, &crate::board::current().wifi.driver) else {
                    self.event(
                        "warn",
                        "Wi-Fi driver reload skipped: this board's Wi-Fi driver is not known (set wifi.driver in its boards/ profile)"
                            .into(),
                    )
                    .await;
                    return;
                };
                let _ = cmd("modprobe", &["-r", "--", &driver], 20).await;
                self.pause(Duration::from_secs(2)).await;
                let r = cmd("modprobe", &["--", &driver], 20).await;
                self.pause(Duration::from_secs(5)).await;
                let _ = cmd("iw", &["dev", &iface, "set", "power_save", "off"], 5).await;
                if let Err(e) = r {
                    self.event("error", format!("Wi-Fi driver reload failed: {e}")).await;
                }
            }
            // A restart in the middle of an installation breaks the system (D197).
            Action::Reboot if let Some(why) = self.reboot_blocked() => {
                if !std::mem::replace(&mut self.st.lock().await.repair.reboot_waits, true) {
                    self.event("warn", format!("Wi-Fi is still broken. The restart of the device waits: {why}")).await;
                }
            }
            Action::Reboot => {
                self.audited("error", "system.auto_reboot", format!("Wi-Fi still broken after {} min, driver reload did not help: rebooting ({} of {MAX_REBOOTS_PER_DAY} allowed per day)", crate::netd_repair::REBOOT_AFTER.as_secs() / 60, recent.len() + 1)).await;
                // Give the server a poll (5 s) to copy the audit event, then reboot
                // cleanly: systemd stops tapkvm-server, which saves its database.
                self.pause(Duration::from_secs(12)).await;
                if let Some(why) = self.reboot_blocked() {
                    self.event("warn", format!("the restart of the device waits: {why}")).await;
                    return;
                }
                let mut keep: Vec<String> = recent.iter().map(|t| t.to_string()).collect();
                keep.push(now_s.to_string());
                if let Some(d) = self.host.reboot_log.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(&self.host.reboot_log, keep.join("\n") + "\n");
                self.save_before_reboot("reboot").await;
                let _ = cmd("systemctl", &["reboot"], 30).await;
            }
            Action::RebootRefused => {
                self.audited("error", "system.auto_reboot_refused", format!("Wi-Fi is still broken, but the device already rebooted {MAX_REBOOTS_PER_DAY} times in 24 h. It does not reboot again. Power-cycle the device.")).await;
            }
        }
    }

    pub(super) async fn event(&self, level: &str, msg: String) {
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

    /// Add to a firewall plan what only the helper knows (D84): sshd's port,
    /// and the Wi-Fi interface the setup hotspot runs on.
    pub(super) async fn complete_plan(&self, mut plan: crate::firewall::Plan) -> crate::firewall::Plan {
        plan.ssh_port = match admin::sshd_effective().await {
            Ok(v) => v["port"].as_str().and_then(|p| p.parse().ok()).unwrap_or(22),
            // sshd installed but not answering: keep its usual port open rather than lock SSH out.
            Err(_) if std::path::Path::new("/usr/sbin/sshd").exists() => 22,
            Err(_) => 0,
        };
        if self.cfg.network.manage_wifi {
            plan.hotspot_iface = self.cfg.network.wifi_iface.clone();
            // Read again: a restore can change the port while the helper runs.
            let now = std::env::var_os("TAPKVM_CONFIG").and_then(|p| crate::config::Config::load(std::path::Path::new(&p)).ok());
            plan.portal_port = now.map_or(self.cfg.server.http_port, |c| c.server.http_port);
        }
        plan
    }

    pub(super) fn iface(&self) -> &str {
        &self.cfg.network.wifi_iface
    }

    pub(super) fn hotspot_ssid(&self) -> String {
        if let Ok(s) = std::fs::read_to_string(&self.host.ssid_file) {
            let s = s.trim();
            if !s.is_empty() {
                return s.to_string();
            }
        }
        let mac = std::fs::read_to_string(format!("{}/{}/address", self.host.net_root, self.iface())).unwrap_or_default();
        let suffix: String = mac.trim().replace(':', "").chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        format!("{}-{}", self.cfg.network.hotspot_ssid_prefix, suffix.to_uppercase())
    }

    /// The hotspot's password; none stored yet (or unusable): a random one
    /// is made and stored (0600), never a built-in default (D141).
    pub(super) fn hotspot_password(&self) -> String {
        let path = &self.cfg.network.hotspot_password_file;
        if let Some(p) = std::fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| (8..=63).contains(&s.len())) {
            return p;
        }
        let p = crate::auth::generate_hotspot_password();
        match write_secret(path, &p) {
            Ok(()) => tracing::warn!(
                "no setup hotspot password was stored: a random one was made ({path}). Change it in Settings → Network → Setup hotspot."
            ),
            Err(e) => {
                tracing::error!("no setup hotspot password was stored and {path} cannot be written ({e:#}): this start uses a random one")
            }
        }
        p
    }
}

/// Start of the error when the hotspot can't exist on this hardware.
pub(super) const NO_HOTSPOT: &str = "no hotspot here: ";

fn write_secret(path: &str, value: &str) -> anyhow::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    o.mode(0o600);
    let mut f = o.open(path)?;
    // An existing file keeps its mode on open: narrow it before writing.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    f.write_all(value.as_bytes())?;
    f.write_all(b"\n")?;
    Ok(())
}

/// The kernel module behind a network interface (`<root>/<iface>/device/driver/module`,
/// root = `/sys/class/net`), or the board profile's when the interface is gone.
/// `None` = unknown: don't guess.
fn wifi_driver_in(root: &str, iface: &str, from_board: &str) -> Option<String> {
    let live = std::fs::read_link(format!("{root}/{iface}/device/driver/module"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    live.or_else(|| (!from_board.is_empty()).then(|| from_board.to_string())).filter(|m| crate::modules::valid_name(m))
}

impl Netd {
    /// Remove and re-insert the capture drivers `candidates` (this board's
    /// `capture.modules`: receiver, then bridge) that are loaded now.
    async fn reload_capture_modules(&self, candidates: &[String]) -> anyhow::Result<String> {
        let loaded = std::fs::read_to_string(&self.host.proc_modules).unwrap_or_default();
        let present: Vec<&str> =
            candidates.iter().map(String::as_str).filter(|m| loaded.lines().any(|l| l.starts_with(&format!("{m} ")))).collect();
        anyhow::ensure!(!present.is_empty(), "no capture modules loaded");
        for m in &present {
            let _ = cmd("modprobe", &["-r", m], 20).await;
        }
        self.pause(Duration::from_secs(1)).await;
        for m in present.iter().rev() {
            cmd("modprobe", &[m], 20).await?;
        }
        self.pause(Duration::from_secs(2)).await;
        Ok(present.join(", "))
    }
}

/// Hand a serial keyboard/mouse adapter's port to the server (D72). Only a
/// tty device under /dev, checked again after following by-id/by-path links,
/// so this can't be used to open up a disk or another device.
pub(super) fn serial_grant(port: &str) -> anyhow::Result<serde_json::Value> {
    use crate::kvm::adapter::valid_port;
    anyhow::ensure!(valid_port(port), "not a serial port: {port}");
    let real = std::fs::canonicalize(port).map_err(|e| anyhow::anyhow!("{port}: {e}"))?;
    let real = real.to_string_lossy().into_owned();
    anyhow::ensure!(valid_port(&real), "{port} points at {real}, which is not a serial port");
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        anyhow::ensure!(std::fs::metadata(&real)?.file_type().is_char_device(), "{real} is not a device");
    }
    give_to_tapkvm(&real);
    Ok(serde_json::json!({ "port": real }))
}

/// Give a device node to group `tapkvm` (mode 0660) so the unprivileged server can use it.
#[cfg(unix)]
pub(crate) fn give_to_tapkvm(path: &str) {
    chown_group(path, crate::config::SERVICE_USER);
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660));
}
#[cfg(not(unix))]
pub(crate) fn give_to_tapkvm(_path: &str) {}

#[cfg(unix)]
/// The longest request line the helper reads (the biggest real ones carry a
/// few KB of settings or keys).
const MAX_REQUEST_LINE: u64 = 1024 * 1024;

/// May this peer use the helper? Root, the TapKVM service account, or a process
/// running with its group (the socket is 0660 to that group; this holds even
/// if the socket's mode is changed by hand). Unknown peer: no.
fn peer_allowed(peer: Option<(u32, u32)>, service: Option<(u32, u32)>) -> bool {
    match (peer, service) {
        (Some((0, _)), _) => true,
        (Some((uid, gid)), Some((su, sg))) => uid == su || gid == sg,
        _ => false,
    }
}

fn chown_group(path: &str, group: &str) {
    let gid = std::fs::read_to_string("/etc/group").ok().and_then(|g| {
        g.lines().find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() > 2 && f[0] == group).then(|| f[2].parse::<u32>().ok()).flatten()
        })
    });
    if let Some(gid) = gid {
        let Ok(c) = std::ffi::CString::new(path) else { return };
        // SAFETY: valid C string; uid -1 keeps owner.
        unsafe {
            libc::chown(c.as_ptr(), u32::MAX, gid);
        }
    }
}

#[cfg(unix)]
pub async fn run(cfg: Config) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let path = cfg.network.netd_socket.clone();
    anyhow::ensure!(!path.is_empty(), "network.netd_socket is empty");
    if let Some(dir) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Before the socket and the clean-up below: a second helper, started by hand, would take
    // the socket and leave the service without one when it ends.
    // Only root can open the lock file, so the service account cannot hold the lock.
    let lock = std::path::PathBuf::from(format!("{path}.lock"));
    let lock = {
        use std::os::unix::fs::OpenOptionsExt;
        let open = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&lock);
        open.map_err(|e| anyhow::anyhow!("cannot open {}: {e}", lock.display()))?
    };
    anyhow::ensure!(
        crate::db::lock_within_a_second(&lock).unwrap_or(true),
        "another tapkvm-server netd already runs (tapkvm-netd.service)"
    );
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660))?;
    chown_group(&path, crate::config::SERVICE_USER);

    let iface = cfg.network.wifi_iface.clone();
    let _ = cmd("iw", &["dev", &iface, "set", "power_save", "off"], 5).await;

    // TapKVM's own secrets are out of the file manager's reach (D81).
    admin::seal(admin::Sealed::for_config(&cfg));
    // A fix or Lynis scan cut short by a helper restart must not block the page.
    crate::netd_compliance::clear_stale_markers();
    admin::restore::clear_leftovers(&cfg.server.data_dir);
    // cloudflared answers --version slowly on a Pi Zero W: read it now, not on the first
    // visit of the admin page's remote access card.
    tokio::spawn(crate::netd_tunnel::warm());
    // Wi-Fi is managed through NetworkManager. Where it isn't installed or
    // isn't the one running the network (systemd-networkd, ifupdown, connman
    // on some images), leave the network alone instead of fighting it: no
    // hotspot fallback, no repairs. The wired or already-configured network
    // keeps working, and everything else in TapKVM does too.
    let mut cfg = cfg;
    let nm_problem = if cfg.network.manage_wifi { nm::network_manager_problem().await } else { None };
    if nm_problem.is_some() {
        cfg.network.manage_wifi = false;
    }
    let netd = Arc::new(Netd::new(cfg));
    if let Some(why) = nm_problem {
        netd.event("warn", format!("Wi-Fi setup and the hotspot are off: {why}. The network is left as the system configured it")).await;
    }
    // The firewall that was in force before this start (D84).
    crate::netd_firewall::restore(async |p| netd.complete_plan(p).await).await;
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
    // the timesyncd drop-in is only rewritten when the list changes. Also
    // when TapKVM doesn't manage Wi-Fi: the DHCP and router servers matter
    // on a wired or self-managed network too (item 12).
    {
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
    if crate::selinux::enabled() {
        info!("SELinux is {}: files written for sshd, sudo and NetworkManager get their default labels (D109)", crate::selinux::mode());
    }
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
    // Who may talk to the helper (external audit SEC-1), looked up once: the
    // service account differs per install, so never a fixed number.
    let service = admin::user(crate::config::SERVICE_USER).ok().map(|p| (p.uid, p.gid));
    // Stopped by systemd: save what is only in RAM when the system is going
    // down (D142), then end cleanly.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    loop {
        let (sock, _) = tokio::select! {
            a = listener.accept() => a?,
            _ = term.recv() => {
                netd.on_stop().await;
                return Ok(());
            }
        };
        let peer = sock.peer_cred().ok().map(|c| (c.uid(), c.gid()));
        if !peer_allowed(peer, service) {
            warn!("refused a connection from uid/gid {peer:?}: only root and the TapKVM service account may use the helper");
            continue;
        }
        tokio::spawn(connection(netd.clone(), sock));
    }
}

/// One connection from the server: a request line, then the answer (or the
/// stream: downloads, uploads, the terminal).
#[cfg(unix)]
async fn connection(n: Arc<Netd>, sock: tokio::net::UnixStream) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let (r, mut w) = sock.into_split();
    let mut br = BufReader::new(r);
    let mut line = String::new();
    // One request line, bounded: a peer can't make the helper buffer
    // without limit. Uploads follow the line and are sized separately.
    match (&mut br).take(MAX_REQUEST_LINE).read_line(&mut line).await {
        Ok(_) if line.ends_with('\n') => {}
        _ => {
            let mut out = serde_json::to_string(&NetdResponse::err("request too long or incomplete")).unwrap_or_default();
            out.push('\n');
            let _ = w.write_all(out.as_bytes()).await;
            return;
        }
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
            // D113 (SEC-1): the helper decides from the root-owned
            // policy, read now, not from what the server asks for.
            if let Err(why) = crate::netd_term::verdict(&user) {
                n.audited("warn", "terminal.refused", format!("root helper refused a shell as {user}: {why}")).await;
                let mut out = serde_json::json!({ "ok": false, "error": why }).to_string();
                out.push('\n');
                let _ = w.write_all(out.as_bytes()).await;
                return;
            }
            let Ok(sock) = br.into_inner().reunite(w) else { return };
            let Ok(sock) = sock.into_std() else { return };
            let _ = sock.set_nonblocking(false);
            // The helper keeps its own record (actor "system"), next
            // to the server's `terminal.open`: a shell that the server
            // did not log would still show up in the audit trail.
            n.audited("warn", "terminal.shell", format!("root helper started a shell as {user}")).await;
            let started = std::time::Instant::now();
            let who = user.clone();
            match tokio::task::spawn_blocking(move || crate::netd_term::run(&user, cols, rows, sock)).await {
                Ok(Err(e)) => warn!("web terminal: {e:#}"),
                _ => info!("web terminal closed"),
            }
            n.audited("info", "terminal.closed", format!("shell as {who} ended after {} s", started.elapsed().as_secs())).await;
            return;
        }
        NetdRequest::Download { path } => {
            let _ = admin::download(&path, &mut w).await;
            return;
        }
        NetdRequest::FileView { path, range } => {
            let _ = admin::view(&path, range.as_deref(), &mut w).await;
            return;
        }
        NetdRequest::BackupFetch { dir, name } => {
            let _ = admin::fetch_backup(&dir, &name, &n.cfg.server.data_dir, &mut w).await;
            return;
        }
        NetdRequest::Diagnostics { extra } => {
            let _ = admin::diagnostics(extra.as_deref(), &n.cfg.video.device, &mut w).await;
            return;
        }
        NetdRequest::Upload { path, size, overwrite } => admin::respond(admin::upload(&mut br, &path, size, overwrite).await),
        NetdRequest::Restore { size, passphrase } => {
            admin::respond(admin::restore(&mut br, size, passphrase, &n.cfg.server.data_dir, &n.cfg.network.wifi_iface).await)
        }
        NetdRequest::BackupUpload { size, dir } => admin::respond(admin::upload_backup(&mut br, size, &dir, &n.cfg.server.data_dir).await),
        NetdRequest::UpdateApply { size, db_snapshot, allow_downgrade } => {
            let r = n.update_apply(&mut br, size, &db_snapshot, allow_downgrade).await;
            admin::respond(r)
        }
        other => n.handle(other).await,
    };
    let mut out = serde_json::to_string(&resp).unwrap_or_default();
    out.push('\n');
    let _ = w.write_all(out.as_bytes()).await;
}

#[cfg(not(unix))]
pub async fn run(_cfg: Config) -> anyhow::Result<()> {
    anyhow::bail!("netd is only supported on Linux")
}

#[cfg(test)]
mod tests {

    #[test]
    fn only_root_and_the_service_account_reach_the_helper() {
        let svc = Some((998, 997));
        assert!(peer_allowed(Some((0, 0)), svc), "root");
        assert!(peer_allowed(Some((0, 0)), None), "root, even before the account exists");
        assert!(peer_allowed(Some((998, 997)), svc), "the service account");
        assert!(peer_allowed(Some((1500, 997)), svc), "a process with the service group");
        assert!(!peer_allowed(Some((1000, 1000)), svc), "an ordinary user");
        assert!(!peer_allowed(Some((1000, 1000)), None), "no service account: only root");
        assert!(!peer_allowed(None, svc), "unknown peer");
    }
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
        assert_eq!(wifi_profile_uuids(listing, "Home"), ["2222"]);
        assert!(wifi_profile_uuids(listing, "Wired connection 1").is_empty(), "wired profile is never deleted");
        assert!(wifi_profile_uuids(listing, "tapkvm-hotspot").is_empty(), "the setup hotspot is never deleted");
        assert_eq!(wifi_profile_uuids(listing, "Café: 5G"), ["4444"], "escaped ':' in names");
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
        assert!(refused(NetdRequest::Connect { ssid: String::new(), password: None, hidden: false }).await.contains("SSID"));
        assert!(refused(NetdRequest::Connect { ssid: "x".repeat(33), password: None, hidden: false }).await.contains("SSID"));
        assert!(
            refused(NetdRequest::Connect { ssid: "Home".into(), password: Some("short".into()), hidden: false }).await.contains("8–63")
        );
        assert!(
            refused(NetdRequest::Connect { ssid: "Home".into(), password: Some("p".repeat(64)), hidden: false }).await.contains("8–63")
        );
        assert!(
            refused(NetdRequest::SetHotspot { password: Some("1234567".into()), ssid: None, reset_ssid: false }).await.contains("8–63")
        );
        assert!(refused(NetdRequest::SetHotspot { password: None, ssid: Some(String::new()), reset_ssid: false }).await.contains("SSID"));
        assert!(refused(NetdRequest::SetHotspot { password: None, ssid: Some("s".repeat(33)), reset_ssid: false }).await.contains("SSID"));
    }

    /// A scripted stand-in for the system tools (D142): records every command
    /// and answers from a table of (program and first argument, reply).
    #[derive(Default)]
    pub(crate) struct FakeRunner {
        pub calls: std::sync::Mutex<Vec<String>>,
        pub replies: Vec<(&'static str, Result<&'static str, &'static str>)>,
    }

    impl nm::CommandRunner for FakeRunner {
        fn run<'a>(&'a self, prog: &'a str, args: &'a [&'a str], _t: u64) -> futures_util::future::BoxFuture<'a, anyhow::Result<String>> {
            let line = format!("{prog} {}", args.join(" "));
            self.calls.lock().unwrap().push(line.clone());
            let r = self.replies.iter().find(|(k, _)| line.starts_with(k)).map(|(_, r)| *r).unwrap_or(Err("not scripted"));
            Box::pin(async move { r.map(str::to_string).map_err(|e| anyhow::anyhow!("{e}")) })
        }
    }

    /// D142: argument checks come before any check of the machine, so the
    /// answers are the same with or without NetworkManager (they failed on
    /// hosts without it), and nothing runs for a refused request.
    #[tokio::test]
    async fn bad_wifi_arguments_never_reach_a_tool() {
        let fake = Arc::new(FakeRunner::default());
        let f = fake.clone();
        nm::with_runner(fake, async {
            assert!(refused(NetdRequest::Connect { ssid: String::new(), password: None, hidden: false }).await.contains("SSID"));
            assert!(
                refused(NetdRequest::Connect { ssid: "Home".into(), password: Some("short".into()), hidden: false }).await.contains("8–63")
            );
            assert!(
                refused(NetdRequest::SetHotspot { password: Some("1234567".into()), ssid: None, reset_ssid: false }).await.contains("8–63")
            );
        })
        .await;
        assert!(f.calls.lock().unwrap().is_empty(), "{:?}", f.calls.lock().unwrap());
    }

    /// The seam: a saved network is forgotten by its UUID, never by name.
    #[tokio::test]
    async fn forgetting_a_network_deletes_it_by_uuid() {
        let fake = Arc::new(FakeRunner {
            replies: vec![
                ("nmcli -t -f UUID,NAME,TYPE connection show", Ok("u-wired:Home:802-3-ethernet\nu-wifi:Home:802-11-wireless\n")),
                ("nmcli connection delete uuid u-wifi", Ok("")),
            ],
            ..Default::default()
        });
        let f = fake.clone();
        nm::with_runner(fake, async { nm::delete_wifi_profile("Home").await.unwrap() }).await;
        let calls = f.calls.lock().unwrap().clone();
        assert!(calls.iter().any(|c| c == "nmcli connection delete uuid u-wifi"), "{calls:?}");
        assert!(!calls.iter().any(|c| c.contains("u-wired")), "the wired profile of the same name is untouched");
        let fake = Arc::new(FakeRunner { replies: vec![("nmcli -t", Ok(""))], ..Default::default() });
        let e = nm::with_runner(fake, async { nm::delete_wifi_profile("Gone").await.unwrap_err().to_string() }).await;
        assert!(e.contains("no saved Wi-Fi network called 'Gone'"), "{e}");
    }

    /// Two profiles can have one name: all go. One that stays is an error,
    /// and the others are still deleted.
    #[tokio::test]
    async fn forgetting_a_network_deletes_every_profile_of_that_name() {
        let listing = "u-1:Home:802-11-wireless\nu-wired:Home:802-3-ethernet\nu-2:Home:802-11-wireless\nu-3:Other:802-11-wireless\n";
        let run = |first: Result<&'static str, &'static str>| async move {
            let fake = Arc::new(FakeRunner {
                replies: vec![
                    ("nmcli -t -f UUID,NAME,TYPE connection show", Ok(listing)),
                    ("nmcli connection delete uuid u-1", first),
                    ("nmcli connection delete uuid u-2", Ok("")),
                ],
                ..Default::default()
            });
            let f = fake.clone();
            let r = nm::with_runner(fake, nm::delete_wifi_profile("Home")).await;
            let deleted: Vec<String> = f.calls.lock().unwrap().iter().filter(|c| c.contains("delete")).cloned().collect();
            (r.map_err(|e| e.to_string()), deleted)
        };
        let both = ["nmcli connection delete uuid u-1", "nmcli connection delete uuid u-2"];
        assert_eq!(run(Ok("")).await, (Ok(()), both.map(String::from).to_vec()));
        let (r, deleted) = run(Err("Error: not authorized")).await;
        assert!(r.unwrap_err().contains("not authorized"));
        assert_eq!(deleted, both);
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

    /// The helper is root: it only ever hands over serial ports.
    #[tokio::test]
    async fn only_serial_ports_are_handed_to_the_server() {
        for p in ["/dev/sda", "/dev/mem", "/dev/hidg0", "/etc/shadow", "/dev/serial/by-id/../../sda", ""] {
            assert!(refused(NetdRequest::SerialGrant { port: p.into() }).await.contains("not a serial port"), "{p}");
        }
        assert!(refused(NetdRequest::SerialGrant { port: "/dev/ttyUSB250".into() }).await.contains("ttyUSB250"), "a missing port is named");
        // A real character device that is not a serial port, reached through an allowed-looking name.
        let dir = crate::testtmp::dir("grant");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(serial_grant(dir.join("ttyUSB0").to_str().unwrap()).is_err(), "outside /dev");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Bad arguments for the helper's root jobs, one table: each is refused
    /// by its own check before any command runs (the error names the rule,
    /// not a failed command). Names that reach useradd, ssh-keygen, an ioctl,
    /// a file path or a package manager are the dangerous ones. (Key text is
    /// checked in `netd_admin` tests: these requests stop at the account.)
    #[tokio::test]
    async fn bad_arguments_are_refused_before_anything_runs() {
        use NetdRequest as N;
        let s = String::from;
        let cases: Vec<(NetdRequest, &str)> = vec![
            (N::CreateLinuxUser { name: s("root"), password: None, sudo: false }, "already exists"),
            (N::CreateLinuxUser { name: s("-oops"), password: None, sudo: false }, "invalid name"),
            (N::CreateLinuxUser { name: s("a b"), password: None, sudo: false }, "invalid name"),
            (N::CreateLinuxUser { name: s("x".repeat(40).as_str()), password: None, sudo: false }, "invalid name"),
            (N::DeleteLinuxUser { name: s("root"), remove_home: true }, "refusing to delete system account"),
            (N::DeleteLinuxUser { name: s("../etc"), remove_home: true }, "no such user"),
            (N::SetLinuxPassword { name: s("x;id"), password: s("pw") }, "no such user"),
            (N::AddSshKey { user: s("../../root"), key: s("ssh-ed25519 AAAA") }, "no such user"),
            (N::RemoveSshKey { user: s("pi/../root"), fingerprint: s("SHA256:x") }, "no such user"),
            (N::RtcWrite { device: s("../sda") }, "not a clock device"),
            (N::RtcWrite { device: s("rtc0/../../sda") }, "not a clock device"),
            (N::RtcWrite { device: s("ttyS0") }, "not a clock device"),
            (N::BackupDelete { dir: s("/var/lib/tapkvm/backups"), name: s("../tapkvm.db") }, "not a backup's name"),
            (N::BackupFetch { dir: s("/var/lib/tapkvm/backups"), name: s("/etc/shadow") }, "streaming request on the wrong path"),
            (N::UsbRemove { id: s("1;reboot") }, "invalid drive id"),
            (N::UsbAdd { uuid: s("../../dev/sda") }, "not a filesystem UUID"),
            (N::ShareRemove { name: s("../../etc") }, "invalid name"),
            (N::ToolRemove { tool: s("bash") }, "unknown tool"),
            (N::ToolRemove { tool: s("-rf /") }, "unknown tool"),
            (N::StorageDir { path: s("relative/dir") }, "choose a storage location"),
            (N::StorageDir { path: s("/etc/tapkvm") }, "choose one of the storage locations"),
        ];
        for (req, want) in cases {
            let label = format!("{req:?}");
            let e = refused(req).await;
            assert!(e.contains(want), "{label}: {e}");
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
        let d = crate::testtmp::dir("wifi-driver");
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

#[cfg(test)]
mod keyfile_tests {
    use super::nm::*;

    #[test]
    fn values_are_escaped_and_ssids_are_byte_lists() {
        assert_eq!(keyfile_escape(r" a b\c "), r"\sa\sb\\c\s");
        assert_eq!(keyfile_escape("x\ny"), "x\\ny");
        assert_eq!(keyfile_ssid("Home"), "72;111;109;101;");
        assert_eq!(keyfile_ssid("a;é"), "97;59;195;169;");
    }

    #[test]
    fn key_management_follows_the_scan() {
        assert_eq!(key_mgmt_for(None), Some("wpa-psk"));
        assert_eq!(key_mgmt_for(Some("WPA2")), Some("wpa-psk"));
        assert_eq!(key_mgmt_for(Some("WPA1 WPA2")), Some("wpa-psk"));
        assert_eq!(key_mgmt_for(Some("WPA2 WPA3")), Some("wpa-psk"), "transition mode");
        assert_eq!(key_mgmt_for(Some("WPA3")), Some("sae"));
        assert_eq!(key_mgmt_for(Some("WEP")), None);
        assert_eq!(key_mgmt_for(Some("WPA2 802.1X")), None);
    }

    #[test]
    fn keyfiles_carry_the_password_and_nothing_unescaped() {
        let k = wifi_keyfile("u-1", "Café; 5G", "wlan0", " p w\\d ", "wpa-psk", false);
        assert!(k.contains("id=Café;\\s5G\n"));
        assert!(k.contains("uuid=u-1\n") && k.contains("interface-name=wlan0\n"));
        assert!(k.contains("ssid=67;97;102;195;169;59;32;53;71;\n"));
        assert!(k.contains("key-mgmt=wpa-psk\npsk=\\sp\\sw\\\\d\\s\n"));
        // One value per line: a line break in a value can't add a key.
        let k = wifi_keyfile("u", "x\n[ipv4]", "wlan0", "12345678\nmethod=shared", "sae", false);
        assert_eq!(k.lines().filter(|l| *l == "[ipv4]").count(), 1);
        assert_eq!(k.lines().filter(|l| l.starts_with("method=")).count(), 2);

        let h = hotspot_keyfile("u-2", "tapkvm-ab12", "wlan0", "secret pw");
        // The message names the expected line by its place in this list, not the
        // file's text: the file holds the connection's id and its password.
        for (i, want) in [
            "id=tapkvm-hotspot\n",
            "autoconnect=false\n",
            "mode=ap\n",
            "band=bg\n",
            "proto=rsn;\n",
            "pairwise=ccmp;\n",
            "psk=secret\\spw\n",
            "[ipv4]\nmethod=shared\n",
        ]
        .iter()
        .enumerate()
        {
            assert!(h.contains(want), "hotspot keyfile lacks expected line {i} of the list (from 0)");
        }
    }

    #[test]
    fn profile_files_are_private_and_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::testtmp::dir("nmprofile");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = write_profile(&d, "abc", "[connection]\n").unwrap();
        assert_eq!(p.file_name().unwrap(), "tapkvm-abc.nmconnection");
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(write_profile(&d, "abc", "x").is_err(), "an existing file is not replaced");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn uuids_are_version_4_and_differ() {
        let (a, b) = (new_uuid(), new_uuid());
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(a.as_bytes()[14], b'4');
        assert!(matches!(a.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }

    #[test]
    fn every_profile_of_a_name_is_found() {
        let listing = "1:Home:802-11-wireless\n2:Home:802-3-ethernet\n3:Home:802-11-wireless\n4:tapkvm-hotspot:802-11-wireless\n";
        assert_eq!(wifi_profile_uuids(listing, "Home"), ["1", "3"]);
        assert!(wifi_profile_uuids(listing, "tapkvm-hotspot").is_empty());
    }
}
