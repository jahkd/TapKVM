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
#[cfg(unix)]
use std::time::Duration;

/// Default current request for `HidGadget` (older servers don't send it).
fn default_max_ma() -> u16 {
    100
}

/// A Cloudflare tunnel token on its way to the root helper (D159): never printed,
/// logged or shown again.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Token(pub String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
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
    /// Could the system updates run now (D197)? Changes nothing. Answer: `system_updates::Start`.
    SystemUpdatesCheck,
    /// Start them in the background. Answer: `system_updates::Start`.
    SystemUpdatesStart,
    /// The last run, or the one that works now. Answer: `system_updates::Status`.
    SystemUpdatesStatus,
    /// The log of a run (`None`: the last one). Answer: `system_updates::Log`.
    SystemUpdatesLog {
        #[serde(default)]
        id: Option<i64>,
    },
    /// The system's own automatic updates. Answer: `system_updates::SecurityUpdates`.
    SecurityUpdatesStatus,
    /// Is a restart of the device needed? Answer: `system_updates::RestartNeed`.
    RestartNeed,
    /// Restart the device although the system updates run (an accepted risk).
    /// `reboot` is refused then, with the code `reboot.updates`.
    RebootDuringUpdates,
    /// Available package updates, read-only (D67).
    PackageUpdates {
        /// Refresh the package lists first (the daily job, D100).
        #[serde(default)]
        refresh: bool,
    },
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
    /// `hidden`: the network doesn't broadcast its name, so it is joined by name.
    Connect {
        ssid: String,
        password: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hidden: bool,
    },
    /// Delete a saved network.
    Forget {
        ssid: String,
    },
    /// Change hotspot password (≥ 8 chars) and/or SSID; applied immediately if active.
    /// `reset_ssid`: drop the saved name, so the default (prefix + MAC) is used again.
    SetHotspot {
        password: Option<String>,
        ssid: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reset_ssid: bool,
    },
    /// Start the hotspot now (admin action).
    StartHotspot,
    /// Create or update a network share and mount it (D55). `password` (SMB)
    /// goes only into the root-only credentials file; `None` keeps the old one.
    ShareSave {
        share: crate::shares::Share,
        password: Option<String>,
    },
    /// Remove every TapKVM network share except these (after a restore, D92).
    SharesKeep {
        names: Vec<String>,
    },
    /// Unmount and remove a network share.
    ShareRemove {
        name: String,
    },
    /// Mounted?, free space, errors for the given shares.
    ShareStatus {
        names: Vec<String>,
    },
    /// The whole Lynis report for the results page (D99).
    LynisReport {
        /// A kept report (scan time); None = the newest.
        #[serde(default)]
        id: Option<i64>,
    },
    /// Which of these ports firewalld or ufw blocks (G10).
    FirewallOthers {
        ports: Vec<(u16, String)>,
    },
    /// Open these ports in firewalld or ufw (the security check's Fix, G10).
    FirewallOthersOpen {
        ports: Vec<(u16, String)>,
    },
    /// Disk and system health: SMART, eMMC wear, I/O errors, read-only mounts (D103).
    HealthProbe,
    /// Read the disk with the system on it, slowly, from byte `from` (D223).
    DiskReadTest {
        from: u64,
    },
    /// Write the (NTP-synchronised) system time to a hardware clock, `rtcN` (D135).
    RtcWrite {
        device: String,
    },
    /// Re-apply hardening items (D102) that are no longer in place.
    HardeningReapply {
        ids: Vec<String>,
    },
    /// Install or update the official Lynis, signature checked (D101).
    LynisUpdate,
    /// Remote access through Cloudflare (D159, `netd_tunnel.rs`): `on` (with the
    /// token), `off`, `status`, `update` (the daily job).
    Tunnel {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<Token>,
    },
    /// Delete a kept Lynis report (D101).
    LynisDelete {
        id: i64,
    },
    /// USB drives and their filesystems (D97).
    UsbList,
    /// Mount a USB filesystem for TapKVM (by its UUID), now and at every plug-in.
    UsbAdd {
        uuid: String,
    },
    /// Unmount a USB drive and forget it (`id` from [`crate::usb_storage::id_for`]).
    UsbRemove {
        id: String,
    },
    /// Create a recordings/backup folder inside a storage location (D97).
    StorageDir {
        path: String,
    },
    /// Root-side facts for the compliance page (D53).
    ComplianceProbe,
    /// fail2ban, needrestart, apt-listbugs, libpam-tmpdir: supported, installed, mode (D119).
    ToolsStatus,
    /// Remove one of those tools and TapKVM's file for it (D119).
    ToolRemove {
        tool: String,
    },
    /// fail2ban jails, bans and limits (D119).
    Fail2banStatus,
    /// Lift one ban (D119).
    Fail2banUnban {
        jail: String,
        ip: String,
    },
    /// New fail2ban limits (D119).
    Fail2banSettings {
        limits: crate::netd_tools::F2b,
    },
    /// What only root can read for the hardware inventory: memory modules and
    /// a PC's serial number, from SMBIOS (D122). Read-only.
    HardwareRoot,
    /// A digest of the serial number of the device, which only root can read on a PC (D193).
    /// The number itself is not in the answer. Read-only.
    DeviceDigest,
    /// Services still running old libraries, kernel and microcode state (D119).
    NeedrestartStatus,
    /// Restart one listed service; TapKVM and the network stack are refused (D119).
    NeedrestartRestart {
        service: String,
    },
    /// needrestart after upgrades: `l` list only, `a` restart automatically (D119).
    NeedrestartMode {
        mode: String,
    },
    /// Start a check of pending updates against Debian's bug tracker (D119).
    ListbugsCheck,
    /// The last such check (D119).
    ListbugsResult,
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
    /// Wi-Fi on, only for the setup hotspot, or off. Bluetooth on or off (D220).
    SetRadio {
        #[serde(default)]
        wifi: Option<crate::netd_compliance::WifiChoice>,
        #[serde(default)]
        bluetooth: Option<bool>,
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
    /// The part of a file a `Range` header asks for, to show it in the
    /// browser (item 9): a header `{name, size, plan}` then the bytes.
    FileView {
        path: String,
        #[serde(default)]
        range: Option<String>,
    },
    /// Streamed upload of `size` bytes.
    Upload {
        path: String,
        size: u64,
        overwrite: bool,
    },

    // ---- Maintenance (D22)
    /// Stream one backup from the backup list (D107), as stored.
    BackupFetch {
        dir: String,
        name: String,
    },
    /// The backups in `dir`, with their readable manifests and the key status.
    BackupList {
        dir: String,
    },
    BackupDelete {
        dir: String,
        name: String,
    },
    /// Upload of a backup file (`size` bytes) into the backup folder `dir`,
    /// added to the list (D112).
    BackupUpload {
        size: u64,
        dir: String,
    },
    /// Restore a backup from the list (the server restarts).
    BackupRestoreFile {
        dir: String,
        name: String,
        #[serde(default)]
        passphrase: Option<String>,
    },
    /// Apply a prepared restore (D108): `token` from the preparation,
    /// `identity` "keep" (this device's accounts) or "backup".
    RestoreApply {
        token: String,
        identity: String,
    },
    /// Set (`Some`) or remove (`None`) the backup recovery passphrase.
    BackupRecovery {
        passphrase: Option<String>,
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
    /// Let the server open a serial keyboard/mouse adapter's port (D72): that
    /// one device node gets group `tapkvm`, mode 0660.
    SerialGrant {
        port: String,
    },
    /// Power control (D75): hold a GPIO line active for `ms` (a button press
    /// through an optocoupler), then let go.
    GpioPulse {
        chip: String,
        line: u32,
        #[serde(default)]
        active_low: bool,
        ms: u32,
    },
    /// Power control (D75): read a GPIO input (the source's power LED).
    /// `chip` may be a label (D134); `bias`: "", pull-up, pull-down, none.
    GpioRead {
        chip: String,
        line: u32,
        #[serde(default)]
        active_low: bool,
        #[serde(default)]
        bias: String,
    },
    /// The board's GPIO chips and lines, for the settings page (D134).
    GpioList,
    /// Firewall (D84): apply the rules (or remove them, `enabled: false`).
    /// With `confirm_secs > 0` the helper goes back to the previous rules
    /// unless `FirewallConfirm` arrives in time.
    FirewallApply {
        enabled: bool,
        plan: crate::firewall::Plan,
        #[serde(default)]
        confirm_secs: u64,
    },
    /// Keep the firewall change that is waiting.
    FirewallConfirm,
    /// Is the firewall in force, what is applied, is a change waiting.
    FirewallStatus,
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
        /// Add the empty virtual-media drive (D74; absent from older servers = no).
        #[serde(default)]
        media: bool,
    },
    /// Virtual media (D74): put the image called `image` (a file name in the
    /// media folder) behind the gadget's drive, or eject (`image` absent).
    MediaSet {
        #[serde(default)]
        image: Option<String>,
        #[serde(default)]
        cdrom: bool,
        #[serde(default)]
        read_only: bool,
    },
    /// Write an encrypted backup into `dir` (D107). `kind` "scheduled" (the
    /// default; old scheduled ones are pruned, `keep`) or "manual" (kept).
    BackupToDir {
        db_snapshot: String,
        dir: String,
        keep: usize,
        #[serde(default = "scheduled_kind")]
        kind: String,
    },
    /// Upload of a backup (`size` bytes; encrypted, or an older plain archive);
    /// applied asynchronously, the server restarts.
    Restore {
        size: u64,
        #[serde(default)]
        passphrase: Option<String>,
    },
    /// Streamed diagnostics .tar.gz; `extra` = optional file (e.g. RAM event dump) to include.
    Diagnostics {
        extra: Option<String>,
    },
    /// Upload of a signed update package (.tapkvmpkg, D89): checked, unpacked into
    /// a new release and applied by its own job, with rollback. `db_snapshot`
    /// is a fresh copy of the database in the server's runtime folder.
    UpdateApply {
        size: u64,
        db_snapshot: String,
        /// An older version than the running one (accepted risk, D142).
        #[serde(default)]
        allow_downgrade: bool,
        /// A package manager looks after this install (accepted risk, D142).
        #[serde(default)]
        allow_package_managed: bool,
    },
    /// What the last update did, the installed and previous release, the log.
    UpdateStatus,
    /// The step of the long action the helper is in, if any (the bell, D161).
    Progress,
    /// Go back to the previous release (and its database copy).
    UpdateRollback,
    /// What the newest GitHub release of `repo` offers this device (D133).
    UpdateGithubCheck {
        repo: String,
    },
    /// Download the newest GitHub release's package for this device and apply
    /// it like an uploaded one (signature and all, D89/D133).
    UpdateGithubInstall {
        repo: String,
        db_snapshot: String,
        /// A package manager looks after this install (accepted risk, D142).
        #[serde(default)]
        allow_package_managed: bool,
        /// Install the release that runs again (D163); never an older one.
        #[serde(default)]
        reinstall: bool,
    },
}

impl NetdRequest {
    #[cfg(unix)]
    pub fn upload_size(&self) -> Option<u64> {
        match self {
            Self::Upload { size, .. } | Self::Restore { size, .. } | Self::BackupUpload { size, .. } | Self::UpdateApply { size, .. } => {
                Some(*size)
            }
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
    #[cfg(unix)]
    pub fn ok(data: serde_json::Value) -> Self {
        Self { ok: true, error: None, data }
    }
    #[cfg(unix)]
    pub fn err(e: impl ToString) -> Self {
        Self { ok: false, error: Some(e.to_string()), data: serde_json::Value::Null }
    }
}

#[cfg(unix)]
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

/// The read test of the system disk stops after this time, and the next one goes on there.
pub const DISK_READ_SECS: u64 = 3600;

/// Time limits of slow programs in the helper, in seconds. The helper runs the
/// programs with them, and [`NetdClient::timeout_for`] waits longer than that:
/// with two separate numbers, the server stopped waiting for work that the
/// helper still did.
pub const PACKAGE_LISTS_SECS: u64 = 600;
pub const PACKAGE_QUERY_SECS: u64 = 120;
pub const SSH_KEYGEN_SECS: u64 = 300;
/// One download of the Lynis update (the tags, the release, its signature).
pub const LYNIS_DOWNLOAD_SECS: u64 = 120;

impl NetdClient {
    pub fn new(path: &str) -> Self {
        Self { path: path.to_string() }
    }

    pub fn enabled(&self) -> bool {
        !self.path.is_empty()
    }

    #[cfg(unix)]
    /// How long a request may take. Backups to a slow USB stick get the same
    /// budget as netd's own `tar` timeout (5 min), so the server never gives up
    /// (and deletes the DB snapshot) while netd is still reading it.
    fn timeout_for(req: &NetdRequest) -> Duration {
        match req {
            NetdRequest::BackupToDir { .. } | NetdRequest::BackupRestoreFile { .. } => Duration::from_secs(330),
            // D119: needrestart scans every process (up to 2 min on a Pi Zero); a removal waits for apt's lock.
            NetdRequest::NeedrestartStatus | NetdRequest::NeedrestartRestart { .. } | NetdRequest::Fail2banSettings { .. } => {
                Duration::from_secs(270)
            }
            NetdRequest::ToolRemove { .. } => Duration::from_secs(660),
            // Longer than the programs of the helper may run (the constants above).
            NetdRequest::PackageUpdates { refresh: true } => Duration::from_secs(PACKAGE_LISTS_SECS + PACKAGE_QUERY_SECS + 30),
            NetdRequest::PackageUpdates { refresh: false } => Duration::from_secs(PACKAGE_QUERY_SECS + 30),
            // systemd answers in seconds; a small board also reads its package lists for the release.
            NetdRequest::SystemUpdatesStart | NetdRequest::SystemUpdatesCheck => Duration::from_secs(120),
            NetdRequest::SshKeygen { .. } => Duration::from_secs(SSH_KEYGEN_SECS + 30),
            // Then the check of the signature and the unpacking.
            NetdRequest::LynisUpdate => Duration::from_secs(3 * LYNIS_DOWNLOAD_SECS + 120),
            // Putting back a removed package means installing it; several on a small board take minutes.
            NetdRequest::HardeningReapply { .. } => Duration::from_secs(1800),
            // A package over a slow Wi-Fi link, then checking and unpacking it.
            NetdRequest::UpdateGithubInstall { .. } => Duration::from_secs(1900),
            // cloudflared (about 40 MB) over a slow link, then a minute to connect and one to roll back (D159).
            NetdRequest::Tunnel { .. } => Duration::from_secs(1200),
            NetdRequest::DiskReadTest { .. } => Duration::from_secs(DISK_READ_SECS + 300),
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

    /// Other systems: no root helper, so no web terminal.
    #[cfg(not(unix))]
    pub async fn terminal(&self, _user: &str, _cols: u16, _rows: u16) -> anyhow::Result<tokio::net::TcpStream> {
        anyhow::bail!("the web terminal needs the Linux system helper")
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

/// The default kind of a `BackupToDir` request (older servers sent none).
fn scheduled_kind() -> String {
    "scheduled".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The request names are the wire protocol between the server and the
    /// root helper. A server and a helper from different builds talk to each
    /// other during an update, so a renamed request is a broken update.
    #[test]
    fn request_names_on_the_wire_are_stable() {
        let wire = |r: &NetdRequest| serde_json::to_value(r).unwrap();
        assert_eq!(wire(&NetdRequest::Status), json!({ "cmd": "status" }));
        assert_eq!(
            wire(&NetdRequest::Connect { ssid: "Home".into(), password: None, hidden: false }),
            json!({ "cmd": "connect", "ssid": "Home", "password": null })
        );
        assert_eq!(
            wire(&NetdRequest::ModuleSet { name: "i2c_dev".into(), load: true, persist: false }),
            json!({ "cmd": "module_set", "name": "i2c_dev", "load": true, "persist": false })
        );
        assert_eq!(
            wire(&NetdRequest::Terminal { user: "pi".into(), cols: 80, rows: 24 }),
            json!({ "cmd": "terminal", "user": "pi", "cols": 80, "rows": 24 })
        );
        assert_eq!(wire(&NetdRequest::ComplianceProbe), json!({ "cmd": "compliance_probe" }));
    }

    #[test]
    fn unknown_or_malformed_requests_are_rejected() {
        assert!(serde_json::from_value::<NetdRequest>(json!({ "cmd": "run_shell", "cmd": "id" })).is_err(), "no such request");
        assert!(serde_json::from_value::<NetdRequest>(json!({ "cmd": "connect" })).is_err(), "missing field");
        assert!(serde_json::from_value::<NetdRequest>(json!({ "ssid": "x" })).is_err(), "no request name");
    }

    /// An older server doesn't send the newer gadget fields: they default.
    #[test]
    fn older_servers_still_parse() {
        let r: NetdRequest = serde_json::from_value(json!({ "cmd": "hid_gadget", "enable": true, "mouse": "relative" })).unwrap();
        match r {
            NetdRequest::HidGadget { enable, mouse, bus_powered, max_ma, .. } => {
                assert!(enable && mouse == "relative" && !bus_powered);
                assert_eq!(max_ma, default_max_ma());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn upload_sizes_and_time_budgets() {
        assert_eq!(NetdRequest::Restore { size: 42, passphrase: None }.upload_size(), Some(42));
        assert_eq!(
            NetdRequest::UpdateApply { size: 7, db_snapshot: String::new(), allow_downgrade: false, allow_package_managed: false }
                .upload_size(),
            Some(7)
        );
        assert_eq!(NetdRequest::Status.upload_size(), None);
        assert!(
            NetdClient::timeout_for(&NetdRequest::Status)
                < NetdClient::timeout_for(&NetdRequest::BackupToDir {
                    db_snapshot: String::new(),
                    dir: "/mnt/usb".into(),
                    keep: 3,
                    kind: "scheduled".into()
                })
        );
    }

    /// A daily package check failed with "tapkvm-netd timed out" on a busy box:
    /// the helper may take 12 minutes, and the server stopped after 90 seconds.
    #[test]
    fn the_server_waits_longer_than_the_helper_works() {
        let waits = |r: NetdRequest| NetdClient::timeout_for(&r).as_secs();
        assert!(waits(NetdRequest::PackageUpdates { refresh: true }) > PACKAGE_LISTS_SECS + PACKAGE_QUERY_SECS);
        assert!(waits(NetdRequest::PackageUpdates { refresh: false }) > PACKAGE_QUERY_SECS);
        assert!(waits(NetdRequest::LynisUpdate) > 3 * LYNIS_DOWNLOAD_SECS);
        let keygen = NetdRequest::SshKeygen {
            user: "pi".into(),
            comment: String::new(),
            authorize: false,
            key_type: "rsa".into(),
            passphrase: String::new(),
        };
        assert!(waits(keygen) > SSH_KEYGEN_SECS);
        assert_eq!(waits(NetdRequest::Status), 90, "a quick request still fails soon");
    }

    #[test]
    fn answers_and_the_off_switch() {
        let ok = NetdResponse::ok(json!({ "a": 1 }));
        assert!(ok.ok && ok.error.is_none() && ok.data["a"] == 1);
        let e = NetdResponse::err("no such thing");
        assert!(!e.ok && e.error.as_deref() == Some("no such thing"));
        assert!(!NetdClient::new("").enabled(), "empty socket path = no helper (development PC)");
        assert!(NetdClient::new("/run/tapkvm/netd.sock").enabled());
    }

    /// With no helper configured every request fails cleanly (the API turns
    /// that into 503), never hangs.
    #[tokio::test]
    async fn requests_without_a_helper_fail_fast() {
        let c = NetdClient::new("/nonexistent/tapkvm-netd.sock");
        let t = std::time::Instant::now();
        assert!(c.request(&NetdRequest::Status).await.is_err());
        assert!(c.terminal("root", 80, 24).await.is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
