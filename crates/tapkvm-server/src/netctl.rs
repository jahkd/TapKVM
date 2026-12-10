//! Messages between the unprivileged server and the root helper `tapkvm-server netd`
//! (DECISIONS.md D10), plus the async client used by the server.
//!
//! Transport: Unix socket (default `/run/tapkvm/netd.sock`, mode 0660 group `tapkvm`),
//! one JSON request line → one JSON response line, then the connection closes.
//!
//! **Streaming requests** (files, backups, diagnostics, updates):
//! * *download* kinds (`download`, `backup`, `diagnostics`): after a successful
//!   JSON response line, netd writes the raw bytes and closes the socket;
//! * *upload* kinds (`upload`, `restore`, `update`): the client sends exactly
//!   `size` raw bytes right after its request line; netd answers with one JSON
//!   line once everything is written.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Default current request for `HidGadget` (older servers don't send it).
fn default_max_ma() -> u16 {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum NetdRequest {
    /// Load (`load`) or unload a kernel module, and add it to / remove it
    /// from the boot list when `persist` (D67).
    ModuleSet {
        name: String,
        load: bool,
        persist: bool,
    },
    /// Available package updates, read-only (D67).
    PackageUpdates,
    /// Web terminal (D66): a login shell as `user` on a pseudo-terminal. The
    /// reply is a header line, then the connection carries the terminal
    /// (see `netd_term.rs` for the framing).
    Terminal {
        user: String,
        cols: u16,
        rows: u16,
    },
    /// Wi-Fi + hotspot status, cached scan results, saved networks.
    Status,
    /// Rescan for networks. In hotspot mode this briefly drops the hotspot (single radio).
    Scan,
    /// Join a network. Returns at once; progress is visible via `Status`.
    Connect {
        ssid: String,
        password: Option<String>,
    },
    /// Delete a saved network.
    Forget {
        ssid: String,
    },
    /// Change hotspot password (≥ 8 chars) and/or SSID; applied immediately if active.
    SetHotspot {
        password: Option<String>,
        ssid: Option<String>,
    },
    /// Start the hotspot now (admin action).
    StartHotspot,
    /// Create or update a network share and mount it (D55). `password` (SMB)
    /// goes only into the root-only credentials file; `None` keeps the old one.
    ShareSave {
        share: crate::shares::Share,
        password: Option<String>,
    },
    /// Unmount and remove a network share.
    ShareRemove {
        name: String,
    },
    /// Mounted?, free space, errors for the given shares.
    ShareStatus {
        names: Vec<String>,
    },
    /// Root-side facts for the compliance page (D53).
    ComplianceProbe,
    /// One compliance fix that runs as root (`lynis_install`, `lynis_scan`, `updates_on`, `wifi_unblock`).
    ComplianceFix {
        id: String,
    },
    /// Passwordless sudo on/off for one local account (validated with visudo).
    SetSudoNopasswd {
        name: String,
        on: bool,
    },
    /// Where the Linux system log is kept (D52): RAM, or the SD card with a
    /// write interval and size cap (clamped to safe limits by netd).
    SetJournal {
        on_sd: bool,
        sync_minutes: u32,
        max_mb: u32,
    },
    /// Leave hotspot mode and try saved networks now.
    StopHotspot,
    /// Unload/reload the CSI capture kernel modules (input recovery last resort).
    ReloadCaptureModules,
    Reboot,
    RestartServer,

    // ---- Linux accounts & SSH (DECISIONS.md D20)
    /// Login users (root + uid ≥ 1000) with key counts, plus effective sshd settings.
    LinuxUsers,
    CreateLinuxUser {
        name: String,
        password: Option<String>,
        sudo: bool,
    },
    DeleteLinuxUser {
        name: String,
        remove_home: bool,
    },
    SetLinuxPassword {
        name: String,
        password: String,
    },
    SshKeys {
        user: String,
    },
    AddSshKey {
        user: String,
        key: String,
    },
    RemoveSshKey {
        user: String,
        fingerprint: String,
    },
    /// Generate an ed25519 keypair in RAM; returns the private key once, then deletes it.
    SshKeygen {
        user: String,
        comment: String,
        authorize: bool,
        /// `netd_admin::GEN_KEY_TYPES` name; empty = ed25519.
        #[serde(default)]
        key_type: String,
        /// Empty = unencrypted private key. Travels only over the root-only
        /// local socket; never logged.
        #[serde(default)]
        passphrase: String,
    },
    SetSshSettings {
        password_auth: Option<bool>,
        root_login: Option<String>,
    },

    // ---- File manager, whole filesystem as root (D22, D24)
    ListDir {
        path: String,
    },
    Mkdir {
        path: String,
    },
    Rename {
        from: String,
        to: String,
    },
    Delete {
        path: String,
        recursive: bool,
    },
    /// Streamed download (a directory is sent as .tar.gz).
    Download {
        path: String,
    },
    /// Streamed upload of `size` bytes.
    Upload {
        path: String,
        size: u64,
        overwrite: bool,
    },

    // ---- Maintenance (D22)
    /// Streamed .tar.gz backup. `db_snapshot` is a consistent DB copy made by the server.
    Backup {
        db_snapshot: String,
    },
    /// Set the system clock (D40). Refused while NTP is synchronised.
    SetClock {
        unix_ms: i64,
        source: String,
    },
    /// Recompute timesyncd's NTP servers (DHCP-announced, `extra`, public pool, gateway).
    /// With `sync`, also force an immediate query (restart timesyncd) and wait up
    /// to 20 s for the kernel to report the clock synchronised.
    NtpRefresh {
        extra: Vec<String>,
        #[serde(default)]
        sync: bool,
    },
    /// Create (`enable`) or remove the USB keyboard/mouse gadget (D44);
    /// `mouse` is `absolute` or `relative`.
    HidGadget {
        enable: bool,
        mouse: String,
        /// USB link speed (absent from older servers = full).
        #[serde(default)]
        speed: crate::netd_kvm::UsbSpeed,
        /// The board is powered through this USB cable (bus-powered).
        #[serde(default)]
        bus_powered: bool,
        /// Current to request from the host, mA (absent = 100).
        #[serde(default = "default_max_ma")]
        max_ma: u16,
    },
    /// Scheduled backup (G9): write a .tar.gz into `dir` and keep the newest `keep`.
    BackupToDir {
        db_snapshot: String,
        dir: String,
        keep: usize,
    },
    /// Upload of a backup archive (`size` bytes); applied asynchronously, the server restarts.
    Restore {
        size: u64,
    },
    /// Streamed diagnostics .tar.gz; `extra` = optional file (e.g. RAM event dump) to include.
    Diagnostics {
        extra: Option<String>,
    },
    /// Upload of a new `tapkvm-server` binary; verified, installed with rollback.
    Update {
        size: u64,
    },
}

impl NetdRequest {
    pub fn upload_size(&self) -> Option<u64> {
        match self {
            Self::Upload { size, .. } | Self::Restore { size } | Self::Update { size } => Some(*size),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetdResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub data: serde_json::Value,
}

impl NetdResponse {
    pub fn ok(data: serde_json::Value) -> Self {
        Self { ok: true, error: None, data }
    }
    pub fn err(e: impl ToString) -> Self {
        Self { ok: false, error: Some(e.to_string()), data: serde_json::Value::Null }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub saved: bool,
}

#[derive(Clone)]
pub struct NetdClient {
    path: String,
}

impl NetdClient {
    pub fn new(path: &str) -> Self {
        Self { path: path.to_string() }
    }

    pub fn enabled(&self) -> bool {
        !self.path.is_empty()
    }

    /// How long a request may take. Backups to a slow USB stick get the same
    /// budget as netd's own `tar` timeout (5 min), so the server never gives up
    /// (and deletes the DB snapshot) while netd is still reading it.
    fn timeout_for(req: &NetdRequest) -> Duration {
        match req {
            NetdRequest::BackupToDir { .. } => Duration::from_secs(330),
            _ => Duration::from_secs(90),
        }
    }

    #[cfg(unix)]
    pub async fn request(&self, req: &NetdRequest) -> anyhow::Result<NetdResponse> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        anyhow::ensure!(
            self.enabled(),
            "the system helper (tapkvm-netd) is not configured (network.netd_socket is empty): Wi-Fi, files, SSH, backups and the clock are unavailable"
        );
        let fut = async {
            let mut s = tokio::net::UnixStream::connect(&self.path)
                .await
                .map_err(|e| anyhow::anyhow!("cannot reach tapkvm-netd at {}: {e} (is tapkvm-netd.service running?)", self.path))?;
            let mut line = serde_json::to_string(req)?;
            line.push('\n');
            s.write_all(line.as_bytes()).await?;
            let mut r = BufReader::new(s);
            let mut out = String::new();
            r.read_line(&mut out).await?;
            Ok::<_, anyhow::Error>(serde_json::from_str::<NetdResponse>(&out)?)
        };
        tokio::time::timeout(Self::timeout_for(req), fut).await.map_err(|_| anyhow::anyhow!("tapkvm-netd timed out"))?
    }

    #[cfg(not(unix))]
    pub async fn request(&self, _req: &NetdRequest) -> anyhow::Result<NetdResponse> {
        anyhow::bail!("Wi-Fi management is only available on Linux")
    }

    #[cfg(unix)]
    async fn connect_send(&self, req: &NetdRequest) -> anyhow::Result<tokio::net::UnixStream> {
        use tokio::io::AsyncWriteExt;
        anyhow::ensure!(
            self.enabled(),
            "the system helper (tapkvm-netd) is not configured (network.netd_socket is empty): Wi-Fi, files, SSH, backups and the clock are unavailable"
        );
        let mut s = tokio::net::UnixStream::connect(&self.path)
            .await
            .map_err(|e| anyhow::anyhow!("cannot reach tapkvm-netd at {}: {e} (is tapkvm-netd.service running?)", self.path))?;
        let mut line = serde_json::to_string(req)?;
        line.push('\n');
        s.write_all(line.as_bytes()).await?;
        Ok(s)
    }

    /// Open a web terminal (D66). Returns the connection after a good header.
    #[cfg(unix)]
    pub async fn terminal(&self, user: &str, cols: u16, rows: u16) -> anyhow::Result<tokio::net::UnixStream> {
        use tokio::io::AsyncReadExt;
        let mut s = self.connect_send(&NetdRequest::Terminal { user: user.into(), cols, rows }).await?;
        // Read the header byte by byte: what follows belongs to the terminal.
        let mut line = Vec::new();
        let read = async {
            loop {
                let b = s.read_u8().await?;
                if b == b'\n' || line.len() > 4096 {
                    break;
                }
                line.push(b);
            }
            Ok::<_, anyhow::Error>(())
        };
        tokio::time::timeout(Duration::from_secs(15), read).await??;
        let h: serde_json::Value = serde_json::from_slice(&line)?;
        if h["ok"] != true {
            anyhow::bail!("{}", h["error"].as_str().unwrap_or("the system helper refused the terminal"));
        }
        Ok(s)
    }

    /// Streaming download: returns the JSON header and a reader for the raw bytes.
    #[cfg(unix)]
    pub async fn download(&self, req: &NetdRequest) -> anyhow::Result<(NetdResponse, impl tokio::io::AsyncRead + Unpin + Send + 'static)> {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let s = self.connect_send(req).await?;
        let mut r = BufReader::new(s);
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(120), r.read_line(&mut line)).await??;
        Ok((serde_json::from_str(&line)?, r))
    }

    /// Streaming upload: sends `body` (exactly the size given in the request) and returns the reply.
    #[cfg(unix)]
    pub async fn upload<S, E>(&self, req: &NetdRequest, mut body: S) -> anyhow::Result<NetdResponse>
    where
        S: futures_util::Stream<Item = Result<bytes::Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        use futures_util::StreamExt;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let want = req.upload_size().unwrap_or(0);
        let mut s = self.connect_send(req).await?;
        let mut sent = 0u64;
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|e| anyhow::anyhow!("upload interrupted: {e}"))?;
            sent += chunk.len() as u64;
            anyhow::ensure!(sent <= want, "upload larger than announced size");
            s.write_all(&chunk).await?;
        }
        anyhow::ensure!(sent == want, "upload incomplete ({sent} of {want} bytes)");
        s.flush().await?;
        let mut r = BufReader::new(s);
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(300), r.read_line(&mut line)).await??;
        Ok(serde_json::from_str(&line)?)
    }
}
