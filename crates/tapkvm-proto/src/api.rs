//! JSON types for the REST API (`https://<host>/api/...`).
//! See `docs/PROTOCOL.md` for the endpoint list.

use serde::{Deserialize, Serialize};

/// Platform of a client device. Used for listing/managing devices in the admin GUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Linux,
    Macos,
    Windows,
    Ios,
    Android,
    Web,
    Other,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "ios") {
            Self::Ios
        } else if cfg!(target_os = "android") {
            Self::Android
        } else {
            Self::Other
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Ios => "ios",
            Self::Android => "android",
            Self::Web => "web",
            Self::Other => "other",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "linux" => Self::Linux,
            "macos" => Self::Macos,
            "windows" => Self::Windows,
            "ios" => Self::Ios,
            "android" => Self::Android,
            "web" => Self::Web,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Human-friendly name, e.g. "Jane's MacBook".
    pub name: String,
    pub platform: Platform,
}

/// `POST /api/login`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    /// 6-digit TOTP code; required when the account has two-factor enabled
    /// (the server answers 401 with `"code": "totp_required"` otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totp: Option<String>,
    /// Present for apps (creates/updates a device); absent for the web GUI.
    pub device: Option<DeviceInfo>,
    /// Web GUI: the browser's clock (unix ms). While the server's clock is not
    /// trusted, it is used to check the TOTP code and to correct the server
    /// clock after a successful admin sign-in (DECISIONS.md D40).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_time_ms: Option<i64>,
}

/// `POST /api/pair` — exchange a 6-digit pairing code for a device token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairRequest {
    pub code: String,
    pub device: DeviceInfo,
}

/// Response of `/api/login` and `/api/pair`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    /// Bearer token: send as `Authorization: Bearer <token>` or in the WSS `auth` message.
    pub token: String,
    pub user: String,
    pub role: String,
    pub device_id: Option<i64>,
    /// Unix seconds.
    pub expires: i64,
}

/// Generic error body: `{"error": "..."}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}
