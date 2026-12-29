//! Server configuration (`/etc/tapkvm/config.toml`).
//!
//! Every field has a default, so an empty file (or no file) works. A fully
//! commented example lives in `deploy/config.example.toml`. Settings that the
//! admin can change in the web GUI (quality, audio on/off) are stored in the
//! SQLite `settings` table and override the values here at runtime.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    /// The file is there, but has nothing in it, or only zeros (a card that lost data).
    #[serde(skip)]
    pub blank: bool,
    pub server: ServerCfg,
    pub video: VideoCfg,
    pub audio: AudioCfg,
    pub quality: QualityCfg,
    pub network: NetworkCfg,
    pub logging: LoggingCfg,
    pub kvm: KvmCfg,
    pub terminal: TerminalCfg,
}

/// Web terminal policy (D113, external audit SEC-1). It lives in this
/// root-owned file so that only root can change it: the admin page can turn
/// the terminal on and off within it, but the root helper starts a shell only
/// when this allows it, re-reading the file for every terminal. So a
/// compromised server, which can change its own database, still can't get a
/// shell the device's owner didn't allow. Change it with
/// `sudo tapkvm-server admin terminal allow|deny`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TerminalCfg {
    /// May the admin page open a terminal at all? Off unless root says so.
    pub allowed: bool,
    /// Accounts a terminal may run as. Empty: any normal login account, never
    /// root. A terminal as root needs `root` in this list.
    pub users: Vec<String>,
}

impl TerminalCfg {
    /// May a terminal run as `user` (uid `uid`)? The error says what root can do.
    pub fn permits(&self, user: &str, uid: u32) -> Result<(), String> {
        if !self.allowed {
            return Err("the web terminal is not allowed on this device (root decides: sudo tapkvm-server admin terminal allow)".into());
        }
        if self.users.is_empty() {
            if uid == 0 {
                return Err("a terminal as root must be allowed by name (sudo tapkvm-server admin terminal allow --user root)".into());
            }
        } else if !self.users.iter().any(|u| u == user) {
            return Err(format!("the terminal may not run as {user} on this device (root allowed: {})", self.users.join(", ")));
        }
        Ok(())
    }
}

/// The config file this process was started with (set once in `main`), so the
/// root helper can re-read the terminal policy (D113).
static CONFIG_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_config_path(p: &Path) {
    let _ = CONFIG_PATH.set(p.to_path_buf());
}

/// The terminal policy as it is on disk now. Any doubt means "not allowed":
/// no file, a file that doesn't parse, or one root doesn't own or that
/// others can write (then it isn't root's decision).
pub fn terminal_policy_now() -> TerminalCfg {
    #[cfg(test)]
    if let Some(p) = TEST_TERMINAL_POLICY.with(|t| t.borrow().clone()) {
        return p;
    }
    match CONFIG_PATH.get() {
        Some(p) => terminal_policy_from(p, 0),
        None => TerminalCfg::default(),
    }
}

#[cfg(test)]
thread_local! {
    /// Tests set the policy here instead of a root-owned file (per thread, so
    /// tests running side by side don't see each other's).
    static TEST_TERMINAL_POLICY: std::cell::RefCell<Option<TerminalCfg>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn set_test_terminal_policy(p: Option<TerminalCfg>) {
    TEST_TERMINAL_POLICY.with(|t| *t.borrow_mut() = p);
}

/// [`terminal_policy_now`] for a given file and required owner (tests use their own uid).
pub fn terminal_policy_from(p: &Path, owner: u32) -> TerminalCfg {
    #[cfg(not(unix))]
    let _ = owner; // no file owner to check on this system
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(m) = std::fs::symlink_metadata(p) else { return TerminalCfg::default() };
        if !m.is_file() || m.uid() != owner || m.mode() & 0o022 != 0 {
            tracing::warn!("{}: not a file owned by uid {owner} and writable only by it. The web terminal stays off", p.display());
            return TerminalCfg::default();
        }
    }
    Config::load(p).map(|c| c.terminal).unwrap_or_default()
}

/// Is this process running as root? (Never on Windows, where the root-only
/// commands don't apply.)
pub fn is_root() -> bool {
    euid() == 0 && cfg!(unix)
}

/// The effective uid of this process (0 on Windows, where the file-owner
/// checks don't exist).
pub fn euid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// The config file this process uses (the default path if `main` didn't set one).
pub fn config_path_or_default() -> PathBuf {
    CONFIG_PATH.get().cloned().unwrap_or_else(|| PathBuf::from("/etc/tapkvm/config.toml"))
}

/// `config.toml` text with `[terminal]` set to this policy; every other line,
/// comment and setting is kept as it was.
pub fn with_terminal_policy(text: &str, allowed: bool, users: &[String]) -> anyhow::Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    if !doc.contains_table("terminal") {
        let mut t = toml_edit::Table::new();
        t.decor_mut().set_prefix("\n# Web terminal policy (D113): changed with `sudo tapkvm-server admin terminal allow|deny`.\n");
        doc.insert("terminal", toml_edit::Item::Table(t));
    }
    let t = doc["terminal"].as_table_mut().ok_or_else(|| anyhow::anyhow!("[terminal] in the config file is not a table"))?;
    t["allowed"] = toml_edit::value(allowed);
    let mut a = toml_edit::Array::new();
    for u in users {
        a.push(u.as_str());
    }
    t["users"] = toml_edit::value(a);
    Ok(doc.to_string())
}

/// Replace a root-owned file atomically, keeping it 0644 (readable by the
/// server, writable only by root).
pub fn write_root_file(path: &Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o644);
    }
    let mut f = o.open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Remote keyboard/mouse (D44): HID gadget devices created by tapkvm-netd.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KvmCfg {
    pub keyboard_dev: String,
    pub mouse_dev: String,
    /// Folder of disk images for virtual media (D74). Empty = `<data_dir>/media`.
    pub media_dir: String,
}

impl Default for KvmCfg {
    fn default() -> Self {
        Self { keyboard_dev: "/dev/hidg0".into(), mouse_dev: "/dev/hidg1".into(), media_dir: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerCfg {
    /// Name shown to clients and advertised over mDNS. Empty = hostname.
    pub name: String,
    pub bind: String,
    pub https_port: u16,
    /// Plain-HTTP port: redirects to HTTPS, and serves the Wi-Fi setup page to
    /// hotspot clients. 0 disables it.
    pub http_port: u16,
    pub data_dir: PathBuf,
    /// Maximum simultaneous stream viewers (web preview counts too).
    pub max_viewers: u32,
    /// Session lifetime for app/device tokens (days).
    pub device_token_days: u32,
    /// Session lifetime for web logins (hours).
    pub web_session_hours: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoCfg {
    /// `auto`, `tc358743` (C790/B101 HDMI-CSI bridge), `uvc` (USB capture card),
    /// `avf` (macOS camera/capture), `mf` (Windows), `test` (test pattern).
    pub backend: String,
    pub device: String,
    /// `auto`, `v4l2` (Raspberry Pi ≤ 4 hardware), `x264`, `openh264`, `vtenc` (macOS), `mf` (Windows).
    pub encoder: String,
    /// EDID profile (HDMI-in mode) written to the TC358743: `720p30`, `auto` (1080p30, falls back to 25), `1080p30`, `1080p25`,
    /// `1080p24`, `720p60`, `720p50`. The admin GUI's `video.edid_profile` setting overrides it (D45).
    pub edid_profile: String,
    /// Mode used by backends that cannot report the source timing (uvc/test/avf/mf).
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Keyframe interval in seconds (new viewers start at the next/last keyframe).
    pub keyframe_interval_s: u32,
    /// Use DMA-buf zero-copy between capture and encoder on the Pi (auto-disabled on repeated failure).
    pub zero_copy: bool,
    /// Path to gst-launch-1.0 (override for unusual installs).
    pub gst_launch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioCfg {
    pub enabled: bool,
    /// ALSA capture device, or `auto` to look for the TC358743 I2S card. For
    /// `test` video backend a test tone is used.
    pub alsa_device: String,
    pub bitrate: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityCfg {
    pub auto: bool,
    /// Pinned ladder level (0..=3) used when `auto = false`.
    pub pinned_level: u8,
    /// Total uplink budget for all viewers, kbit/s. Zero W ≈ 16000 realistic on 2.4 GHz.
    pub budget_kbps: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkCfg {
    /// Run the Wi-Fi watchdog / hotspot (false in Docker or on wired-only hosts;
    /// netd then only provides the admin operations).
    pub manage_wifi: bool,
    /// Unix socket of the root helper (`tapkvm-server netd`). Empty = no Wi-Fi management.
    pub netd_socket: String,
    pub wifi_iface: String,
    pub hotspot_ssid_prefix: String,
    /// Seconds without Wi-Fi before the setup hotspot starts.
    pub offline_timeout_s: u64,
    /// While in hotspot mode with nobody connected, retry saved networks this often.
    pub hotspot_retry_s: u64,
    /// File (root-only) holding the hotspot password. Written by setup/GUI.
    pub hotspot_password_file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggingCfg {
    /// `RUST_LOG`-style filter for the console/journal.
    pub filter: String,
    /// Operational log retention (D32).
    pub retention_days: u32,
    pub max_rows: u32,
    /// Audit trail retention (D33).
    pub audit_retention_days: u32,
}

impl Default for ServerCfg {
    fn default() -> Self {
        Self {
            name: String::new(),
            bind: "0.0.0.0".into(),
            https_port: 443,
            http_port: 80,
            data_dir: "/var/lib/tapkvm".into(),
            max_viewers: 6,
            device_token_days: crate::sessions_cfg::APP_TOKEN_DAYS_DEFAULT,
            web_session_hours: 12,
        }
    }
}

impl Default for VideoCfg {
    fn default() -> Self {
        Self {
            backend: "auto".into(),
            device: "auto".into(),
            encoder: "auto".into(),
            edid_profile: crate::input::RATE_AUTO.into(),
            width: 1920,
            height: 1080,
            fps: 30,
            keyframe_interval_s: 1,
            zero_copy: true,
            gst_launch: "gst-launch-1.0".into(),
        }
    }
}

impl Default for AudioCfg {
    fn default() -> Self {
        Self { enabled: true, alsa_device: "auto".into(), bitrate: 96_000 }
    }
}

impl Default for QualityCfg {
    fn default() -> Self {
        Self { auto: true, pinned_level: 0, budget_kbps: 16_000 }
    }
}

impl Default for NetworkCfg {
    fn default() -> Self {
        Self {
            manage_wifi: true,
            netd_socket: "/run/tapkvm/netd.sock".into(),
            wifi_iface: "wlan0".into(),
            hotspot_ssid_prefix: "TapKVM-Setup".into(),
            offline_timeout_s: 120,
            hotspot_retry_s: 300,
            hotspot_password_file: "/etc/tapkvm/hotspot.psk".into(),
        }
    }
}

impl Default for LoggingCfg {
    fn default() -> Self {
        Self { filter: "info".into(), retention_days: 90, max_rows: 100_000, audit_retention_days: 365 }
    }
}

impl Config {
    /// Load from `path`; a missing file yields defaults.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) if blank(&s) => Ok(Self { blank: true, ..Self::default() }),
            Ok(s) => Ok(toml::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    /// Where a check on this device reaches the HTTPS port: the address that the
    /// server is bound to, or the loopback address when it listens on all.
    pub fn local_https(&self) -> (std::net::IpAddr, u16) {
        let bind = self.server.bind.trim_matches(['[', ']']).parse::<std::net::IpAddr>();
        let ip = bind.ok().filter(|ip| !ip.is_unspecified()).unwrap_or(std::net::Ipv4Addr::LOCALHOST.into());
        (ip, self.server.https_port)
    }

    pub fn server_name(&self) -> String {
        if !self.server.name.is_empty() {
            return self.server.name.clone();
        }
        hostname()
    }

    pub fn db_path(&self) -> PathBuf {
        self.server.data_dir.join("tapkvm.db")
    }
}

fn blank(text: &str) -> bool {
    text.chars().all(|c| c == '\0' || c.is_whitespace())
}

/// The Wi-Fi interface to manage (D134). `auto` (or empty) means this
/// machine's first wireless interface; a configured name that doesn't exist
/// (the old default `wlan0` on a PC's `wlp2s0` or a USB dongle's `wlx…`) is
/// replaced by the only wireless interface there is. Otherwise unchanged, so
/// a dongle plugged in later still matches its configured name.
pub fn resolve_wifi_iface(configured: &str, net: &Path) -> String {
    let wireless: Vec<String> = {
        let mut v: Vec<String> = std::fs::read_dir(net)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("wireless").exists() || e.path().join("phy80211").exists())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        v.sort();
        v
    };
    let c = configured.trim();
    if c.is_empty() || c == "auto" {
        return wireless.first().cloned().unwrap_or_else(|| "wlan0".into());
    }
    if !net.join(c).exists() && wireless.len() == 1 {
        return wireless[0].clone();
    }
    c.to_string()
}

/// The Linux account (and group of the same name) the server runs as (D85).
/// A system account with no password and no login shell; the installer
/// creates it (`scripts/install/60-files.sh`), and the root helper lets only
/// its group open the helper's socket.
pub const SERVICE_USER: &str = "tapkvm";

pub fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "tapkvm".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D113: what the root-owned policy allows.
    /// Zeros or nothing in the file (a card that lost data) are the defaults, so that the
    /// admin page still opens. A mistake in the file still stops the server.
    #[test]
    fn a_configuration_of_zeros_gives_the_defaults() {
        let d = crate::testtmp::dir("config-zeros");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("config.toml");
        for (text, blank) in [("", true), ("\0\0\0\0", true), ("\n \0", true), ("# mine\n", false)] {
            std::fs::write(&p, text).unwrap();
            let c = Config::load(&p).unwrap();
            assert_eq!((c.server.https_port, c.blank), (Config::default().server.https_port, blank), "{text:?}");
        }
        std::fs::write(&p, "[server]\nhttps_port = \"x").unwrap();
        assert!(Config::load(&p).is_err());
        std::fs::remove_file(&p).unwrap();
        assert!(!Config::load(&p).unwrap().blank);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_terminal_policy_decides_who_gets_a_shell() {
        let off = TerminalCfg::default();
        assert!(off.permits("alice", 1000).unwrap_err().contains("not allowed"), "off unless root allows it");
        let any = TerminalCfg { allowed: true, users: vec![] };
        assert!(any.permits("alice", 1000).is_ok());
        assert!(any.permits("root", 0).unwrap_err().contains("by name"), "never root unless listed");
        let named = TerminalCfg { allowed: true, users: vec!["root".into(), "ops".into()] };
        assert!(named.permits("root", 0).is_ok() && named.permits("ops", 1001).is_ok());
        assert!(named.permits("alice", 1000).unwrap_err().contains("may not run as alice"));
    }

    /// Only a file its owner alone can write counts; anything doubtful means off.
    #[test]
    fn the_policy_file_must_be_writable_only_by_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::testtmp::dir("term-policy");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("config.toml");
        std::fs::write(&p, "[server]\nname = \"x\"\n\n[terminal]\nallowed = true\nusers = [\"ops\"]\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        let me = unsafe { libc::geteuid() };
        assert_eq!(terminal_policy_from(&p, me), TerminalCfg { allowed: true, users: vec!["ops".into()] });
        assert!(!terminal_policy_from(&p, me.wrapping_add(1)).allowed, "owned by someone else: off");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o664)).unwrap();
        assert!(!terminal_policy_from(&p, me).allowed, "group-writable: off");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::write(&p, "[terminal\nallowed = true").unwrap();
        assert!(!terminal_policy_from(&p, me).allowed, "doesn't parse: off");
        assert!(!terminal_policy_from(&d.join("missing.toml"), me).allowed, "missing: off");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `admin terminal allow|deny` changes only `[terminal]`.
    #[test]
    fn changing_the_policy_keeps_the_rest_of_the_file() {
        let text = "# my notes\n[server]\nname = \"box\" # kept\nhttps_port = 8443\n";
        let on = with_terminal_policy(text, true, &["root".to_string()]).unwrap();
        assert!(on.starts_with("# my notes\n[server]\nname = \"box\" # kept\nhttps_port = 8443\n"), "{on}");
        let parsed: Config = toml::from_str(&on).unwrap();
        assert_eq!(parsed.terminal, TerminalCfg { allowed: true, users: vec!["root".into()] });
        assert_eq!(parsed.server.https_port, 8443);
        let off = with_terminal_policy(&on, false, &[]).unwrap();
        assert_eq!(toml::from_str::<Config>(&off).unwrap().terminal, TerminalCfg::default());
        assert_eq!(off.matches("[terminal]").count(), 1, "edited in place, not added twice");
    }

    #[test]
    fn empty_toml_is_default_and_partial_overrides() {
        let c: Config = toml::from_str("").unwrap();
        assert_eq!(c.server.https_port, 443);
        let c: Config = toml::from_str("[server]\nhttps_port = 8443\n[video]\nbackend = \"test\"").unwrap();
        assert_eq!(c.server.https_port, 8443);
        assert_eq!(c.server.http_port, 80);
        assert_eq!(c.video.backend, "test");
        assert_eq!(c.video.fps, 30);
    }

    #[test]
    fn example_config_parses() {
        let s = include_str!("../../../deploy/config.example.toml");
        let c: Config = toml::from_str(s).unwrap();
        assert_eq!(c.audio.bitrate, 96_000);
    }

    /// D134: the managed Wi-Fi interface follows what the machine has.
    #[test]
    fn the_wifi_interface_follows_the_machine() {
        let d = crate::testtmp::dir("wifi-iface");
        let add = |n: &str, wireless: bool| {
            std::fs::create_dir_all(d.join(n)).unwrap();
            if wireless {
                std::fs::create_dir_all(d.join(n).join("wireless")).unwrap();
            }
        };
        add("lo", false);
        add("eth0", false);
        // No Wi-Fi at all: keep the setting (or the old default).
        assert_eq!(resolve_wifi_iface("wlan0", &d), "wlan0");
        assert_eq!(resolve_wifi_iface("auto", &d), "wlan0");
        // A PC's wlp2s0: the old default and "auto" both find it.
        add("wlp2s0", true);
        assert_eq!(resolve_wifi_iface("wlan0", &d), "wlp2s0");
        assert_eq!(resolve_wifi_iface("auto", &d), "wlp2s0");
        assert_eq!(resolve_wifi_iface("", &d), "wlp2s0");
        // Two Wi-Fi interfaces: a missing name is not guessed; auto takes the first.
        add("wlx00c0ca123456", true);
        assert_eq!(resolve_wifi_iface("wlan0", &d), "wlan0");
        assert_eq!(resolve_wifi_iface("auto", &d), "wlp2s0");
        // An existing name is kept.
        assert_eq!(resolve_wifi_iface("wlx00c0ca123456", &d), "wlx00c0ca123456");
        let _ = std::fs::remove_dir_all(&d);
    }
}
