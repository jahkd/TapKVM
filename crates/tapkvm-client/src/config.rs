//! Saved servers (`<config dir>/tapkvm/client.toml`, e.g. `~/.config/tapkvm/client.toml`,
//! `%APPDATA%\tapkvm\client.toml`, `~/Library/Application Support/tapkvm/client.toml`).
//!
//! Each entry stores the address, the **pinned certificate fingerprint**
//! (trust-on-first-use, DECISIONS.md D4) and the device token from sign-in.
//! The file holds a bearer token, so it is written with mode 0600 on Unix.
//! Override the location with `TAPKVM_CLIENT_CONFIG`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerEntry {
    /// Display name (defaults to the server's own name).
    pub name: String,
    /// `host` or `host:port` (default port 443).
    pub address: String,
    /// SHA-256 of the server certificate (lowercase hex, no colons).
    pub fingerprint: String,
    pub username: String,
    /// Device bearer token from `/api/login` or `/api/pair`.
    pub token: String,
    pub device_id: Option<i64>,
    /// How this server is watched and controlled (the profile, D124).
    /// Absent from files written before profiles existed: the defaults.
    #[serde(default, skip_serializing_if = "Profile::is_default")]
    pub profile: Profile,
    /// The box's Cloudflare tunnel hostname (D159), learned from its `/api/info`;
    /// used when the box does not answer on its own address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel: Option<String>,
    /// The other private addresses the box said it has (D192), and the ones where it was
    /// before: it is looked for there when it does not answer at `address`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub was: Vec<String>,
}

/// How the picture is fitted into the window.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scaling {
    /// As large as fits, keeping the shape (black bars where needed).
    Fit,
    /// Fill the window, keeping the shape (the edges are cut off).
    Fill,
    /// Fill the window exactly (the shape changes). The default (D133).
    #[default]
    Stretch,
    /// One source pixel per screen pixel (sharpest; may not fit).
    Actual,
}

#[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
impl Scaling {
    pub const ALL: [(Scaling, &'static str); 4] = [
        (Scaling::Stretch, "Stretch to window"),
        (Scaling::Fit, "Fit to window"),
        (Scaling::Fill, "Fill window (crop)"),
        (Scaling::Actual, "Actual size (1:1)"),
    ];
    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, l)| l)
    }
    /// Size of the picture on screen for a `w`×`h` source in an area of
    /// `aw`×`ah` points (`ppp` = screen pixels per point, for 1:1).
    pub fn size(self, w: f32, h: f32, aw: f32, ah: f32, ppp: f32) -> (f32, f32) {
        if w <= 0.0 || h <= 0.0 || aw <= 0.0 || ah <= 0.0 {
            return (0.0, 0.0);
        }
        match self {
            Scaling::Fit => {
                let k = (aw / w).min(ah / h);
                (w * k, h * k)
            }
            Scaling::Fill => {
                let k = (aw / w).max(ah / h);
                (w * k, h * k)
            }
            Scaling::Stretch => (aw, ah),
            Scaling::Actual => (w / ppp.max(0.1), h / ppp.max(0.1)),
        }
    }
}

/// The pointer shown over the picture while this app controls the source.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LocalCursor {
    /// A small cross: the source draws its own pointer underneath.
    #[default]
    Crosshair,
    Arrow,
    /// None: only the source's pointer is visible.
    Hidden,
}

#[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
impl LocalCursor {
    pub const ALL: [(LocalCursor, &'static str); 3] = [
        (LocalCursor::Crosshair, "Small cross"),
        (LocalCursor::Arrow, "Arrow"),
        (LocalCursor::Hidden, "Hidden (only the source's pointer)"),
    ];
    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, l)| l)
    }
}

/// Per-server settings (D124). Everything here is about this app's side:
/// how it shows the picture, plays the sound and sends input. What the box
/// itself does (mouse type, picture quality, who may control) is set in the
/// box's admin page, not here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Profile {
    // ---- connection
    /// Use the unencrypted local-network video the box may offer (D62).
    /// Off = always TLS, whatever the box offers.
    pub allow_unencrypted_video: bool,
    /// Keep trying when the connection drops.
    pub reconnect: bool,
    // ---- picture
    pub scaling: Scaling,
    /// Smooth the picture when it is scaled (off = sharp pixels).
    pub smooth: bool,
    pub start_fullscreen: bool,
    pub show_stats: bool,
    // ---- sound
    pub audio: bool,
    /// This server's own volume and mute; `None` = the app-wide ones.
    pub volume: Option<f32>,
    pub muted: Option<bool>,
    // ---- control
    /// Take keyboard and mouse as soon as the picture is there (if allowed).
    pub take_control_on_connect: bool,
    pub cursor: LocalCursor,
    pub invert_scroll: bool,
    /// Wheel speed, 0.25–4 (1 = as the wheel reports).
    pub scroll_speed: f32,
    /// Ask before sending a power action or Ctrl+Alt+Del.
    pub confirm_power: bool,
    /// Free text for the owner: where the box is, what it is plugged into.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            allow_unencrypted_video: true,
            reconnect: true,
            scaling: Scaling::Stretch,
            smooth: true,
            start_fullscreen: false,
            show_stats: false,
            audio: true,
            volume: None,
            muted: None,
            take_control_on_connect: false,
            cursor: LocalCursor::Crosshair,
            invert_scroll: false,
            scroll_speed: 1.0,
            confirm_power: true,
            notes: String::new(),
        }
    }
}

impl Profile {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    /// Values a hand-edited file could hold, brought back into range.
    pub fn sanitized(mut self) -> Self {
        self.scroll_speed = if self.scroll_speed.is_finite() { self.scroll_speed.clamp(0.25, 4.0) } else { 1.0 };
        self.volume = self.volume.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
        self.notes.truncate(self.notes.char_indices().nth(500).map_or(self.notes.len(), |(i, _)| i));
        self
    }
}

/// Light or dark.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// App-wide settings (D124).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppPrefs {
    pub theme: Theme,
    /// Size of the app's own text and buttons, 0.75–2.
    pub ui_scale: f32,
    /// Where snapshots go; empty = the Pictures folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub snapshot_dir: String,
    /// Look for a newer version of this app on the box after connecting.
    pub check_updates: bool,
    /// Ask GitHub, before the box (1.0.15).
    pub update_from_github: bool,
    /// The GitHub repository (owner/name) to ask; empty = the one built in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub update_repo: String,
    /// Install an update found by itself where it can, else get the package
    /// (D170, 1.2.0). On for files from before it (`serde(default)`).
    pub install_updates: bool,
    /// Connect to the default server when the app starts.
    pub connect_on_start: bool,
    /// Ask before closing the window while controlling a source.
    pub confirm_close: bool,
    pub show_toolbar: bool,
    pub show_status_bar: bool,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            ui_scale: 1.0,
            snapshot_dir: String::new(),
            check_updates: true,
            update_from_github: true,
            update_repo: String::new(),
            install_updates: true,
            connect_on_start: false,
            confirm_close: true,
            show_toolbar: true,
            show_status_bar: true,
        }
    }
}

impl AppPrefs {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn sanitized(mut self) -> Self {
        self.ui_scale = if self.ui_scale.is_finite() { self.ui_scale.clamp(0.75, 2.0) } else { 1.0 };
        self.update_repo = self.update_repo.trim().to_string();
        self
    }
}

impl ServerEntry {
    /// `host:port` with the default port filled in.
    pub fn host_port(&self) -> String {
        normalize_address(&self.address)
    }
}

/// Add `:443` if no port is given (IPv6 literals must be bracketed: `[fe80::1]:443`).
/// Shared with the Android app (`tapkvm_proto::normalize_address`).
pub fn normalize_address(a: &str) -> String {
    tapkvm_proto::normalize_address(a)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    #[serde(default)]
    pub servers: Vec<ServerEntry>,
    /// Name of the server used when none is given.
    #[serde(default)]
    pub default: Option<String>,
    /// Name this device reports to servers (defaults to the hostname).
    #[serde(default)]
    pub device_name: Option<String>,
    /// GUI playback volume, 0.0–1.0 (files written before this existed load as 1.0).
    #[serde(default = "default_volume")]
    pub volume: f32,
    /// GUI audio muted.
    #[serde(default)]
    pub muted: bool,
    /// App-wide settings (D124).
    #[serde(default, skip_serializing_if = "AppPrefs::is_default")]
    pub app: AppPrefs,
}

fn default_volume() -> f32 {
    1.0
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self { servers: vec![], default: None, device_name: None, volume: default_volume(), muted: false, app: AppPrefs::default() }
    }
}

pub fn path() -> PathBuf {
    if let Ok(p) = std::env::var("TAPKVM_CLIENT_CONFIG") {
        return PathBuf::from(p);
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("tapkvm").join("client.toml")
}

impl ClientConfig {
    pub fn load() -> anyhow::Result<Self> {
        Self::load_from(&path())
    }

    /// The settings in `p`; missing is empty settings.
    pub fn load_from(p: &std::path::Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(p) {
            Ok(s) => Ok(toml::from_str::<Self>(&s).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?.sanitized()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", p.display())),
        }
    }

    /// The settings for the window. A file that does not read is never taken as
    /// empty settings that the next save writes over (1.2.0 audit): it is moved
    /// to `client.toml.bad-<seconds>`, and the second value says so in words.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn load_or_recover(p: &std::path::Path) -> (Self, Option<String>) {
        let e = match Self::load_from(p) {
            Ok(c) => return (c, None),
            Err(e) => e,
        };
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "client.toml".into());
        let bad = p.with_file_name(format!("{name}.bad-{secs}"));
        let said = match std::fs::rename(p, &bad) {
            Ok(()) => format!(
                "The settings file could not be read ({e:#}). It is kept as {}. TapKVM starts with no saved servers.",
                bad.display()
            ),
            // Not moved: `save_to` refuses to write over it.
            Err(re) => format!(
                "The settings file could not be read ({e:#}) and could not be moved aside ({re}). Changes are not saved until the file is repaired or removed."
            ),
        };
        tracing::warn!("{said}");
        (Self::default(), Some(said))
    }

    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to(&path())
    }

    /// Write the settings to `p`, never over a file that does not read (it may
    /// hold the only copy of the saved servers).
    pub fn save_to(&self, p: &std::path::Path) -> anyhow::Result<()> {
        if let Err(e) = Self::load_from(p) {
            anyhow::bail!("not saved: the settings file does not read, and it is not replaced ({e:#})");
        }
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("toml.tmp");
        // The file holds the sign-in token: created 0600, never readable by
        // others even for a moment.
        {
            use std::io::Write;
            let _ = std::fs::remove_file(&tmp);
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp)?;
            f.write_all(toml::to_string_pretty(self)?.as_bytes())?;
            // On the disk before the rename: a power cut never leaves an empty file.
            f.sync_all()?;
        }
        std::fs::rename(&tmp, p)?;
        #[cfg(unix)]
        if let Some(d) = p.parent().and_then(|d| std::fs::File::open(d).ok()) {
            let _ = d.sync_all();
        }
        Ok(())
    }

    /// Out-of-range values from a hand-edited file, brought back into range.
    pub fn sanitized(mut self) -> Self {
        self.volume = if self.volume.is_finite() { self.volume.clamp(0.0, 1.0) } else { 1.0 };
        self.app = self.app.sanitized();
        for s in &mut self.servers {
            s.profile = std::mem::take(&mut s.profile).sanitized();
        }
        self
    }

    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    /// Rename a server (matched by address). Names are unique: `false` when
    /// another server has that name or it is empty. The default follows.
    pub fn rename(&mut self, address: &str, new: &str) -> bool {
        let new = new.trim();
        let hp = normalize_address(address);
        if new.is_empty() || self.servers.iter().any(|s| s.name == new && s.host_port() != hp) {
            return false;
        }
        let Some(s) = self.servers.iter_mut().find(|s| s.host_port() == hp) else { return false };
        let old = std::mem::replace(&mut s.name, new.to_string());
        if self.default.as_deref() == Some(old.as_str()) {
            self.default = Some(new.to_string());
        }
        true
    }

    /// Find by name, or by address, or the default / only server.
    pub fn find(&self, which: Option<&str>) -> Option<&ServerEntry> {
        match which {
            // A shortcut or a start entry can still name the address before the last change.
            Some(w) => {
                let hp = normalize_address(w);
                let now = self.servers.iter().find(|s| s.name == w || s.address == w || s.host_port() == hp);
                now.or_else(|| self.servers.iter().find(|s| s.was.contains(&hp)))
            }
            None => self.default.as_deref().and_then(|d| self.servers.iter().find(|s| s.name == d)).or(if self.servers.len() == 1 {
                self.servers.first()
            } else {
                None
            }),
        }
    }

    /// Insert or replace (matched by address).
    pub fn upsert(&mut self, e: ServerEntry) {
        let hp = e.host_port();
        // Signing in again (a new token) keeps the place in the list.
        match self.servers.iter().position(|s| s.host_port() == hp) {
            Some(i) => self.servers[i] = e.clone(),
            None => self.servers.push(e.clone()),
        }
        if self.default.is_none() {
            self.default = Some(e.name);
        }
    }

    /// Save a server after signing in. Signing in again to a saved server
    /// (a new token, another user) keeps the name the owner gave it, its
    /// profile and its certificate: only [`Self::accept_certificate`] (the
    /// warning of D41) changes a saved certificate.
    pub fn signed_in(&mut self, mut e: ServerEntry) -> ServerEntry {
        let hp = e.host_port();
        if let Some(old) = self.servers.iter().find(|s| s.host_port() == hp) {
            e.name = old.name.clone();
            e.profile = old.profile.clone();
            (e.also, e.was) = (old.also.clone(), old.was.clone());
            if crate::tls::normalize_fp(&old.fingerprint) != crate::tls::normalize_fp(&e.fingerprint) {
                tracing::warn!("signing in again did not change the saved certificate of {}", e.name);
                e.fingerprint = old.fingerprint.clone();
            }
        } else if self.servers.iter().any(|s| s.name == e.name) {
            // Two boxes with the same name: tell them apart by address.
            e.name = format!("{} ({})", e.name, e.address);
        }
        self.upsert(e.clone());
        e
    }

    /// The user accepted a box's new certificate on the warning (D41); `false`
    /// when no box is saved at that address.
    pub fn accept_certificate(&mut self, address: &str, fingerprint: &str) -> bool {
        let hp = normalize_address(address);
        match self.servers.iter_mut().find(|s| s.host_port() == hp) {
            Some(s) => {
                s.fingerprint = fingerprint.to_string();
                true
            }
            None => false,
        }
    }

    /// Record what a box said about its tunnel; `true` when that changed something.
    pub fn set_tunnel(&mut self, host_port: &str, tunnel: Option<String>) -> bool {
        match self.servers.iter_mut().find(|s| s.host_port() == host_port) {
            Some(s) if s.tunnel != tunnel => {
                s.tunnel = tunnel;
                true
            }
            _ => false,
        }
    }

    /// The box saved at `old` answers at `new` now (D192): only the address changes. `false`
    /// when nothing changed, also when another entry already has the new address.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn relocate(&mut self, old: &str, new: &str) -> bool {
        if old == new || self.servers.iter().any(|s| s.host_port() == new) {
            return false;
        }
        let Some(s) = self.servers.iter_mut().find(|s| s.host_port() == old) else { return false };
        s.address = new.to_string();
        s.was.retain(|a| a != new && a != old);
        s.was.insert(0, old.to_string());
        // The first address stays: a start entry or a shortcut can have it.
        if s.was.len() > 4 {
            s.was.remove(3);
        }
        true
    }

    /// Record the addresses a box says it has; `true` when that changed something.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))] // used by the window only
    pub fn set_also(&mut self, host_port: &str, also: &[String]) -> bool {
        match self.servers.iter_mut().find(|s| s.host_port() == host_port) {
            Some(s) if s.also != also => {
                s.also = also.to_vec();
                true
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, which: &str) -> bool {
        let before = self.servers.len();
        let hp = normalize_address(which);
        self.servers.retain(|s| s.name != which && s.host_port() != hp);
        if self.default.as_deref() == Some(which) {
            self.default = None;
        }
        self.servers.len() != before
    }

    pub fn device_name(&self) -> String {
        self.device_name.clone().unwrap_or_else(hostname)
    }
}

pub fn hostname() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "tapkvm-client".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(normalize_address("pi.local"), "pi.local:443");
        assert_eq!(normalize_address("https://pi.local:8443/"), "pi.local:8443");
        assert_eq!(normalize_address("10.0.0.5"), "10.0.0.5:443");
        assert_eq!(normalize_address("[fe80::1]"), "[fe80::1]:443");
        assert_eq!(normalize_address("[fe80::1]:8443"), "[fe80::1]:8443");
        // Bare IPv6 literals (as typed by users or found via mDNS) get brackets.
        assert_eq!(normalize_address("fe80::1"), "[fe80::1]:443");
        assert_eq!(normalize_address("2001:db8::5"), "[2001:db8::5]:443");
        assert_eq!(normalize_address("  pi.local  "), "pi.local:443");
    }

    #[test]
    fn old_files_load_with_default_volume() {
        // A config written before volume/mute existed.
        let old = r#"
default = "pi"

[[servers]]
name = "pi"
address = "pi.local:443"
fingerprint = "ab"
username = "tv"
token = "t"
"#;
        let c: ClientConfig = toml::from_str(old).unwrap();
        assert_eq!(c.servers.len(), 1);
        assert_eq!(c.volume, 1.0);
        assert!(!c.muted);
        assert_eq!(ClientConfig::default().volume, 1.0);
        // Round trip keeps the new fields.
        let c = ClientConfig { volume: 0.4, muted: true, ..c };
        let back: ClientConfig = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!((back.volume, back.muted), (0.4, true));
        assert_eq!(back.servers, c.servers);
    }

    /// D170: a settings file from before 1.2.0 has no install_updates: it
    /// loads with it on, as a new one. Turned off, it is written and read back.
    #[test]
    fn old_files_install_updates_automatically() {
        let old = "[app]\ntheme = \"dark\"\ncheck_updates = true\nupdate_from_github = true\n";
        let c: ClientConfig = toml::from_str(old).unwrap();
        assert!(c.app.install_updates, "on for a file without it");
        assert!(AppPrefs::default().install_updates, "on by default");
        let mut c = c;
        c.app.install_updates = false;
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("install_updates = false"), "{text}");
        assert!(!toml::from_str::<ClientConfig>(&text).unwrap().app.install_updates);
    }

    #[test]
    fn files_without_profiles_load_and_default_profiles_are_not_written() {
        let old = "[[servers]]\nname = \"pi\"\naddress = \"pi.local:443\"\nfingerprint = \"ab\"\nusername = \"tv\"\ntoken = \"t\"\n";
        let c: ClientConfig = toml::from_str(old).unwrap();
        assert!(c.servers[0].profile.is_default() && c.app.is_default());
        let p = &c.servers[0].profile;
        assert!(p.allow_unencrypted_video && p.reconnect && p.audio && p.smooth && p.confirm_power, "behaves as before profiles");
        assert_eq!((p.scaling, p.cursor, p.scroll_speed), (Scaling::Stretch, LocalCursor::Crosshair, 1.0), "stretched by default (D133)");
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(!text.contains("profile") && !text.contains("[app]"), "{text}");
        // Changed values are written and read back.
        let mut c = c;
        c.servers[0].profile = Profile {
            scaling: Scaling::Actual,
            allow_unencrypted_video: false,
            volume: Some(0.3),
            notes: "rack 2".into(),
            ..Default::default()
        };
        c.app.theme = Theme::Dark;
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("scaling = \"actual\"") && text.contains("theme = \"dark\""), "{text}");
        let back: ClientConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.servers, c.servers);
        assert_eq!(back.app, c.app);
        // A field a newer version adds is ignored by this one, not an error.
        assert!(toml::from_str::<ClientConfig>(&format!("{text}\n[future]\nx = 1\n")).is_ok());
    }

    #[test]
    fn hand_edited_values_are_brought_into_range() {
        let text = "volume = 9.0\n[app]\nui_scale = 40.0\n[[servers]]\nname = \"a\"\naddress = \"a\"\nfingerprint = \"\"\nusername = \"\"\ntoken = \"\"\n[servers.profile]\nscroll_speed = 0.0\nvolume = -2.0\n";
        let c = toml::from_str::<ClientConfig>(text).unwrap().sanitized();
        assert_eq!((c.volume, c.app.ui_scale), (1.0, 2.0));
        assert_eq!((c.servers[0].profile.scroll_speed, c.servers[0].profile.volume), (0.25, Some(0.0)));
        let long = Profile { notes: "é".repeat(900), scroll_speed: f32::NAN, ..Default::default() }.sanitized();
        assert_eq!((long.notes.chars().count(), long.scroll_speed), (500, 1.0));
    }

    #[test]
    fn scaling_sizes() {
        // A 1920×1080 picture in a 1000×1000 area.
        let (w, h) = Scaling::Fit.size(1920.0, 1080.0, 1000.0, 1000.0, 1.0);
        assert!((w - 1000.0).abs() < 0.01 && (h - 562.5).abs() < 0.01, "{w}x{h}");
        assert_eq!(Scaling::Fill.size(1920.0, 1080.0, 1000.0, 1000.0, 1.0).1, 1000.0);
        assert_eq!(Scaling::Stretch.size(1920.0, 1080.0, 1000.0, 800.0, 1.0), (1000.0, 800.0));
        assert_eq!(
            Scaling::Actual.size(1920.0, 1080.0, 1000.0, 1000.0, 2.0),
            (960.0, 540.0),
            "one source pixel per screen pixel on a 2x display"
        );
        assert_eq!(Scaling::Fit.size(0.0, 0.0, 100.0, 100.0, 1.0), (0.0, 0.0));
        assert!(Scaling::ALL.iter().all(|(s, l)| s.label() == *l));
    }

    #[test]
    fn rename_keeps_names_unique_and_the_default() {
        let mut c = ClientConfig::default();
        c.upsert(ServerEntry { name: "pi".into(), address: "pi.local".into(), ..Default::default() });
        c.upsert(ServerEntry { name: "lab".into(), address: "10.0.0.9".into(), ..Default::default() });
        assert!(!c.rename("10.0.0.9", "pi"), "taken");
        assert!(!c.rename("10.0.0.9", "  "), "empty");
        assert!(!c.rename("nowhere", "x"));
        assert!(c.rename("pi.local:443", "Living room"));
        assert_eq!(c.default.as_deref(), Some("Living room"), "the default follows the rename");
        assert!(c.rename("pi.local", "Living room"), "its own name again is fine");
        // Signing in again keeps the position and replaces the entry.
        c.upsert(ServerEntry { name: "Living room".into(), address: "pi.local".into(), token: "new".into(), ..Default::default() });
        assert_eq!(c.servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Living room", "lab"]);
        assert_eq!(c.servers[0].token, "new");
        // Signing in again keeps the owner's name and profile; a second box
        // with the same name is told apart.
        c.servers[0].profile.scaling = Scaling::Fill;
        let e =
            c.signed_in(ServerEntry { name: "tapkvm".into(), address: "pi.local:443".into(), token: "t3".into(), ..Default::default() });
        assert_eq!((e.name.as_str(), e.profile.scaling, c.servers[0].token.as_str()), ("Living room", Scaling::Fill, "t3"));
        let e = c.signed_in(ServerEntry { name: "lab".into(), address: "10.0.0.77".into(), ..Default::default() });
        assert_eq!(e.name, "lab (10.0.0.77)");
        assert_eq!(c.servers.len(), 3);
    }

    /// The router gave the box another address: the entry stays the same one, with its name,
    /// sign-in, profile and place as the default. Its old address still finds it.
    #[test]
    fn a_new_address_changes_nothing_else() {
        let mut c = ClientConfig::default();
        let box_ = ServerEntry {
            name: "Rack".into(),
            address: "192.168.1.20".into(),
            fingerprint: "aa".repeat(32),
            token: "t".into(),
            ..Default::default()
        };
        c.upsert(box_.clone());
        c.upsert(ServerEntry { name: "lab".into(), address: "192.168.1.30".into(), ..Default::default() });
        c.servers[0].profile.scaling = Scaling::Fill;
        assert!(c.relocate("192.168.1.20:443", "192.168.1.55:443"));
        let s = c.find(None).unwrap();
        assert_eq!(
            (s.name.as_str(), s.host_port().as_str(), s.token.as_str(), s.profile.scaling),
            ("Rack", "192.168.1.55:443", "t", Scaling::Fill)
        );
        assert_eq!(s.fingerprint, box_.fingerprint);
        assert_eq!(c.find(Some("192.168.1.20")).unwrap().name, "Rack", "a start entry with the old address");
        assert!(!c.relocate("192.168.1.20:443", "192.168.1.55:443"), "once");
        assert!(!c.relocate("192.168.1.55:443", "192.168.1.30:443"), "the address of another entry is not taken");
        // A box saved at the old address comes first, and signing in again keeps what is known.
        c.upsert(ServerEntry { name: "new".into(), address: "192.168.1.20".into(), ..Default::default() });
        assert_eq!(c.find(Some("192.168.1.20")).unwrap().name, "new");
        let e = c.signed_in(ServerEntry { token: "t2".into(), address: "192.168.1.55".into(), ..box_ });
        assert_eq!(e.was, ["192.168.1.20:443"]);
        for n in 60..70 {
            let now = c.find(Some("Rack")).unwrap().host_port();
            assert!(c.relocate(&now, &format!("192.168.1.{n}:443")));
        }
        assert_eq!(c.find(Some("Rack")).unwrap().was.len(), 4, "the list does not grow for ever");
        assert_eq!(c.find(Some("Rack")).unwrap().was[3], "192.168.1.20:443", "the first address stays: a start entry can have it");
        let back: ClientConfig = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.find(Some("Rack")).unwrap().was, c.find(Some("Rack")).unwrap().was);
    }

    #[test]
    fn find_and_upsert() {
        let mut c = ClientConfig::default();
        c.upsert(ServerEntry { name: "pi".into(), address: "pi.local".into(), ..Default::default() });
        c.upsert(ServerEntry { name: "lab".into(), address: "10.0.0.9:8443".into(), ..Default::default() });
        assert_eq!(c.find(None).unwrap().name, "pi", "first becomes default");
        assert_eq!(c.find(Some("10.0.0.9:8443")).unwrap().name, "lab");
        assert_eq!(c.find(Some("pi.local:443")).unwrap().name, "pi");
        c.upsert(ServerEntry { name: "pi2".into(), address: "pi.local:443".into(), ..Default::default() });
        assert_eq!(c.servers.len(), 2, "same address replaced");
        assert!(c.remove("lab"));
        assert!(!c.remove("lab"));
    }

    /// 1.2.0 audit: signing in again never changes the certificate saved for a
    /// box. Only accepting the change on the warning (D41) does.
    #[test]
    fn signing_in_again_never_changes_a_saved_certificate() {
        let mut c = ClientConfig::default();
        c.upsert(ServerEntry { name: "pi".into(), address: "pi.local".into(), fingerprint: "aa".repeat(32), ..Default::default() });
        let e = c.signed_in(ServerEntry {
            name: "pi".into(),
            address: "pi.local:443".into(),
            fingerprint: "bb".repeat(32),
            token: "new".into(),
            ..Default::default()
        });
        assert_eq!(e.fingerprint, "aa".repeat(32), "the entry to play is pinned to the saved certificate");
        assert_eq!(c.servers[0].fingerprint, "aa".repeat(32), "the saved certificate stays");
        assert!(c.accept_certificate("pi.local", &"bb".repeat(32)));
        assert_eq!(c.servers[0].fingerprint, "bb".repeat(32), "accepted on the warning");
    }

    /// 1.2.0 audit: a file that does not read is moved aside (never taken as
    /// empty), and a save never replaces a file that does not read.
    #[test]
    fn a_settings_file_that_does_not_read_is_moved_aside_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("tapkvm-config-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("client.toml");
        // Missing: empty settings, nothing said.
        let (c, said) = ClientConfig::load_or_recover(&p);
        assert!(c.servers.is_empty() && said.is_none());
        std::fs::write(&p, "servers = 5").unwrap();
        // A save does not replace it.
        assert!(ClientConfig::default().save_to(&p).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "servers = 5");
        let (c, said) = ClientConfig::load_or_recover(&p);
        assert!(c.servers.is_empty());
        let said = said.expect("the window says so");
        assert!(said.contains("could not be read") && said.contains("client.toml.bad-"), "{said}");
        assert!(!p.exists(), "moved aside");
        let kept: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), "servers = 5");
        // Now a save writes a new file.
        ClientConfig::default().save_to(&p).unwrap();
        assert!(ClientConfig::load_from(&p).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
