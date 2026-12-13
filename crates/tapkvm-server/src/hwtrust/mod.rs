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

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;
use tpm::{Blob, Sealer};

pub const TPM_MARKER: &str = "tpm-bound.json";
pub const SEALED_KEY: &str = "secrets.key.tpm";
/// The files a factory reset removes from the data folder, besides the database.
pub const RESET_FILES: &[&str] = &[crate::secretbox::KEY_FILE, SEALED_KEY, TPM_MARKER, rtc::MARKER_FILE];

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

pub const RECOVERY: &str = "Put the original TPM back (or undo the TPM clear in the firmware settings), or restore an encrypted backup (Settings → Backups, or the root command line), or factory-reset this device: `sudo systemctl stop tapkvm-server && sudo tapkvm-server factory-reset --yes`, then `sudo tapkvm-server init`.";

fn mismatch(tpm: Option<tpm::Detected>, marker: TpmMarker, why: String, events: &mut Vec<Event>) -> (Option<[u8; 32]>, KeyStatus) {
    let problem = format!("TPM hardware mismatch, recovery required: {why}. {RECOVERY}");
    events.push(ev("security.tpm_mismatch", why, "failed"));
    (None, KeyStatus { mode: KeyMode::Mismatch, tpm, marker: Some(marker), problem: Some(problem), note: None })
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
pub fn load_device_key(
    dir: &Path,
    detected: Option<tpm::Detected>,
    sealer: Option<&mut dyn Sealer>,
    open_error: Option<String>,
    now: i64,
    events: &mut Vec<Event>,
) -> Result<(Option<[u8; 32]>, KeyStatus)> {
    let plain_path = dir.join(crate::secretbox::KEY_FILE);
    let blob_path = dir.join(SEALED_KEY);
    let marker_path = dir.join(TPM_MARKER);
    let marker: Option<TpmMarker> = std::fs::read(&marker_path).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let plain = std::fs::read(&plain_path).ok();
    let status = |mode, marker, note: Option<String>| KeyStatus { mode, tpm: detected.clone(), marker, problem: None, note };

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
                return Ok(match sealer {
                    Some(s) => match bind(s, &key, events, "security.tpm_rebound") {
                        Ok(m2) => (Some(key), status(KeyMode::Tpm, Some(m2), None)),
                        Err(e) => {
                            return Ok(mismatch(detected, m, format!("the restored key couldn't be sealed: {e:#}"), events));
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
                    (Some(_), Some(e)) => format!("the TPM can't be opened ({e})"),
                    _ => format!("this device was bound to a TPM ({} {}) and none is present now", m.manufacturer, m.device),
                };
                return Ok(mismatch(detected, m, why, events));
            };
            let fp = match s.fingerprint() {
                Ok(f) => f,
                Err(e) => return Ok(mismatch(detected, m, format!("the TPM doesn't answer: {e:#}"), events)),
            };
            if fp != m.fingerprint {
                return Ok(mismatch(detected, m, "a different or cleared TPM is present".into(), events));
            }
            let blob = match std::fs::read_to_string(&blob_path).map_err(anyhow::Error::from).and_then(|t| Blob::parse(&t)) {
                Ok(b) => b,
                Err(e) => return Ok(mismatch(detected, m, format!("the sealed key is missing or damaged ({e:#})"), events)),
            };
            match s.unseal(&blob).and_then(|k| <[u8; 32]>::try_from(k.as_slice()).map_err(|_| anyhow!("wrong key size"))) {
                Ok(k) => Ok((Some(k), status(KeyMode::Tpm, Some(m), None))),
                Err(e) => Ok(mismatch(detected, m, format!("the TPM refused to unseal the key: {e:#}"), events)),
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
            Ok(match sealer {
                Some(s) => match bind(s, &key, events, "security.tpm_bound") {
                    Ok(m) => (Some(key), status(KeyMode::Tpm, Some(m), None)),
                    Err(e) => {
                        let _ = std::fs::remove_file(&blob_path);
                        let _ = std::fs::remove_file(&marker_path);
                        (Some(key), status(KeyMode::Software, None, Some(format!("a TPM is present but couldn't seal the key: {e:#}"))))
                    }
                },
                None => {
                    let note = detected.is_some().then(|| {
                        format!(
                            "a TPM is present but TapKVM can't use it ({}); the key stays a protected file",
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

/// This machine: open the TPM if there is one, then [`load_device_key`].
pub fn load_here(dir: &Path) -> Result<Option<[u8; 32]>> {
    // Unit tests never touch the machine's TPM (the fake one is tested).
    let detected = if cfg!(test) { None } else { tpm::detect_here() };
    let mut open_error = None;
    let mut dev = detected.as_ref().and_then(|d| match tpm::DevTpm::open(&d.device) {
        Ok(t) => Some(tpm::Tpm::new(t)),
        Err(e) => {
            open_error = Some(format!("{e:#}"));
            None
        }
    });
    let mut events = vec![];
    let (key, st) =
        load_device_key(dir, detected, dev.as_mut().map(|t| t as &mut dyn Sealer), open_error, crate::db::unix_now(), &mut events)?;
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
    let dir = &app.cfg.server.data_dir;
    let path = dir.join(rtc::MARKER_FILE);
    let marker: Option<rtc::Marker> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let now = crate::db::unix_now();
    let (state, bind) = rtc::assess(&rtc::list_here(), marker.as_ref(), now);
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
    use crate::health::{Item, Status};
    let mut v = vec![];
    if let Some(k) = key_status() {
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
    match rtc_state() {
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

/// Root helper, for a backup: the device key as a key file would hold it.
/// `None` when the key isn't sealed (the key file itself goes into the backup).
pub fn key_for_backup(dir: &Path) -> Result<Option<String>> {
    let Ok(t) = std::fs::read_to_string(dir.join(SEALED_KEY)) else { return Ok(None) };
    if dir.join(crate::secretbox::KEY_FILE).exists() {
        return Ok(None);
    }
    let m: TpmMarker = serde_json::from_slice(&std::fs::read(dir.join(TPM_MARKER))?).context("the TPM binding record is damaged")?;
    let d = tpm::detect_here().ok_or_else(|| anyhow!("the TPM this device is bound to is not present"))?;
    let mut t2 = tpm::Tpm::new(tpm::DevTpm::open(&d.device)?);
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
                Ok(()) => "hardware clock binding cleared; a clock seen later binds again".into(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => "no hardware clock was bound".into(),
                Err(e) => return Err(e.into()),
            })
        }
        // The TPM binding protects the secrets: only a restore or a factory reset clears it.
        "tpm" => anyhow::bail!(
            "the TPM binding can't be forgotten alone (the secrets are sealed by it): restore a backup or run `tapkvm-server factory-reset`"
        ),
        _ => anyhow::bail!("forget what? rtc"),
    }
}

/// Root CLI: wipe this device's database, secrets and hardware bindings so it
/// starts again for the hardware it has now. The server must be stopped.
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
        let (k, s) = load_device_key(dir, d, t.map(|t| t as &mut dyn Sealer), None, 1000, &mut ev).unwrap();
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
        let (k, s) = load_device_key(&d, det(), None, Some("permission denied".into()), 1000, &mut ev).unwrap();
        assert!(k.is_none() && s.problem.unwrap().contains("can't be opened"));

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
}
