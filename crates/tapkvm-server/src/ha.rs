//! Home Assistant integration (D43): shared state and helpers.
//!
//! * **Camera:** an RTSP endpoint (`rtsp.rs`) that Home Assistant adds as a
//!   Generic Camera. It repackages the stream we already encode (no second
//!   encode). Access needs a **Home Assistant login**: a stream-only credential
//!   created by an admin — not an TapKVM user, no web/API access, revocable.
//! * **Status card:** MQTT discovery (`ha_mqtt.rs`) publishes sensors and a
//!   recording switch / HDMI-rescan button to the user's broker.
//!
//! Everything is off until an admin turns it on (Settings → Home Assistant).

use crate::app::App;
use md5::{Digest, Md5};
use rand::RngExt;
use serde::Serialize;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use tokio::sync::Notify;

/// Digest realm. Part of the stored hash: changing it invalidates every login.
pub const REALM: &str = "TapKVM";
pub const DEFAULT_RTSP_PORT: u16 = 8554;
/// Platform string of RTSP viewers in the hub (dashboard "Watching now").
pub const PLATFORM: &str = "Home Assistant (RTSP)";

#[derive(Debug, Clone, Default, Serialize)]
pub struct RtspStatus {
    pub listening: Option<u16>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MqttStatus {
    pub connected: bool,
    pub broker: Option<String>,
    pub error: Option<String>,
    /// Unix time of the last successful state publish.
    pub last_publish: Option<i64>,
}

pub struct HaState {
    /// Live RTSP viewers: hub viewer id → Home Assistant login id.
    pub active: Mutex<HashMap<u64, i64>>,
    pub rtsp: Mutex<RtspStatus>,
    pub mqtt: Mutex<MqttStatus>,
    /// Settings changed: listeners re-read them now instead of at the next poll.
    pub changed: Notify,
    /// Secret for stateless Digest nonces (new every start: old nonces expire).
    pub nonce_key: [u8; 32],
}

impl Default for HaState {
    fn default() -> Self {
        let mut k = [0u8; 32];
        rand::rng().fill(&mut k);
        Self {
            active: Mutex::new(HashMap::new()),
            rtsp: Mutex::new(RtspStatus::default()),
            mqtt: Mutex::new(MqttStatus::default()),
            changed: Notify::new(),
            nonce_key: k,
        }
    }
}

impl HaState {
    /// Settings were saved: wake the RTSP and MQTT tasks.
    pub fn notify_changed(&self) {
        self.changed.notify_waiters();
    }
}

/// Settings stored in the DB under `ha.*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HaSettings {
    pub rtsp_enabled: bool,
    pub rtsp_port: u16,
    /// Accept RTSP from public (non-LAN) addresses. Off: home network / VPN only.
    pub rtsp_allow_public: bool,
    pub mqtt_enabled: bool,
    pub mqtt_host: String,
    pub mqtt_port: u16,
    pub mqtt_user: String,
    pub mqtt_password: String,
    /// Home Assistant's discovery prefix (default `homeassistant`).
    pub mqtt_prefix: String,
    /// Obey the recording switch / rescan button from Home Assistant.
    pub allow_control: bool,
}

pub const KEYS: &[&str] = &[
    "rtsp_enabled",
    "rtsp_port",
    "rtsp_allow_public",
    "mqtt_enabled",
    "mqtt_host",
    "mqtt_port",
    "mqtt_user",
    "mqtt_password",
    "mqtt_prefix",
    "allow_control",
];

impl HaSettings {
    pub fn load(app: &App) -> Self {
        let g = |k: &str| app.db.setting(&format!("ha.{k}")).ok().flatten().unwrap_or_default();
        let b = |k: &str| matches!(g(k).as_str(), "1" | "true");
        let port = |k: &str, d: u16| g(k).parse::<u16>().ok().filter(|p| *p > 0).unwrap_or(d);
        Self {
            rtsp_enabled: b("rtsp_enabled"),
            rtsp_port: port("rtsp_port", DEFAULT_RTSP_PORT),
            rtsp_allow_public: b("rtsp_allow_public"),
            mqtt_enabled: b("mqtt_enabled"),
            mqtt_host: g("mqtt_host"),
            mqtt_port: port("mqtt_port", 1883),
            mqtt_user: g("mqtt_user"),
            mqtt_password: g("mqtt_password"),
            mqtt_prefix: Some(g("mqtt_prefix")).filter(|p| !p.is_empty()).unwrap_or_else(|| "homeassistant".into()),
            allow_control: b("allow_control"),
        }
    }
}

/// Validate one setting before it is stored. Returns the normalised value.
pub fn validate(key: &str, value: &str) -> Result<String, String> {
    let v = value.trim();
    match key {
        "rtsp_enabled" | "rtsp_allow_public" | "mqtt_enabled" | "allow_control" => match v {
            "1" | "true" => Ok("1".into()),
            "0" | "false" | "" => Ok("0".into()),
            _ => Err(format!("{key}: expected true or false")),
        },
        "rtsp_port" | "mqtt_port" => match v.parse::<u16>() {
            Ok(p) if p >= 1 => {
                if key == "rtsp_port" && p < 1024 {
                    return Err("rtsp_port: use 1024 or higher (the server does not run as root)".into());
                }
                Ok(p.to_string())
            }
            _ => Err(format!("{key}: expected a port number")),
        },
        "mqtt_host" => {
            if v.is_empty() || crate::lists::valid_host(v) {
                Ok(v.into())
            } else {
                Err("mqtt_host: expected a host name or IP address (e.g. homeassistant.local or 192.168.1.10)".into())
            }
        }
        "mqtt_password" => {
            // As typed (item 16 F6): only line breaks and NUL are refused.
            if value.len() > 200 || value.contains(['\n', '\r', '\0']) {
                Err(format!("{key}: at most 200 characters, no line breaks"))
            } else {
                Ok(value.to_string())
            }
        }
        "mqtt_user" => {
            if v.len() > 200 || v.chars().any(|c| c.is_control()) {
                Err(format!("{key}: at most 200 printable characters"))
            } else {
                Ok(v.into())
            }
        }
        "mqtt_prefix" => {
            if v.is_empty() || (v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || "_-/".contains(c)) && !v.starts_with('/')) {
                Ok(v.into())
            } else {
                Err("mqtt_prefix: letters, digits, _ - / only (default homeassistant)".into())
            }
        }
        _ => Err(format!("unknown setting {key}")),
    }
}

/// Home network, VPN or loopback (RFC 1918, CGNAT/Tailscale, link-local, ULA).
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_loopback() || v.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return is_local(IpAddr::V4(m));
            }
            let s = v.segments();
            v.is_loopback() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

pub fn md5_hex(s: &str) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

/// Digest HA1 = MD5(username:realm:password).
pub fn ha1(username: &str, password: &str) -> String {
    md5_hex(&format!("{username}:{REALM}:{password}"))
}

/// Login name from a label: lowercase letters/digits/dashes, `homeassistant` if empty.
pub fn username_from_label(label: &str) -> String {
    let mut s: String = label
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    s.truncate(32);
    if s.is_empty() { "homeassistant".into() } else { s }
}

/// Random login password: 24 characters from an unambiguous alphabet (~140 bits).
pub fn new_password() -> String {
    const A: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut b = [0u8; 24];
    rand::rng().fill(&mut b);
    b.iter().map(|x| A[*x as usize % A.len()] as char).collect()
}

/// Kick the live RTSP viewers of one login (revocation) or of all logins (`None`).
pub fn kick_logins(app: &App, login: Option<i64>) -> usize {
    let ids: Vec<u64> = app.ha.active.lock().unwrap().iter().filter(|(_, l)| login.is_none_or(|x| **l == x)).map(|(v, _)| *v).collect();
    ids.into_iter().filter(|id| app.hub.kick(*id)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses() {
        for ip in [
            "192.168.1.5",
            "10.0.0.1",
            "172.16.4.4",
            "127.0.0.1",
            "169.254.1.1",
            "100.100.1.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.0.2",
        ] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.128.0.1", "172.32.0.1", "2001:db8::1", "::ffff:1.1.1.1"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn digest_ha1_matches_rfc_example_shape() {
        // RFC 2617 example uses realm testrealm@host.com; check our formula directly.
        assert_eq!(md5_hex("Mufasa:testrealm@host.com:Circle Of Life"), "939e7578ed9e3c518a452acee763bce9");
        let (u, p) = (format!("u-{}", hex::encode(rand::random::<[u8; 4]>())), format!("p-{}", hex::encode(rand::random::<[u8; 4]>())));
        assert_eq!(ha1(&u, &p), md5_hex(&format!("{u}:TapKVM:{p}")));
    }

    #[test]
    fn usernames_and_passwords() {
        assert_eq!(username_from_label("Home Assistant"), "home-assistant");
        assert_eq!(username_from_label("  "), "homeassistant");
        assert_eq!(username_from_label("Living room / TV!"), "living-room-tv");
        let p = new_password();
        assert_eq!(p.len(), 24);
        assert_ne!(p, new_password());
    }

    #[test]
    fn settings_validation() {
        assert_eq!(validate("rtsp_enabled", "true").unwrap(), "1");
        assert_eq!(validate("rtsp_port", "8554").unwrap(), "8554");
        assert!(validate("rtsp_port", "554").is_err(), "privileged port");
        assert!(validate("mqtt_port", "0").is_err());
        assert!(validate("mqtt_host", "homeassistant.local").is_ok());
        assert!(validate("mqtt_host", "evil host\n").is_err());
        // Item 13: punctuation alone is not a host.
        for bad in [":", "-", "[]", "a..b", "-x.lan", "::::"] {
            assert!(validate("mqtt_host", bad).is_err(), "{bad}");
        }
        for ok in ["homeassistant.local", "192.168.1.10", "fd00::10", "[fd00::10]"] {
            assert!(validate("mqtt_host", ok).is_ok(), "{ok}");
        }
        assert_eq!(validate("mqtt_password", " a b ").unwrap(), " a b ");
        assert!(validate("mqtt_prefix", "/abs").is_err());
        assert!(validate("nope", "1").is_err());
    }
}
