//! Hardware trust (D135): the TPM that seals the device key, the
//! battery-backed clock, and the CPU's crypto instructions.
//!
//! Board-, OS- and CPU-agnostic: everything is found at run time (sysfs on
//! Linux; nothing on other systems), and a device without any of it runs in
//! software mode without a single warning. Only hardware that was used
//! before and is now gone or different is a problem, and then the server
//! **fails closed**: the secrets stay locked, it never falls back to a
//! software key or plain text, and it says how to recover.

pub mod rtc;
pub mod tpm;
mod tpm_sys;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;
use tpm::{Blob, Sealer};

pub const TPM_MARKER: &str = "tpm-bound.json";
pub const SEALED_KEY: &str = "secrets.key.tpm";
/// The files a factory reset removes from the data folder, besides the database. The
/// certificate and its key too: the apps know a box by them, so a reset box must be a new one.
pub const RESET_FILES: &[&str] = &[
    crate::secretbox::KEY_FILE,
    SEALED_KEY,
    TPM_MARKER,
    rtc::MARKER_FILE,
    "cert.pem",
    "key.pem",
    "cert.self.pem",
    "key.self.pem",
    "cert.pem.new",
    "key.pem.new",
    "cert.pem.damaged",
    "key.pem.damaged",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TpmMarker {
    pub manufacturer: String,
    pub version_major: u32,
    pub fingerprint: String,
    pub device: String,
    pub bound_at: i64,
}

/// How the device key is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyMode {
    /// A key file readable only by TapKVM (no TPM, or never bound to one).
    Software,
    /// Sealed by the TPM; no key file on disk.
    Tpm,
    /// Bound to a TPM that is gone, different, cleared or refuses: locked.
    Mismatch,
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyStatus {
    pub mode: KeyMode,
    pub tpm: Option<tpm::Detected>,
    pub marker: Option<TpmMarker>,
    /// Mismatch: what is wrong and what to do.
    pub problem: Option<String>,
    /// Software mode with a TPM present: why it isn't used (not an error).
    pub note: Option<String>,
}

/// Something for the audit trail, once the database is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub action: &'static str,
    pub detail: String,
    pub result: &'static str,
}

fn ev(action: &'static str, detail: impl Into<String>, result: &'static str) -> Event {
    Event { action, detail: detail.into(), result }
}

pub const RECOVERY: &str = "Put the original TPM back (or undo the TPM clear in the firmware settings), or restore an encrypted backup (System → Storage & backup → Backups, or the root command line), or factory-reset this device: `sudo systemctl stop tapkvm-server && sudo tapkvm-server factory-reset --yes`, then `sudo tapkvm-server init`.";

fn mismatch(tpm: Option<tpm::Detected>, marker: Option<TpmMarker>, why: String, events: &mut Vec<Event>) -> (Option<[u8; 32]>, KeyStatus) {
    let problem = format!("TPM hardware mismatch, recovery required: {why}. {RECOVERY}");
    events.push(ev("security.tpm_mismatch", why, "failed"));
    (None, KeyStatus { mode: KeyMode::Mismatch, tpm, marker, problem: Some(problem), note: None })
}

fn parse_key(t: &[u8]) -> Result<[u8; 32]> {
    let s = std::str::from_utf8(t)?;
    let v = hex::decode(s.trim())?;
    v.try_into().map_err(|_| anyhow!("not 32 bytes"))
}

/// The device key for `dir`, from the TPM, the key file, or new (D135).
/// `sealer`: the TPM, when one is present and could be opened; `open_error`:
/// why a present TPM couldn't be opened. Errors only for a damaged key file
/// in software mode; every TPM problem is a [`KeyMode::Mismatch`] status.
///
/// `may_bind`: only the service (`serve`) seals or re-seals the key (D140).
/// A command run as root can open a TPM the service account can't; a key it
/// sealed would lock the service out. Other commands use a sealed key but
/// never create, replace or remove one.
#[allow(clippy::too_many_arguments)]
pub fn load_device_key(
    dir: &Path,
    detected: Option<tpm::Detected>,
    mut sealer: Option<&mut dyn Sealer>,
    open_error: Option<String>,
    may_bind: bool,
    now: i64,
    events: &mut Vec<Event>,
) -> Result<(Option<[u8; 32]>, KeyStatus)> {
    let plain_path = dir.join(crate::secretbox::KEY_FILE);
    let blob_path = dir.join(SEALED_KEY);
    let marker_path = dir.join(TPM_MARKER);
    let marker_raw = std::fs::read(&marker_path).ok();
    let marker: Option<TpmMarker> = marker_raw.as_ref().and_then(|b| serde_json::from_slice(b).ok());
    let plain = std::fs::read(&plain_path).ok();
    let status = |mode, marker, note: Option<String>| KeyStatus { mode, tpm: detected.clone(), marker, problem: None, note };

    // A power cut while binding (D141): the sealed key was written, the
    // record not yet, and the key file is still there (it is removed only
    // after both). The key file is the key then: bind it again, keeping the
    // stale sealed key aside. If that stale blob unseals to a different key,
    // which of the two is the real one can't be told: fail closed below.
    let mut blob_present = blob_path.exists();
    if marker_raw.is_none()
        && blob_present
        && let Some(key) = plain.as_deref().and_then(|p| parse_key(p).ok())
    {
        let stale = std::fs::read_to_string(&blob_path).map_err(anyhow::Error::from).and_then(|t| Blob::parse(&t));
        let other_key = match (sealer.as_deref_mut(), stale) {
            (Some(s), Ok(b)) => s.unseal(&b).ok().is_some_and(|k| k.as_slice() != key),
            _ => false,
        };
        if !other_key {
            if may_bind && sealer.is_some() {
                let aside = dir.join(format!("{SEALED_KEY}.stale-{now}"));
                std::fs::rename(&blob_path, &aside).with_context(|| format!("moving the stale {SEALED_KEY} aside"))?;
                events.push(ev(
                    "security.tpm_stale_blob",
                    format!("an interrupted binding: the stale sealed key is kept as {}", aside.display()),
                    "ok",
                ));
                blob_present = false;
            } else {
                // Root commands leave it for the service (D140); without a
                // usable TPM it can't be finished: the files stay as they are.
                return Ok((
                    Some(key),
                    status(KeyMode::Software, None, Some("an interrupted TPM binding waits for the service and its TPM".into())),
                ));
            }
        }
    }

    // Fail closed when the binding record is damaged or gone but a sealed key
    // exists: that key may be the only copy of the device key, so a new key
    // is never made and the sealed one is never replaced (the secrets
    // encrypted with it would be lost for good). Recovery: the original TPM's
    // record from a backup, a restore, or a factory reset.
    if marker.is_none() && (marker_raw.is_some() || blob_present) {
        let why = if marker_raw.is_some() {
            format!("the TPM binding record ({TPM_MARKER}) is damaged")
        } else {
            format!("a TPM-sealed key ({SEALED_KEY}) is present without its binding record ({TPM_MARKER})")
        };
        return Ok(mismatch(detected, None, why, events));
    }

    // Bind to the TPM: seal, record, and only then remove the key file.
    let bind = |s: &mut dyn Sealer, key: &[u8; 32], events: &mut Vec<Event>, action: &'static str| -> Result<TpmMarker> {
        let manufacturer = s.manufacturer().unwrap_or_default();
        let fingerprint = s.fingerprint()?;
        let blob = s.seal(key)?;
        anyhow::ensure!(s.unseal(&blob)?.as_slice() == key, "the TPM gave back a different key");
        let d = detected.as_ref();
        let m = TpmMarker {
            manufacturer,
            version_major: d.map(|d| d.version_major).unwrap_or(2),
            fingerprint,
            device: d.map(|d| d.device.display().to_string()).unwrap_or_default(),
            bound_at: now,
        };
        crate::secretbox::write_private_replace(&blob_path, &blob.to_text())?;
        crate::secretbox::write_private_replace(&marker_path, &serde_json::to_string_pretty(&m)?)?;
        std::fs::remove_file(&plain_path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
        events.push(ev(
            action,
            format!("{} TPM {}, key {}", m.manufacturer, m.version_major, &m.fingerprint[..8.min(m.fingerprint.len())]),
            "ok",
        ));
        Ok(m)
    };

    match (marker, sealer) {
        // Bound before.
        (Some(m), sealer) => {
            if let Some(p) = plain {
                // A key file next to a binding: a restore put it there (or a
                // crash came between sealing and removing it). Seal it to the
                // TPM present now; without one, a restore is the admin's
                // explicit recovery: unbind and say so.
                let key = parse_key(&p).context("the restored device key is damaged")?;
                if !may_bind {
                    // Left for the service to seal (or unbind) when it starts.
                    return Ok((
                        Some(key),
                        status(KeyMode::Software, Some(m), Some("a restored key waits for the service to seal it".into())),
                    ));
                }
                return Ok(match sealer {
                    Some(s) => match bind(s, &key, events, "security.tpm_rebound") {
                        Ok(m2) => (Some(key), status(KeyMode::Tpm, Some(m2), None)),
                        Err(e) => {
                            return Ok(mismatch(detected, Some(m), format!("the restored key could not be sealed: {e:#}"), events));
                        }
                    },
                    None => {
                        let _ = std::fs::remove_file(&blob_path);
                        let _ = std::fs::remove_file(&marker_path);
                        events.push(ev("security.tpm_unbound", "a restored device key on hardware without a usable TPM", "ok"));
                        (Some(key), status(KeyMode::Software, None, None))
                    }
                });
            }
            let Some(s) = sealer else {
                let why = match (&detected, open_error) {
                    (Some(_), Some(e)) => format!("the TPM cannot be opened ({e})"),
                    _ => format!("this device was bound to a TPM ({} {}) and none is present now", m.manufacturer, m.device),
                };
                return Ok(mismatch(detected, Some(m), why, events));
            };
            let fp = match s.fingerprint() {
                Ok(f) => f,
                Err(e) => return Ok(mismatch(detected, Some(m), format!("the TPM does not answer: {e:#}"), events)),
            };
            if fp != m.fingerprint {
                return Ok(mismatch(detected, Some(m), "a different or cleared TPM is present".into(), events));
            }
            let blob = match std::fs::read_to_string(&blob_path).map_err(anyhow::Error::from).and_then(|t| Blob::parse(&t)) {
                Ok(b) => b,
                Err(e) => return Ok(mismatch(detected, Some(m), format!("the sealed key is missing or damaged ({e:#})"), events)),
            };
            match s.unseal(&blob).and_then(|k| <[u8; 32]>::try_from(k.as_slice()).map_err(|_| anyhow!("wrong key size"))) {
                Ok(k) => Ok((Some(k), status(KeyMode::Tpm, Some(m), None))),
                Err(e) => Ok(mismatch(detected, Some(m), format!("the TPM refused to unseal the key: {e:#}"), events)),
            }
        }
        // Never bound.
        (None, mut sealer) => {
            let key = match plain {
                Some(p) => parse_key(&p).with_context(|| format!("{} is damaged", plain_path.display()))?,
                None => {
                    let mut k = [0u8; 32];
                    rand::fill(&mut k);
                    // The TPM's generator mixed in: the key is as good as the better of the two.
                    if let Some(Ok(t)) = sealer.as_mut().map(|s| s.random(32)) {
                        k.iter_mut().zip(t).for_each(|(a, b)| *a ^= b);
                    }
                    crate::secretbox::write_private_replace(&plain_path, &hex::encode(k))?;
                    k
                }
            };
            Ok(match sealer.filter(|_| may_bind) {
                Some(s) => match bind(s, &key, events, "security.tpm_bound") {
                    Ok(m) => (Some(key), status(KeyMode::Tpm, Some(m), None)),
                    Err(e) => {
                        let _ = std::fs::remove_file(&blob_path);
                        let _ = std::fs::remove_file(&marker_path);
                        (Some(key), status(KeyMode::Software, None, Some(format!("a TPM is present but could not seal the key: {e:#}"))))
                    }
                },
                None if !may_bind => (Some(key), status(KeyMode::Software, None, None)),
                None => {
                    let note = detected.is_some().then(|| {
                        format!(
                            "a TPM is present but TapKVM cannot use it ({}). The key stays a protected file",
                            open_error.unwrap_or_else(|| "not opened".into())
                        )
                    });
                    (Some(key), status(KeyMode::Software, None, note))
                }
            })
        }
    }
}

// ------------------------------------------------------------- run time

static KEY_STATUS: Mutex<Option<KeyStatus>> = Mutex::new(None);
static PENDING: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static RTC: Mutex<Option<rtc::State>> = Mutex::new(None);
static MAY_BIND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Called by `serve` before anything loads the key: this process is the
/// service and may seal the key to the TPM (D140).
pub fn allow_binding() {
    MAY_BIND.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// This machine: open the TPM if there is one, then [`load_device_key`].
pub fn load_here(dir: &Path) -> Result<Option<[u8; 32]>> {
    let (detected, mut dev, open_error) = tpm_sys::here();
    let mut events = vec![];
    let (key, st) = load_device_key(
        dir,
        detected,
        dev.as_mut().map(|t| t as &mut dyn Sealer),
        open_error,
        MAY_BIND.load(std::sync::atomic::Ordering::SeqCst),
        crate::db::unix_now(),
        &mut events,
    )?;
    match st.mode {
        KeyMode::Mismatch => tracing::error!("{}", st.problem.as_deref().unwrap_or("TPM mismatch")),
        KeyMode::Tpm => tracing::info!("device key sealed by the TPM"),
        KeyMode::Software => {
            if let Some(n) = &st.note {
                tracing::info!("{n}");
            }
        }
    }
    *KEY_STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(st);
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).extend(events);
    Ok(key)
}

pub fn key_status() -> Option<KeyStatus> {
    KEY_STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The problem that locks the secrets, if any.
#[cfg_attr(test, allow(dead_code))]
pub fn key_problem() -> Option<String> {
    key_status().and_then(|s| s.problem)
}

/// Events from loading the key, for the audit trail (once).
pub fn take_events() -> Vec<Event> {
    std::mem::take(&mut *PENDING.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The CPU's crypto instructions; the AES and SHA code use them by itself
/// when present (RustCrypto detects them at run time) and a constant-time
/// software path otherwise.
#[derive(Debug, Clone, Serialize)]
pub struct HwCrypto {
    pub arch: &'static str,
    pub aes: bool,
    pub sha: bool,
    pub pmull: bool,
}

pub fn hw_crypto() -> HwCrypto {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    let (aes, sha, pmull) = (
        std::arch::is_x86_feature_detected!("aes"),
        std::arch::is_x86_feature_detected!("sha"),
        std::arch::is_x86_feature_detected!("pclmulqdq"),
    );
    #[cfg(target_arch = "aarch64")]
    let (aes, sha, pmull) = (
        std::arch::is_aarch64_feature_detected!("aes"),
        std::arch::is_aarch64_feature_detected!("sha2"),
        std::arch::is_aarch64_feature_detected!("pmull"),
    );
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")))]
    let (aes, sha, pmull) = {
        // 32-bit ARM, RISC-V: the kernel's feature list.
        let f = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let has = |w: &str| f.lines().any(|l| l.starts_with("Features") && l.split_whitespace().any(|x| x == w));
        (has("aes"), has("sha2"), has("pmull"))
    };
    HwCrypto { arch: std::env::consts::ARCH, aes, sha, pmull }
}

/// Look at the hardware clock again: bind it, trust the time from it while
/// NTP is away, write NTP time back to it, and report changes (D135).
pub async fn rtc_refresh(app: &std::sync::Arc<crate::app::App>) {
    rtc_refresh_with(app, &rtc::list_here()).await
}

/// [`rtc_refresh`] with the clocks found (the machine's, or a test's).
async fn rtc_refresh_with(app: &std::sync::Arc<crate::app::App>, found: &[rtc::Rtc]) {
    let dir = &app.cfg.server.data_dir;
    let path = dir.join(rtc::MARKER_FILE);
    let marker: Option<rtc::Marker> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let now = crate::db::unix_now();
    let (state, bind) = rtc::assess(found, marker.as_ref(), now);
    if let Some(m) = bind
        && let Ok(t) = serde_json::to_string_pretty(&m)
        && crate::secretbox::write_private_replace(&path, &t).is_ok()
    {
        crate::api::audit(app, "system", "", "hardware.rtc_bound", &format!("{} ({})", m.device, m.name), "ok");
    }
    let before = RTC.lock().unwrap_or_else(|e| e.into_inner()).replace(state.clone());
    let was = before.as_ref().and_then(|s| s.problem().map(String::from));
    match (state.problem(), was.as_deref()) {
        (Some(p), w) if w != Some(p) => {
            tracing::error!("hardware clock: {p}");
            crate::api::audit(app, "system", "", "hardware.rtc_problem", p, "failed");
        }
        (None, Some(_)) => {
            tracing::info!("hardware clock is fine again");
            crate::api::audit(app, "system", "", "hardware.rtc_problem", "fixed", "ok");
        }
        _ => {}
    }
    if let rtc::State::Ok { rtc, drift_secs } = &state {
        if app.clock.kernel_synced() == Some(true) {
            if drift_secs.abs() >= 2 {
                let r = app.netd.request(&crate::netctl::NetdRequest::RtcWrite { device: rtc.device.clone() }).await;
                match r {
                    Ok(r) if r.ok => tracing::info!("hardware clock {} set from NTP time ({drift_secs:+} s)", rtc.device),
                    Ok(r) => tracing::warn!("hardware clock {}: {}", rtc.device, r.error.unwrap_or_default()),
                    Err(e) => tracing::warn!("hardware clock {}: {e}", rtc.device),
                }
            }
        } else if drift_secs.abs() <= 5 && !app.clock.trusted(now) {
            app.clock.record(crate::clock::Fix { at: now, source: format!("hardware clock ({})", rtc.device), delta_ms: 0, trusted: true });
        }
    }
}

pub fn rtc_state() -> Option<rtc::State> {
    RTC.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub async fn rtc_loop(app: std::sync::Arc<crate::app::App>) {
    loop {
        rtc_refresh(&app).await;
        tokio::time::sleep(std::time::Duration::from_secs(15 * 60)).await;
    }
}

/// For the page, the health API and the security checks.
pub fn json() -> serde_json::Value {
    static RT: std::sync::OnceLock<crate::distro::runtime::Runtime> = std::sync::OnceLock::new();
    let rt = RT.get_or_init(crate::distro::runtime::here);
    serde_json::json!({
        "key": key_status(),
        "rtc": rtc_state(),
        "crypto": hw_crypto(),
        // D136: what the running system provides.
        "system": rt,
        "system_problems": crate::distro::runtime::problems(rt),
    })
}

/// Health items (D103): only what exists or was used before.
pub fn health_items() -> Vec<crate::health::Item> {
    health_items_of(key_status(), rtc_state())
}

fn health_items_of(key: Option<KeyStatus>, rtc: Option<rtc::State>) -> Vec<crate::health::Item> {
    use crate::health::{Item, Status};
    let mut v = vec![];
    if let Some(k) = key {
        let (status, detail) = match k.mode {
            KeyMode::Mismatch => (Status::Fail, k.problem.clone().unwrap_or_default()),
            KeyMode::Tpm => {
                (Status::Ok, format!("device key sealed by the TPM ({})", k.marker.as_ref().map(|m| m.manufacturer.as_str()).unwrap_or("")))
            }
            KeyMode::Software if k.tpm.is_some() => {
                (Status::Warn, k.note.clone().unwrap_or_else(|| "a TPM is present but not used".into()))
            }
            KeyMode::Software => (Status::Ok, "no TPM: the device key is a file only TapKVM can read".into()),
        };
        v.push(Item { id: "tpm".into(), title: "Device key (TPM)".into(), status, detail });
    }
    match rtc {
        Some(rtc::State::Problem { reason, .. }) => {
            v.push(Item { id: "rtc".into(), title: "Hardware clock".into(), status: Status::Fail, detail: reason })
        }
        Some(rtc::State::Ok { rtc, drift_secs }) => v.push(Item {
            id: "rtc".into(),
            title: "Hardware clock".into(),
            status: Status::Ok,
            detail: format!("{} ({}), {drift_secs:+} s from the system time", rtc.device, rtc.name),
        }),
        _ => {}
    }
    v
}

#[cfg(unix)]
/// Root helper, for a backup: the device key as a key file would hold it.
/// `None` when the key isn't sealed (the key file itself goes into the backup).
pub fn key_for_backup(dir: &Path) -> Result<Option<String>> {
    key_for_backup_with(dir, tpm_sys::open_here)
}

#[cfg(unix)]
/// [`key_for_backup`] with the TPM opened by `open` (the machine's, or a test's).
fn key_for_backup_with(dir: &Path, open: impl FnOnce() -> Result<Box<dyn Sealer>>) -> Result<Option<String>> {
    let Ok(t) = std::fs::read_to_string(dir.join(SEALED_KEY)) else { return Ok(None) };
    if dir.join(crate::secretbox::KEY_FILE).exists() {
        return Ok(None);
    }
    let m: TpmMarker = serde_json::from_slice(&std::fs::read(dir.join(TPM_MARKER))?).context("the TPM binding record is damaged")?;
    let mut t2 = open()?;
    anyhow::ensure!(t2.fingerprint()? == m.fingerprint, "a different or cleared TPM is present");
    let k = t2.unseal(&Blob::parse(&t)?)?;
    Ok(Some(hex::encode(k)))
}

/// Root CLI: forget a binding (`rtc`), after the hardware was removed on purpose.
pub fn forget(dir: &Path, what: &str) -> Result<String> {
    match what {
        "rtc" => {
            let p = dir.join(rtc::MARKER_FILE);
            Ok(match std::fs::remove_file(&p) {
                Ok(()) => "hardware clock binding cleared. A clock seen later binds again".into(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => "no hardware clock was bound".into(),
                Err(e) => return Err(e.into()),
            })
        }
        // The TPM binding protects the secrets: only a restore or a factory reset clears it.
        "tpm" => anyhow::bail!(
            "the TPM binding cannot be forgotten alone (the secrets are sealed by it): restore a backup or run `tapkvm-server factory-reset`"
        ),
        _ => anyhow::bail!("forget what? rtc"),
    }
}

/// Root CLI: wipe this device's database, secrets and hardware bindings so it
/// starts again for the hardware it has now. The server must be stopped.
/// Before a factory reset deletes the database (D140): a last audit entry
/// saying so, the whole trail exported next to it to a file the reset keeps
/// (`factory-reset-<unix time>.audit.jsonl`, private, the chain's check on its
/// first line), and that last entry sent to the off-box collector when one is
/// set, waited for. Returns what was done, for the person running it. A
/// database that can't be opened is reported, not a reason to stop: a reset
/// is often what fixes it.
pub async fn record_factory_reset(db_path: &Path, data_dir: &Path, now: i64) -> Vec<String> {
    let mut done = vec![];
    if !db_path.exists() {
        return done;
    }
    let db = match crate::db::Db::open(db_path) {
        Ok(d) => d,
        Err(e) => {
            done.push(format!("the database could not be opened, so the reset is not in its audit trail: {e:#}"));
            return done;
        }
    };
    if let Err(e) = db.audit(
        &crate::control::actor(),
        crate::control::IP,
        "system.factory_reset",
        "by root on the command line: accounts, settings, authenticators, hardware bindings, the TLS certificate",
        "ok",
    ) {
        done.push(format!("the audit entry could not be written: {e:#}"));
        return done;
    }
    let rows = db.audit_list(0, None, "").unwrap_or_default();
    let check = db.audit_verify().ok();
    let path = data_dir.join(format!("factory-reset-{now}.audit.jsonl"));
    let mut out = serde_json::json!({ "audit_chain": check, "entries": rows.len() }).to_string() + "\n";
    for r in rows.iter().rev() {
        out += &(serde_json::to_string(r).unwrap_or_default() + "\n");
    }
    match crate::secretbox::write_private_replace(&path, &out) {
        Ok(()) => done.push(format!("audit trail ({} entries) saved to {}", rows.len(), path.display())),
        Err(e) => done.push(format!("the audit trail could not be saved: {e:#}")),
    }
    if let Some(last) = rows.first() {
        let rec = crate::audit_forward::Record {
            id: last.id,
            ts: last.ts,
            actor: last.actor.clone(),
            ip: last.ip.clone(),
            action: last.action.clone(),
            target: last.target.clone(),
            result: last.result.clone(),
            hash: last.hash.clone(),
        };
        match crate::audit_forward::send_now(&db, &rec, std::time::Duration::from_secs(15)).await {
            Ok(true) => done.push("the reset was sent to the audit collector".into()),
            Ok(false) => {}
            Err(e) => done.push(format!("the audit collector did not get the reset ({e}). The saved file has it")),
        }
    }
    done
}

pub fn factory_reset(data_dir: &Path) -> Result<Vec<String>> {
    let mut removed = vec![];
    let mut names: Vec<String> = RESET_FILES.iter().map(|s| s.to_string()).collect();
    if let Ok(rd) = std::fs::read_dir(data_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("tapkvm.db") {
                names.push(n);
            }
        }
    }
    for n in names {
        let p = data_dir.join(&n);
        match std::fs::remove_file(&p) {
            Ok(()) => removed.push(n),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(anyhow!("removing {}: {e}", p.display())),
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::tpm::tests::FakeTransport;
    use super::tpm::{Detected, Tpm};
    use super::*;

    fn det() -> Option<Detected> {
        Some(Detected { name: "tpm0".into(), version_major: 2, device: "/dev/tpmrm0".into() })
    }

    fn run(dir: &Path, t: Option<&mut Tpm<FakeTransport>>) -> (Option<[u8; 32]>, KeyStatus, Vec<Event>) {
        let mut ev = vec![];
        let d = if t.is_some() { det() } else { None };
        let (k, s) = load_device_key(dir, d, t.map(|t| t as &mut dyn Sealer), None, true, 1000, &mut ev).unwrap();
        (k, s, ev)
    }

    #[test]
    fn never_had_a_tpm_is_software_mode_without_errors() {
        let d = crate::testtmp::dir("hwtrust-none");
        std::fs::create_dir_all(&d).unwrap();
        let (k, s, ev) = run(&d, None);
        assert!(k.is_some() && s.mode == KeyMode::Software && s.problem.is_none() && s.note.is_none() && ev.is_empty());
        assert!(d.join(crate::secretbox::KEY_FILE).exists() && !d.join(TPM_MARKER).exists());
        assert_eq!(run(&d, None).0, k, "the same key next time");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_tpm_binds_then_removed_swapped_or_failing_fails_closed() {
        let d = crate::testtmp::dir("hwtrust-tpm");
        std::fs::create_dir_all(&d).unwrap();
        // A key from before (software mode), then a TPM appears: it is sealed.
        let (k0, _, _) = run(&d, None);
        let mut t = Tpm::new(FakeTransport::new(7));
        let (k, s, ev) = run(&d, Some(&mut t));
        assert_eq!(k, k0, "the same key, now sealed");
        assert_eq!(s.mode, KeyMode::Tpm);
        assert_eq!(ev[0].action, "security.tpm_bound");
        assert!(!d.join(crate::secretbox::KEY_FILE).exists(), "no key file on disk once sealed");
        assert!(d.join(SEALED_KEY).exists() && d.join(TPM_MARKER).exists());
        assert_eq!(run(&d, Some(&mut t)).0, k0, "unsealed on the next start");

        // TPM removed: locked, never a new software key.
        let (k, s, ev) = run(&d, None);
        assert!(k.is_none() && s.mode == KeyMode::Mismatch);
        assert!(s.problem.as_deref().unwrap().contains("recovery required") && s.problem.as_deref().unwrap().contains("factory-reset"));
        assert_eq!((ev[0].action, ev[0].result), ("security.tpm_mismatch", "failed"));
        assert!(!d.join(crate::secretbox::KEY_FILE).exists());
        // Another TPM, or this one cleared.
        let mut other = Tpm::new(FakeTransport::new(8));
        let (k, s, _) = run(&d, Some(&mut other));
        assert!(k.is_none() && s.problem.unwrap().contains("different or cleared"));
        // The same TPM, refusing to unseal.
        let mut sick = Tpm::new(FakeTransport::new(7));
        sick.t.fail_unseal = true;
        let (k, s, _) = run(&d, Some(&mut sick));
        assert!(k.is_none() && s.problem.unwrap().contains("refused"));
        // A TPM that can't be opened (permissions) while bound: locked too.
        let mut ev = vec![];
        let (k, s) = load_device_key(&d, det(), None, Some("permission denied".into()), true, 1000, &mut ev).unwrap();
        assert!(k.is_none() && s.problem.unwrap().contains("cannot be opened"));

        // Recovery 1: a restored key file is sealed to the TPM present now.
        std::fs::write(d.join(crate::secretbox::KEY_FILE), hex::encode(k0.unwrap())).unwrap();
        let (k, s, ev) = run(&d, Some(&mut other));
        assert_eq!((k, s.mode, ev[0].action), (k0, KeyMode::Tpm, "security.tpm_rebound"));

        // Recovery 2: factory reset; without a TPM nothing binds and nothing complains.
        let removed = factory_reset(&d).unwrap();
        assert!(removed.contains(&SEALED_KEY.to_string()) && removed.contains(&TPM_MARKER.to_string()));
        let (k, s, ev) = run(&d, None);
        assert!(k.is_some() && k != k0 && s.mode == KeyMode::Software && s.problem.is_none() && ev.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_restore_on_hardware_without_a_tpm_unbinds_openly() {
        let d = crate::testtmp::dir("hwtrust-restore");
        std::fs::create_dir_all(&d).unwrap();
        let mut t = Tpm::new(FakeTransport::new(1));
        let (k, _, _) = run(&d, Some(&mut t));
        std::fs::write(d.join(crate::secretbox::KEY_FILE), hex::encode(k.unwrap())).unwrap();
        let (k2, s, ev) = run(&d, None);
        assert_eq!((k2, s.mode), (k, KeyMode::Software));
        assert_eq!(ev[0].action, "security.tpm_unbound");
        assert!(!d.join(TPM_MARKER).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A damaged binding record, or a sealed key whose record was deleted:
    /// recovery required; no new key is made, the sealed key and the record
    /// are left exactly as they were (also with a key file next to them and
    /// with or without a TPM).
    #[test]
    fn a_damaged_or_deleted_binding_record_fails_closed_and_keeps_the_sealed_key() {
        for (case, damage) in [("corrupt", "{not json"), ("deleted", "")] {
            for with_plain in [false, true] {
                // A deleted record with a key file: an interrupted binding (D141), tested below.
                if damage.is_empty() && with_plain {
                    continue;
                }
                for with_tpm in [false, true] {
                    let d = crate::testtmp::dir(&format!("hwtrust-marker-{case}-{with_plain}-{with_tpm}"));
                    let _ = std::fs::remove_dir_all(&d);
                    std::fs::create_dir_all(&d).unwrap();
                    let mut t = Tpm::new(FakeTransport::new(3));
                    let (k, s, _) = run(&d, Some(&mut t));
                    assert_eq!(s.mode, KeyMode::Tpm);
                    if damage.is_empty() {
                        std::fs::remove_file(d.join(TPM_MARKER)).unwrap();
                    } else {
                        std::fs::write(d.join(TPM_MARKER), damage).unwrap();
                    }
                    if with_plain {
                        std::fs::write(d.join(crate::secretbox::KEY_FILE), hex::encode([9u8; 32])).unwrap();
                    }
                    let sealed = std::fs::read(d.join(SEALED_KEY)).unwrap();
                    let marker = std::fs::read(d.join(TPM_MARKER)).ok();
                    let (k2, s2, ev) = if with_tpm { run(&d, Some(&mut t)) } else { run(&d, None) };
                    let label = format!("{case} plain={with_plain} tpm={with_tpm}");
                    assert_eq!(k2, None, "{label}: no key");
                    assert_ne!(k2, k);
                    assert_eq!(s2.mode, KeyMode::Mismatch, "{label}");
                    assert!(s2.problem.as_deref().unwrap().contains("recovery required"), "{label}");
                    assert_eq!(ev.last().unwrap().action, "security.tpm_mismatch", "{label}");
                    assert_eq!(std::fs::read(d.join(SEALED_KEY)).unwrap(), sealed, "{label}: the sealed key is untouched");
                    assert_eq!(std::fs::read(d.join(TPM_MARKER)).ok(), marker, "{label}: the record is untouched");
                    let _ = std::fs::remove_dir_all(&d);
                }
            }
        }
    }

    /// A power cut between writing the sealed key and its record (D141): the
    /// key file is still there, so it is the key. The service binds it again
    /// and keeps the stale blob aside; a root command or a missing TPM leaves
    /// everything as it is; a stale blob holding a different key fails closed.
    #[test]
    fn an_interrupted_binding_is_finished_from_the_key_file() {
        let d = crate::testtmp::dir("hwtrust-powercut");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut t = Tpm::new(FakeTransport::new(4));
        let mut ev = vec![];
        // Software key first, then a bind that "lost power" after the blob.
        let (k, _) = load_device_key(&d, det(), None, None, true, 1000, &mut ev).unwrap();
        let key = k.unwrap();
        let blob = t.seal(&key).unwrap();
        std::fs::write(d.join(SEALED_KEY), blob.to_text()).unwrap();
        assert!(d.join(crate::secretbox::KEY_FILE).exists() && !d.join(TPM_MARKER).exists());
        // Root command: the key, nothing touched.
        let (k1, s1) = load_device_key(&d, det(), Some(&mut t as &mut dyn Sealer), None, false, 1001, &mut ev).unwrap();
        assert_eq!((k1, s1.mode), (Some(key), KeyMode::Software));
        assert!(d.join(SEALED_KEY).exists() && d.join(crate::secretbox::KEY_FILE).exists());
        // The service without its TPM: the same.
        let (k2, s2) = load_device_key(&d, det(), None, Some("permission denied".into()), true, 1002, &mut ev).unwrap();
        assert_eq!((k2, s2.mode), (Some(key), KeyMode::Software));
        // The service with the TPM: bound again, the stale blob kept aside.
        ev.clear();
        let (k3, s3) = load_device_key(&d, det(), Some(&mut t as &mut dyn Sealer), None, true, 1003, &mut ev).unwrap();
        assert_eq!((k3, s3.mode), (Some(key), KeyMode::Tpm));
        assert!(d.join(TPM_MARKER).exists() && !d.join(crate::secretbox::KEY_FILE).exists());
        assert!(d.join(format!("{SEALED_KEY}.stale-1003")).exists());
        assert_eq!(ev.iter().map(|e| e.action).collect::<Vec<_>>(), ["security.tpm_stale_blob", "security.tpm_bound"]);
        assert_eq!(run_tpm(&d, &mut t).0, Some(key), "unseals next start");
        // A stale blob holding a different key than the key file: fail closed, nothing touched.
        std::fs::remove_file(d.join(TPM_MARKER)).unwrap();
        std::fs::write(d.join(crate::secretbox::KEY_FILE), hex::encode([1u8; 32])).unwrap();
        let sealed = std::fs::read(d.join(SEALED_KEY)).unwrap();
        let (k4, s4) = load_device_key(&d, det(), Some(&mut t as &mut dyn Sealer), None, true, 1004, &mut ev).unwrap();
        assert_eq!((k4, s4.mode), (None, KeyMode::Mismatch));
        assert_eq!(std::fs::read(d.join(SEALED_KEY)).unwrap(), sealed);
        assert!(d.join(crate::secretbox::KEY_FILE).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    fn run_tpm(d: &Path, t: &mut Tpm<FakeTransport>) -> (Option<[u8; 32]>, KeyStatus) {
        load_device_key(d, det(), Some(t as &mut dyn Sealer), None, true, 2000, &mut vec![]).unwrap()
    }

    /// The binder and the opener differ (D140): root can open the TPM, the
    /// service account can't. A root command never seals the key, so the
    /// service starts in software mode with the same key instead of locked
    /// out; once the service can open the TPM, it seals the key itself. A
    /// key the service sealed is still usable by a root command, which
    /// leaves it as it is.
    #[test]
    fn a_root_command_never_binds_so_the_service_is_never_locked_out() {
        let d = crate::testtmp::dir("hwtrust-binder");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut t = Tpm::new(FakeTransport::new(5));
        let mut ev = vec![];
        // Root (`tapkvm-server admin …`): a TPM it can open, but no binding.
        let (k, s) = load_device_key(&d, det(), Some(&mut t as &mut dyn Sealer), None, false, 1000, &mut ev).unwrap();
        assert_eq!(s.mode, KeyMode::Software);
        assert!(!d.join(TPM_MARKER).exists() && !d.join(SEALED_KEY).exists() && ev.is_empty(), "root sealed nothing");
        // The service, which can't open the TPM: same key, not locked.
        let (k2, s2) = load_device_key(&d, det(), None, Some("permission denied".into()), true, 1001, &mut ev).unwrap();
        assert_eq!((k2, s2.mode), (k, KeyMode::Software));
        assert!(s2.note.unwrap().contains("permission denied"), "says why the TPM isn't used");
        // The service with access (udev rule, group tss): it seals the key.
        let (k3, s3) = load_device_key(&d, det(), Some(&mut t as &mut dyn Sealer), None, true, 1002, &mut ev).unwrap();
        assert_eq!((k3, s3.mode), (k, KeyMode::Tpm));
        let sealed = std::fs::read(d.join(SEALED_KEY)).unwrap();
        // A root command afterwards: unseals, changes nothing.
        let (k4, s4) = load_device_key(&d, det(), Some(&mut t as &mut dyn Sealer), None, false, 1003, &mut ev).unwrap();
        assert_eq!((k4, s4.mode), (k, KeyMode::Tpm));
        assert_eq!(std::fs::read(d.join(SEALED_KEY)).unwrap(), sealed);
        // A restored key file next to the binding: root leaves it for the service.
        std::fs::write(d.join(crate::secretbox::KEY_FILE), hex::encode(k.unwrap())).unwrap();
        let (k5, _) = load_device_key(&d, det(), Some(&mut t as &mut dyn Sealer), None, false, 1004, &mut ev).unwrap();
        assert_eq!(k5, k);
        assert!(d.join(crate::secretbox::KEY_FILE).exists() && std::fs::read(d.join(SEALED_KEY)).unwrap() == sealed);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The unit, installer and package upgrades give the service the TPM (D140).
    #[test]
    fn the_service_account_is_given_the_tpm_everywhere() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let read = |p: &str| std::fs::read_to_string(format!("{root}/{p}")).unwrap();
        let rule = read("deploy/60-tapkvm-tpm.rules");
        assert!(rule.lines().any(|l| l.starts_with("SUBSYSTEM==\"tpmrm\"") && l.contains("GROUP=\"tss\"") && l.contains("MODE=\"0660\"")));
        let helper = read("scripts/lib/tpm-access.sh");
        assert!(helper.contains("groupadd --system tss") && helper.contains("usermod -aG tss") && helper.contains("60-tapkvm-tpm.rules"));
        for f in ["scripts/install/60-files.sh", "packaging/deb/tapkvm-server/postinst", "packaging/rpm/tapkvm-server.spec.in"] {
            assert!(read(f).contains("scripts/lib/tpm-access.sh"), "{f} doesn't run tpm-access.sh");
        }
        assert!(read("scripts/uninstall.sh").contains("60-tapkvm-tpm.rules"));
        // The unit must not hide /dev from the service.
        let unit = read("deploy/tapkvm-server.service");
        assert!(!unit.contains("PrivateDevices=yes") && !unit.contains("DevicePolicy=closed") || unit.contains("DeviceAllow=/dev/tpmrm0"));
        assert!(read("crates/tapkvm-server/src/lib.rs").contains("hwtrust::allow_binding()"), "serve allows binding");
    }

    /// A factory reset first records itself (D140): the entry is in the
    /// exported trail, whose chain checks; the collector receives it before
    /// the database is gone; the export survives the reset itself.
    #[tokio::test]
    async fn a_factory_reset_is_recorded_exported_and_forwarded_before_the_database_goes() {
        use tokio::io::AsyncReadExt;
        let d = crate::testtmp::dir("hwtrust-reset-audit");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db_path = d.join("tapkvm.db");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        {
            let db = crate::db::Db::open(&db_path).unwrap();
            db.audit("admin", "10.0.0.2", "user.create", "ops", "ok").unwrap();
            db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{port}")).unwrap();
            db.flush().unwrap();
        }
        let got = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut b = String::new();
            s.read_to_string(&mut b).await.unwrap();
            b
        });
        let done = crate::control::as_person(Some("alice"), record_factory_reset(&db_path, &d, 1_800_000_000)).await;
        assert!(done.iter().any(|l| l.contains("sent to the audit collector")), "{done:?}");
        let wire = got.await.unwrap();
        assert!(wire.contains("system.factory_reset") && wire.contains("by root on the command line"), "{wire}");
        assert!(wire.contains("cli(root, alice)"), "who ran it: {wire}");
        let removed = factory_reset(&d).unwrap();
        assert!(removed.iter().any(|n| n == "tapkvm.db"));
        let export = std::fs::read_to_string(d.join("factory-reset-1800000000.audit.jsonl")).expect("the export survives the reset");
        let mut lines = export.lines();
        assert!(export.lines().last().unwrap().contains("cli(root, alice)"), "{export}");
        let head: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        assert_eq!(head["audit_chain"]["ok"], true, "{head}");
        let actions: Vec<String> =
            lines.map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["action"].as_str().unwrap().to_string()).collect();
        assert_eq!(actions.first().map(String::as_str), Some("user.create"), "oldest first");
        assert_eq!(actions.last().map(String::as_str), Some("system.factory_reset"));
        // An unreachable collector: reported within the limit, the file still has it.
        std::fs::remove_dir_all(&d).unwrap();
        std::fs::create_dir_all(&d).unwrap();
        {
            let db = crate::db::Db::open(&db_path).unwrap();
            db.set_setting("audit.forward.target", &format!("tcp://127.0.0.1:{port}")).unwrap();
            db.flush().unwrap();
        }
        let done = record_factory_reset(&db_path, &d, 1_800_000_000).await;
        assert!(done.iter().any(|l| l.contains("did not get the reset")), "{done:?}");
        assert!(done.iter().any(|l| l.contains("saved to")));
        // No database at all: nothing to record, nothing fails.
        let _ = std::fs::remove_dir_all(&d);
        assert!(record_factory_reset(&d.join("tapkvm.db"), &d, 0).await.is_empty());
    }

    #[test]
    fn rtc_binding_can_be_forgotten_tpm_binding_cannot() {
        let d = crate::testtmp::dir("hwtrust-forget");
        std::fs::create_dir_all(&d).unwrap();
        assert!(forget(&d, "rtc").unwrap().contains("no hardware clock"));
        std::fs::write(d.join(rtc::MARKER_FILE), "{}").unwrap();
        assert!(forget(&d, "rtc").unwrap().contains("cleared"));
        assert!(forget(&d, "tpm").is_err() && forget(&d, "x").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn crypto_instructions_are_reported() {
        let c = hw_crypto();
        assert_eq!(c.arch, std::env::consts::ARCH);
    }

    /// This machine in tests: no TPM, so a key file and software mode; the
    /// status is kept for the page and the health checks.
    #[test]
    fn loading_here_keeps_the_status() {
        let d = crate::testtmp::dir("hwtrust-here");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let k = load_here(&d).unwrap();
        assert!(k.is_some() && d.join(crate::secretbox::KEY_FILE).exists());
        assert_eq!(key_status().map(|s| s.mode), Some(KeyMode::Software));
        let _ = take_events();
        assert!(take_events().is_empty(), "events are handed out once");
        let j = json();
        assert_eq!(j["key"]["mode"], "software");
        assert_eq!(j["crypto"]["arch"], std::env::consts::ARCH);
        assert!(j.get("system").is_some() && j["system_problems"].is_array());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Health items (D103): only what exists or was used before.
    #[test]
    fn health_items_per_state() {
        use crate::health::Status;
        let st = |mode, tpm: Option<Detected>, note: Option<&str>, problem: Option<&str>, marker: Option<TpmMarker>| KeyStatus {
            mode,
            tpm,
            marker,
            problem: problem.map(String::from),
            note: note.map(String::from),
        };
        let one = |k: KeyStatus| health_items_of(Some(k), None).remove(0);
        assert!(health_items_of(None, None).is_empty());
        assert!(health_items_of(None, Some(rtc::State::None)).is_empty());
        let i = one(st(KeyMode::Software, None, None, None, None));
        assert_eq!((i.id.as_str(), i.status), ("tpm", Status::Ok));
        assert!(i.detail.contains("no TPM"));
        let i = one(st(KeyMode::Software, det(), Some("binding waits for the service"), None, None));
        assert_eq!((i.status, i.detail.as_str()), (Status::Warn, "binding waits for the service"));
        assert_eq!(one(st(KeyMode::Software, det(), None, None, None)).detail, "a TPM is present but not used");
        let i = one(st(KeyMode::Mismatch, None, None, Some("TPM hardware mismatch"), None));
        assert_eq!((i.status, i.detail.as_str()), (Status::Fail, "TPM hardware mismatch"));
        let m =
            TpmMarker { manufacturer: "IFX".into(), version_major: 2, fingerprint: "f".into(), device: "/dev/tpmrm0".into(), bound_at: 1 };
        let i = one(st(KeyMode::Tpm, det(), None, None, Some(m)));
        assert_eq!((i.status, i.detail.as_str()), (Status::Ok, "device key sealed by the TPM (IFX)"));

        let r = rtc::Rtc { device: "rtc0".into(), name: "rtc-ds1307 1-0068".into(), since_epoch: Some(1), hctosys: true };
        let v = health_items_of(None, Some(rtc::State::Ok { rtc: r, drift_secs: -3 }));
        assert_eq!(
            (v[0].id.as_str(), v[0].status, v[0].detail.as_str()),
            ("rtc", Status::Ok, "rtc0 (rtc-ds1307 1-0068), -3 s from the system time")
        );
        let v = health_items_of(None, Some(rtc::State::Problem { reason: "gone".into(), rtc: None }));
        assert_eq!((v[0].status, v[0].detail.as_str()), (Status::Fail, "gone"));
    }

    /// The hardware clock (D135): bound when first seen with a sane time,
    /// trusted while NTP is away, set from NTP time when it drifts, and
    /// problems audited once, with the fix.
    #[tokio::test]
    async fn the_hardware_clock_binds_is_trusted_and_set_from_ntp() {
        use crate::tests::{FakeNetd, test_app_netd};
        let netd = FakeNetd::start("hw-rtc", |r| {
            if r["device"] == "rtc1" {
                crate::netctl::NetdResponse { ok: false, error: Some("busy".into()), ..Default::default() }
            } else {
                crate::netctl::NetdResponse::ok(serde_json::Value::Null)
            }
        });
        let (app, _rx, dir) = test_app_netd("hw-rtc", &netd);
        let now = crate::db::unix_now();
        let clock =
            |dev: &str, t: Option<i64>| rtc::Rtc { device: dev.into(), name: "rtc-ds1307 1-0068".into(), since_epoch: t, hctosys: true };
        let audits = |a: &str| {
            app.db.audit_list(0, None, "").unwrap().into_iter().filter(|e| e.action == a).map(|e| (e.target, e.result)).collect::<Vec<_>>()
        };

        *app.clock.synced_override.lock().unwrap() = Some(Some(false));
        rtc_refresh_with(&app, &[clock("rtc0", Some(now))]).await;
        assert!(dir.join(rtc::MARKER_FILE).exists(), "bound");
        assert_eq!(audits("hardware.rtc_bound"), [("rtc0 (rtc-ds1307 1-0068)".to_string(), "ok".to_string())]);
        assert!(matches!(rtc_state(), Some(rtc::State::Ok { .. })));
        assert!(app.clock.trusted(now), "its time is trusted while NTP is away");

        // Gone: a problem, audited once.
        rtc_refresh_with(&app, &[]).await;
        rtc_refresh_with(&app, &[]).await;
        let p = audits("hardware.rtc_problem");
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].0.contains("is gone") && p[0].1 == "failed");
        // Back (renumbered): fixed.
        *app.clock.synced_override.lock().unwrap() = Some(Some(true));
        rtc_refresh_with(&app, &[clock("rtc0", Some(now))]).await;
        assert_eq!(audits("hardware.rtc_problem")[0], ("fixed".to_string(), "ok".to_string()));
        assert!(netd.sent("rtc_write").is_empty(), "no drift: nothing written");
        // NTP time and a drifting clock: written back through the root helper.
        rtc_refresh_with(&app, &[clock("rtc0", Some(now - 30))]).await;
        assert_eq!(netd.sent("rtc_write")[0]["device"], "rtc0");
        rtc_refresh_with(&app, &[clock("rtc1", Some(now + 30))]).await;
        assert_eq!(netd.sent("rtc_write").len(), 2, "a refusal is only logged");
        let mut cfg = app.cfg.clone();
        cfg.network.netd_socket = "/nonexistent/netd.sock".into();
        let (app2, _rx) = crate::tests::test_app_with(cfg);
        *app2.clock.synced_override.lock().unwrap() = Some(Some(true));
        rtc_refresh_with(&app2, &[clock("rtc0", Some(now - 30))]).await;
        assert!(matches!(rtc_state(), Some(rtc::State::Ok { drift_secs: -32..=-30, .. })), "{:?}", rtc_state());
    }

    /// A backup of a sealed key: unsealed by the same TPM only.
    #[test]
    fn the_key_for_a_backup_needs_the_same_tpm() {
        let d = crate::testtmp::dir("hwtrust-backup");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let none = || -> Result<Box<dyn Sealer>> { Err(anyhow!("no TPM here")) };
        assert_eq!(key_for_backup_with(&d, none).unwrap(), None, "nothing sealed: the key file goes into the backup");
        let mut t = Tpm::new(FakeTransport::new(5));
        let (k, s, _) = run(&d, Some(&mut t));
        assert_eq!(s.mode, KeyMode::Tpm);
        let same = || -> Result<Box<dyn Sealer>> { Ok(Box::new(Tpm::new(FakeTransport::new(5)))) };
        assert_eq!(key_for_backup_with(&d, same).unwrap(), Some(hex::encode(k.unwrap())));
        let other = || -> Result<Box<dyn Sealer>> { Ok(Box::new(Tpm::new(FakeTransport::new(6)))) };
        assert!(key_for_backup_with(&d, other).unwrap_err().to_string().contains("different or cleared"));
        assert!(key_for_backup_with(&d, none).unwrap_err().to_string().contains("no TPM here"));
        // A key file next to it (an interrupted binding): that is what is backed up.
        std::fs::write(d.join(crate::secretbox::KEY_FILE), hex::encode(k.unwrap())).unwrap();
        assert_eq!(key_for_backup_with(&d, none).unwrap(), None);
        std::fs::remove_file(d.join(crate::secretbox::KEY_FILE)).unwrap();
        std::fs::write(d.join(TPM_MARKER), "{damaged").unwrap();
        assert!(key_for_backup_with(&d, same).unwrap_err().to_string().contains("damaged"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
