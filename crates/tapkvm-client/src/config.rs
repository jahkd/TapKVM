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
}

impl ServerEntry {
    /// `host:port` with the default port filled in.
    pub fn host_port(&self) -> String {
        normalize_address(&self.address)
    }
}

/// Add `:443` if no port is given (IPv6 literals must be bracketed: `[fe80::1]:443`).
pub fn normalize_address(a: &str) -> String {
    let a = a.trim().trim_start_matches("https://").trim_start_matches("wss://").trim_end_matches('/');
    // A bare IPv6 literal (several ':' and no brackets) can't carry a port: bracket it.
    if !a.starts_with('[') && a.parse::<std::net::Ipv6Addr>().is_ok() {
        return format!("[{a}]:443");
    }
    let has_port = if a.starts_with('[') { a.contains("]:") } else { a.matches(':').count() == 1 };
    if has_port { a.to_string() } else { format!("{a}:443") }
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
}

fn default_volume() -> f32 {
    1.0
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self { servers: vec![], default: None, device_name: None, volume: default_volume(), muted: false }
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
        let p = path();
        match std::fs::read_to_string(&p) {
            Ok(s) => Ok(toml::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", p.display())),
        }
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let p = path();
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
            o.open(&tmp)?.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        }
        std::fs::rename(&tmp, &p)?;
        Ok(())
    }

    /// Find by name, or by address, or the default / only server.
    pub fn find(&self, which: Option<&str>) -> Option<&ServerEntry> {
        match which {
            Some(w) => self.servers.iter().find(|s| s.name == w || s.address == w || s.host_port() == normalize_address(w)),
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
        self.servers.retain(|s| s.host_port() != hp);
        if self.default.is_none() {
            self.default = Some(e.name.clone());
        }
        self.servers.push(e);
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
}
