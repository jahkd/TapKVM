//! Staged restore with a preflight and rollback (DECISIONS.md D108; external
//! audit BKP-3, BKP-4, BKP-7, BKP-8, BKP-9, PORT-1, PORT-5, LOG-1).
//!
//! Two steps, so nothing changes until the admin has seen what a backup holds:
//!
//! 1. **Prepare** ([`prepare`]): the backup (an encrypted `.tapkvmbak`; the
//!    older plain `.tar.gz` is no longer accepted, D133) is decrypted and unpacked into a staging folder on the
//!    data disk (`<data_dir>/.restore`, never RAM: PORT-5), every entry and
//!    type is checked, the database is opened and checked, and a report comes
//!    back: what the backup is, where it was made, which settings differ
//!    because they describe the hardware, and which Linux accounts it holds.
//! 2. **Apply** ([`apply`]): the service is stopped, everything about to be
//!    replaced is copied aside, the known files are installed one by one from
//!    Rust with explicit modes (so a tampered archive can't change other files
//!    or their owners: BKP-9), and the service is started again. If it isn't
//!    answering within 90 s, the copies are put back (BKP-8).
//!
//! What a restore keeps from **this** device:
//! * the `config.toml` keys that describe its hardware ([`HOST_KEYS`]);
//! * Wi-Fi profiles are no longer tied to an interface name, and the hotspot
//!   uses this device's Wi-Fi interface (PORT-1);
//! * with *identity = keep* (the default unless this is a fresh install): its
//!   web accounts, groups, second factors and Home Assistant logins, its Linux
//!   accounts and its hostname. With *identity = backup* those come from the
//!   backup, and Linux accounts in it are created again (BKP-4; never with a
//!   password hash: their keys and sudo rights only).
//!
//! Either way every session and every paired app is signed out at the next
//! start (BKP-3), so a token stolen before the backup never works again.

use super::*;
use anyhow::Context;
use std::collections::BTreeMap;

/// The result file the server reads once at start (LOG-1).
pub const MARKER: &str = "restore-result.json";
/// Where a restore is prepared: the data disk, root only.
pub fn staging(data_dir: &Path) -> PathBuf {
    data_dir.join(".restore")
}

/// `config.toml` keys that describe this device's hardware and installation,
/// kept from the device being restored onto (BKP-8, PORT-1).
pub const HOST_KEYS: &[(&str, &str)] = &[
    ("server", "data_dir"),
    ("server", "bind"),
    ("video", "backend"),
    ("video", "device"),
    ("video", "encoder"),
    ("video", "zero_copy"),
    ("video", "gst_launch"),
    ("audio", "alsa_device"),
    ("network", "manage_wifi"),
    ("network", "netd_socket"),
    ("network", "wifi_iface"),
    ("network", "hotspot_password_file"),
    ("kvm", "keyboard_dev"),
    ("kvm", "mouse_dev"),
    ("kvm", "media_dir"),
];

/// Data-folder files a backup may hold, by name (BKP-7: installed into this
/// device's `data_dir`, whatever path the backup came from).
/// `secrets.key` (D135) goes with the database: its authenticator secrets are encrypted with it.
pub const DATA_FILES: &[&str] = &["tapkvm.db", "secrets.key", "cert.pem", "key.pem", "cert.self.pem", "key.self.pem", "edid.txt"];

/// Where an archive entry is installed; `None` = not installed (manifest, or
/// not something a restore writes).
pub fn target_of(entry: &str, data_dir: &Path, identity_backup: bool) -> Option<PathBuf> {
    let e = entry.trim_start_matches("./");
    // No `.`/`..` components or empty ones anywhere (tar refuses `..` itself;
    // this rule must not depend on that): `etc/tapkvm/..` would be /etc.
    if e.split('/').any(|c| c == ".." || c == ".") || e.contains("//") || e.starts_with('/') {
        return None;
    }
    for prefix in ["tapkvm-data/", "var/lib/tapkvm/"] {
        if let Some(f) = e.strip_prefix(prefix) {
            return DATA_FILES.contains(&f).then(|| data_dir.join(f));
        }
    }
    let plain = |p: &str| Some(Path::new("/").join(p));
    match e {
        "etc/ssh/sshd_config.d/10-tapkvm.conf" | "etc/modules-load.d/tapkvm-admin.conf" => plain(e),
        "etc/hostname" if identity_backup => plain(e),
        _ if e.starts_with("etc/tapkvm/") && !e.ends_with('/') && !e.contains("/../") => plain(e),
        _ if e.starts_with("etc/NetworkManager/system-connections/") && e.ends_with(".nmconnection") && !e[38..].contains('/') => plain(e),
        _ => None,
    }
}

/// Keep this device's hardware keys in a restored `config.toml`; everything
/// else (ports, limits, logging, names) comes from the backup. Comments and
/// layout of the restored file stay.
pub fn merge_config(restored: &str, current: &str) -> anyhow::Result<String> {
    use toml_edit::{DocumentMut, Item, Table};
    let mut out: DocumentMut = restored.parse().context("the backup's config.toml doesn't parse")?;
    let cur: DocumentMut = current.parse().unwrap_or_default();
    for (table, key) in HOST_KEYS {
        let mine = cur.get(table).and_then(|t| t.get(key)).cloned();
        match mine {
            Some(v) => {
                if !out.contains_table(table) {
                    out[*table] = Item::Table(Table::new());
                }
                out[*table][*key] = v;
            }
            // Not set here (the default applies): don't take the backup's.
            None => {
                if let Some(t) = out.get_mut(table).and_then(|t| t.as_table_mut()) {
                    t.remove(key);
                }
            }
        }
    }
    Ok(out.to_string())
}

/// A restored NetworkManager profile made for this device (PORT-1): client
/// profiles attach to any Wi-Fi interface; the hotspot uses this device's.
pub fn fit_profile(text: &str, wifi_iface: &str) -> String {
    let ap = text.lines().any(|l| l.trim() == "mode=ap");
    let mut out = String::new();
    let mut in_connection = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_connection = t == "[connection]";
        }
        if in_connection && t.starts_with("interface-name=") {
            if ap && !wifi_iface.is_empty() {
                out.push_str(&format!("interface-name={wifi_iface}\n"));
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// One Linux account in a backup's `tapkvm-manifest/accounts.json` (BKP-4): no
/// password hash and no numeric ids, so it fits any distribution.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Account {
    pub name: String,
    pub sudo: bool,
    pub nopasswd: bool,
    #[serde(default)]
    pub keys: Vec<String>,
}

/// The login accounts on this system, for a new backup's manifest.
pub async fn accounts_now() -> Vec<Account> {
    let group = group_members(crate::netd_compliance::sudo_group());
    let nopw = crate::netd_compliance::nopasswd_users();
    let mut v = vec![];
    for p in passwd().iter().filter(|p| is_login_user(p) && p.uid != 0) {
        let sudo = crate::netd_compliance::sudo_allowed(&p.name).await.unwrap_or_else(|| group.contains(&p.name));
        let keys = read_keys(p).unwrap_or_default().into_iter().map(|(line, _)| line).collect();
        v.push(Account { name: p.name.clone(), sudo, nopasswd: nopw.contains(&p.name), keys });
    }
    v
}

// ------------------------------------------------------------- prepare

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Staged {
    token: String,
    created: i64,
    report: Value,
}

/// Free space needed to prepare a restore of `size` bytes: the upload, the
/// decrypted archive and the unpacked files, plus room to spare.
pub fn space_needed(size: u64) -> u64 {
    size.saturating_mul(4).saturating_add(64 * 1024 * 1024)
}

/// Prepare a restore from a file already in the staging folder (`upload`).
pub async fn prepare(upload: PathBuf, passphrase: Option<String>, data_dir: &Path, wifi_iface: &str) -> Res {
    let st = staging(data_dir);
    let archive = st.join("archive.tar.gz");
    let x = st.join("x");
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&x);
    let _ = std::fs::remove_file(st.join("staged.json"));
    // Decrypt (only if every part checks out). The older plain archives are
    // refused (D133): only the encrypted, authenticated format is restored.
    let header = if crate::backup_crypt::is_encrypted(&upload) {
        let (u, a) = (upload.clone(), archive.clone());
        let h = tokio::task::spawn_blocking(move || -> anyhow::Result<crate::backup_crypt::Header> {
            use std::os::unix::fs::OpenOptionsExt;
            let keys = backup_keys().ok();
            let mut input = std::io::BufReader::new(std::fs::File::open(&u)?);
            let out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&a)?;
            let mut out = std::io::BufWriter::new(out);
            let h = crate::backup_crypt::decrypt(&mut input, &mut out, keys.as_ref(), passphrase.as_deref())?;
            out.into_inner().map_err(|e| anyhow::anyhow!("{e}"))?.sync_all()?;
            Ok(h)
        })
        .await?;
        let _ = std::fs::remove_file(&upload);
        match h {
            Ok(h) => Some(h),
            Err(e) => {
                let _ = std::fs::remove_file(&archive);
                return Err(e);
            }
        }
    } else {
        let _ = std::fs::remove_file(&upload);
        anyhow::bail!("not a TapKVM backup: only .tapkvmbak backups can be restored (the older .tar.gz format is no longer accepted)");
    };
    let a = archive.to_string_lossy().into_owned();
    let fail = |e: anyhow::Error| {
        let _ = std::fs::remove_file(&archive);
        let _ = std::fs::remove_dir_all(&x);
        e
    };
    let list = run("tar", &["-tzf", &a], 120).await.map_err(|e| fail(anyhow::anyhow!("not a valid backup archive: {e}")))?;
    if let Some(bad) = list.lines().find(|e| !restore_entry_allowed(e)) {
        return Err(fail(anyhow::anyhow!("backup contains an unexpected path: {bad}")));
    }
    let types = run("tar", &["-tvzf", &a], 120).await.map_err(|e| fail(anyhow::anyhow!("could not list the backup: {e}")))?;
    restore_types_ok(&types).map_err(|e| fail(anyhow::anyhow!(e)))?;
    std::fs::create_dir_all(&x)?;
    run("tar", &["-C", &x.to_string_lossy(), "-xzf", &a], 120)
        .await
        .map_err(|e| fail(anyhow::anyhow!("could not unpack the backup: {e}")))?;
    let db = ["tapkvm-data/tapkvm.db", "var/lib/tapkvm/tapkvm.db"].iter().map(|p| x.join(p)).find(|p| p.is_file());
    let Some(db) = db else {
        return Err(fail(anyhow::anyhow!("the backup has no database")));
    };
    // The database opens and is intact (BKP-8 "verify").
    let check: Result<String, String> = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| c.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)))
        .map_err(|e| e.to_string());
    if check.as_deref() != Ok("ok") {
        return Err(fail(anyhow::anyhow!("the backup's database is damaged ({})", check.unwrap_or_else(|e| e))));
    }
    // D92: a backup made by a newer TapKVM is refused before anything changes.
    let version = backup_version(&db);
    if let Some(v) = &version
        && crate::restore_sync::is_newer(v)
    {
        return Err(fail(anyhow::anyhow!(
            "this backup was made by TapKVM {v}, newer than this TapKVM {}: update TapKVM first (System → Update), then restore it",
            env!("CARGO_PKG_VERSION")
        )));
    }
    // What differs because it describes the hardware (kept from this device).
    let mut host_diffs = vec![];
    if let (Ok(r), Ok(c)) = (std::fs::read_to_string(x.join("etc/tapkvm/config.toml")), std::fs::read_to_string("/etc/tapkvm/config.toml"))
    {
        let (r, c): (toml_edit::DocumentMut, toml_edit::DocumentMut) = (r.parse().unwrap_or_default(), c.parse().unwrap_or_default());
        for (t, k) in HOST_KEYS {
            let get = |d: &toml_edit::DocumentMut| d.get(t).and_then(|x| x.get(k)).map(|v| v.to_string().trim().to_string());
            let (b, m) = (get(&r), get(&c));
            if b.is_some() && b != m {
                host_diffs.push(json!({ "key": format!("{t}.{k}"), "backup": b, "kept": m }));
            }
        }
    }
    let mut warnings = vec![];
    // D111: an unencrypted archive is not authenticated, so anyone can write
    // one. Its account list would create Linux accounts with sudo and SSH keys
    // on "identity = backup", which is a way in. Plain archives come from
    // before encrypted backups (D107) and never had that list anyway, so it is
    // dropped here and only the encrypted (authenticated) format can replay
    // accounts.
    if header.is_none() && x.join("tapkvm-manifest").exists() {
        std::fs::remove_dir_all(x.join("tapkvm-manifest"))?;
        warnings.push(
            "unencrypted backup: its Linux account list is ignored (only encrypted backups can create accounts or grant sudo)".to_string(),
        );
    }
    let accounts: Vec<Account> = std::fs::read_to_string(x.join("tapkvm-manifest/accounts.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let profiles: Vec<String> = std::fs::read_dir(x.join("etc/NetworkManager/system-connections"))
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    let hostname = std::fs::read_to_string(x.join("etc/hostname")).ok().map(|h| h.trim().to_string());
    let here = crate::board::current().id.clone();
    if let Some(h) = &header {
        if !h.board.is_empty() && h.board != here {
            warnings.push(format!("made on a different board ({}); this one is {here}", h.board));
        }
        if !h.os.is_empty() && crate::distro::current().is_some_and(|o| o.id != h.os) {
            warnings.push(format!("made on another operating system ({})", h.os));
        }
    }
    if !profiles.is_empty() && !wifi_iface.is_empty() {
        warnings.push(format!("{} Wi-Fi profile(s) will attach to any Wi-Fi interface; the hotspot uses {wifi_iface}", profiles.len()));
    }
    let report = json!({
        "version": version, "created": header.as_ref().map(|h| h.created), "kind": header.as_ref().map(|h| h.kind.clone()),
        "board": header.as_ref().map(|h| h.board.clone()), "os": header.as_ref().map(|h| h.os.clone()),
        "host": header.as_ref().map(|h| h.host.clone()), "encrypted": header.is_some(),
        "entries": list.lines().count(), "hostname": hostname, "linux_accounts": accounts.iter().map(|a| &a.name).collect::<Vec<_>>(),
        "wifi_profiles": profiles.len(), "kept_settings": host_diffs, "warnings": warnings,
    });
    let token = hex::encode(rand::random::<[u8; 16]>());
    let staged = Staged { token: token.clone(), created: crate::db::unix_now(), report: report.clone() };
    std::fs::write(st.join("staged.json"), serde_json::to_vec(&staged)?)?;
    // Never applied: remove the decrypted files once the hour is up.
    let (st2, t2) = (st.clone(), token.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3600)).await;
        let same = std::fs::read(st2.join("staged.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Staged>(&b).ok())
            .is_some_and(|s| s.token == t2);
        if same {
            let _ = std::fs::remove_dir_all(&st2);
        }
    });
    Ok(json!({ "token": token, "report": report }))
}

/// Make a staging folder with room for a restore of `size` bytes (PORT-5).
pub fn make_staging(data_dir: &Path, size: u64) -> anyhow::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let st = staging(data_dir);
    // A restore prepared earlier and never applied: start over.
    let _ = std::fs::remove_dir_all(&st);
    std::fs::create_dir_all(&st)?;
    std::fs::set_permissions(&st, std::fs::Permissions::from_mode(0o700))?;
    let (free, _) = crate::storage_locations::space(&st.to_string_lossy());
    if let Some(free) = free {
        anyhow::ensure!(
            free >= space_needed(size),
            "not enough free space on the data disk to prepare this restore ({} MB free, {} MB needed)",
            free / 1_048_576,
            space_needed(size) / 1_048_576
        );
    }
    Ok(st)
}

// --------------------------------------------------------------- apply

/// Start applying a prepared restore. Answers at once; the work runs on (the
/// server is stopped and started), and its result is in [`MARKER`].
pub async fn apply(token: &str, identity: &str, data_dir: &Path, https_port: u16, wifi_iface: &str) -> Res {
    anyhow::ensure!(["keep", "backup"].contains(&identity), "identity must be keep or backup");
    let st = staging(data_dir);
    let staged: Staged =
        serde_json::from_slice(&std::fs::read(st.join("staged.json")).map_err(|_| anyhow::anyhow!("no restore is prepared"))?)?;
    anyhow::ensure!(staged.token == token, "this restore was prepared again since; check it once more");
    anyhow::ensure!(crate::db::unix_now() - staged.created < 3600, "this restore was prepared over an hour ago; prepare it again");
    let (d, id, w) = (data_dir.to_path_buf(), identity.to_string(), wifi_iface.to_string());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let r = apply_now(&d, &id, https_port, &w).await;
        match &r {
            Ok(()) => tracing::warn!("restore applied (identity: {id})"),
            Err(e) => tracing::error!("restore failed and was rolled back: {e:#}"),
        }
        let _ = std::fs::remove_dir_all(staging(&d));
    });
    Ok(json!({ "applying": true, "identity": identity }))
}

/// Write a restored file: an existing file keeps its own owner and mode (the
/// service reads `config.toml` as its own account); a new one gets
/// [`mode_for`], owned by root. Never what the archive says (BKP-9).
fn write_mode(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let old = std::fs::metadata(path).ok();
    let tmp = path.with_extension("restore-tmp");
    std::fs::write(&tmp, bytes)?;
    match &old {
        Some(m) => {
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(m.mode() & 0o7777))?;
            let _ = std::os::unix::fs::chown(&tmp, Some(m.uid()), Some(m.gid()));
        }
        None => std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?,
    }
    std::fs::rename(&tmp, path)
}

/// The mode a new restored file gets.
fn mode_for(target: &Path) -> u32 {
    let s = target.to_string_lossy();
    if s.ends_with(".pem") && s.contains("key") || s.ends_with(".db") || s.contains("system-connections") || s.contains("/etc/tapkvm/") {
        0o600
    } else {
        0o644
    }
}

async fn apply_now(data_dir: &Path, identity: &str, https_port: u16, wifi_iface: &str) -> anyhow::Result<()> {
    let st = staging(data_dir);
    let x = st.join("x");
    let rollback = st.join("rollback");
    let backup_identity = identity == "backup";
    // Every file the restore will write, from the unpacked archive.
    let mut plan: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    for e in walk(&x) {
        let rel = e.strip_prefix(&x).unwrap_or(&e).to_string_lossy().into_owned();
        if let Some(t) = target_of(&rel, data_dir, backup_identity) {
            plan.insert(t, e);
        }
    }
    let marker = |state: &str, err: Option<String>| {
        let m = json!({ "state": state, "identity": identity, "at": crate::db::unix_now(), "error": err });
        let _ = std::fs::write(data_dir.join(MARKER), m.to_string());
    };
    let _ = run("systemctl", &["stop", "tapkvm-server"], 30).await;
    let created = save_for_rollback(&plan, &rollback)?;
    let db = data_dir.join("tapkvm.db");
    // The database being replaced, for the audit entries and (identity keep)
    // the accounts the server carries over at start.
    let before = db.with_extension("db.before-restore");
    if db.exists() {
        std::fs::copy(&db, &before)?;
    }
    let result: anyhow::Result<()> = async {
        write_plan(&plan, &rollback, Path::new("/etc/tapkvm/config.toml"), wifi_iface)?;
        if db.exists() {
            crate::db::forget_generations(&db);
        }
        // D109: default SELinux labels for everything installed.
        let written: Vec<&Path> = plan.keys().map(PathBuf::as_path).collect();
        crate::selinux::relabel(&written, false);
        // Restored data files belong to whoever owns the data folder (the
        // service account, whatever its name).
        if let Ok(m) = std::fs::metadata(data_dir) {
            use std::os::unix::fs::MetadataExt;
            let owner = format!("{}:{}", m.uid(), m.gid());
            let _ = run("chown", &["-R", &owner, &data_dir.to_string_lossy()], 30).await;
        }
        let _ = run("nmcli", &["connection", "reload"], 30).await;
        // G6: never lock SSH out with a restored "password login off".
        if let Ok(t) = std::fs::read_to_string(SSHD_DROPIN) {
            let any_key = passwd().iter().filter(|p| is_login_user(p)).any(|p| read_keys(p).map(|k| !k.is_empty()).unwrap_or(false));
            if let Some(safe) = sshd_dropin_safe(&t, any_key) {
                std::fs::write(SSHD_DROPIN, safe)?;
                tracing::warn!("restore: SSH password login kept on: the backup turns it off, but no account here has an SSH key yet");
            }
            if let Err(e) = super::ssh::reload_sshd().await {
                tracing::warn!("restore: {e}");
            }
        }
        if backup_identity {
            replay_accounts(&x).await;
            if let Ok(h) = std::fs::read_to_string(x.join("etc/hostname")) {
                let h = h.trim();
                if !h.is_empty() && h.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
                    let _ = run("hostnamectl", &["set-hostname", h], 30).await;
                }
            }
        }
        marker("applied", None);
        run("systemctl", &["start", "tapkvm-server"], 30).await?;
        anyhow::ensure!(answering(https_port, 90).await, "the service didn't come back within 90 s");
        Ok(())
    }
    .await;
    if let Err(e) = &result {
        // Put everything back as it was (BKP-8).
        let _ = run("systemctl", &["stop", "tapkvm-server"], 30).await;
        put_back(&plan, &rollback, &created);
        let _ = std::fs::remove_file(&before);
        if db.exists() {
            crate::db::forget_generations(&db);
        }
        let _ = run("nmcli", &["connection", "reload"], 30).await;
        marker("rolled_back", Some(format!("{e:#}")));
        let _ = run("systemctl", &["start", "tapkvm-server"], 30).await;
    }
    result
}

/// Copy every file the restore will replace into `rollback` (by its index in
/// the plan) and return the targets that don't exist yet, so a failed restore
/// can put back exactly what was there (BKP-8).
fn save_for_rollback(plan: &BTreeMap<PathBuf, PathBuf>, rollback: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(rollback)?;
    let mut created = vec![];
    for (i, t) in plan.keys().enumerate() {
        if t.exists() {
            std::fs::copy(t, rollback.join(i.to_string()))?;
        } else {
            created.push(t.clone());
        }
    }
    Ok(created)
}

/// Write every planned file: the config file merged with the current one
/// (`config` is its path), Wi-Fi profiles fitted to this device, everything
/// else as it is in the backup. Stops at the first failure.
fn write_plan(plan: &BTreeMap<PathBuf, PathBuf>, rollback: &Path, config: &Path, wifi_iface: &str) -> anyhow::Result<()> {
    for (t, from) in plan {
        let bytes = std::fs::read(from)?;
        let bytes = if t == config {
            let current = std::fs::read_to_string(rollback_of(plan, rollback, t)).unwrap_or_default();
            merge_config(&String::from_utf8_lossy(&bytes), &current)?.into_bytes()
        } else if t.to_string_lossy().contains("/system-connections/") {
            fit_profile(&String::from_utf8_lossy(&bytes), wifi_iface).into_bytes()
        } else {
            bytes
        };
        write_mode(t, &bytes, mode_for(t)).map_err(|e| anyhow::anyhow!("{}: {e}", t.display()))?;
    }
    Ok(())
}

/// Undo [`write_plan`]: saved files back, files the restore created removed,
/// and no temporary files left behind.
fn put_back(plan: &BTreeMap<PathBuf, PathBuf>, rollback: &Path, created: &[PathBuf]) {
    for (i, t) in plan.keys().enumerate() {
        let saved = rollback.join(i.to_string());
        if saved.exists() {
            let _ = std::fs::copy(&saved, t);
        }
        let _ = std::fs::remove_file(t.with_extension("restore-tmp"));
    }
    for t in created {
        let _ = std::fs::remove_file(t);
    }
}

/// The copy of `target` taken before the restore (its index in the plan).
fn rollback_of(plan: &BTreeMap<PathBuf, PathBuf>, rollback: &Path, target: &Path) -> PathBuf {
    let i = plan.keys().position(|k| k == target).unwrap_or(usize::MAX);
    rollback.join(i.to_string())
}

/// Every regular file under `dir`.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => out.push(e.path()),
                _ => {}
            }
        }
    }
    out
}

/// Is the server accepting connections on its HTTPS port? Waits up to `secs`.
async fn answering(port: u16, secs: u64) -> bool {
    for _ in 0..secs / 2 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let active = run("systemctl", &["is-active", "--quiet", "tapkvm-server"], 10).await.is_ok();
        if active && tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return true;
        }
    }
    false
}

/// Identity = backup: create the backup's Linux accounts that are missing,
/// give them their sudo rights and add their SSH keys. Additive only: nothing
/// on this device is removed. New accounts have no password (keys, or set one
/// on the Linux users page).
async fn replay_accounts(x: &Path) {
    let Ok(t) = std::fs::read_to_string(x.join("tapkvm-manifest/accounts.json")) else { return };
    let Ok(list) = serde_json::from_str::<Vec<Account>>(&t) else { return };
    for a in list {
        if !valid_linux_name(&a.name) {
            continue;
        }
        if user(&a.name).is_err()
            && let Err(e) = create_linux_user(&a.name, None, false).await
        {
            tracing::warn!("restore: could not create Linux account {}: {e}", a.name);
            continue;
        }
        if a.sudo {
            let _ = crate::netd_compliance::grant_sudo(&a.name).await;
        }
        if a.nopasswd {
            let _ = crate::netd_compliance::set_sudo_nopasswd(&a.name, true).await;
        }
        for k in &a.keys {
            if let Err(e) = add_ssh_key(&a.name, k) {
                tracing::warn!("restore: SSH key for {}: {e}", a.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A restore that fails half-way leaves every file exactly as it was:
    /// replaced files have their old contents and mode, files it created are
    /// gone, and no temporary files are left (BKP-8).
    #[test]
    fn a_failed_restore_puts_every_file_back() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::testtmp::dir("restore-rollback");
        let (x, live, rb) = (d.join("x"), d.join("live"), d.join("rollback"));
        for p in [&x, &live] {
            std::fs::create_dir_all(p).unwrap();
        }
        // Live: a config file (0644) and a key (0600); the backup also brings a new file.
        let cfg = live.join("config.toml");
        std::fs::write(&cfg, "[server]\nname = \"here\"\nhttps_port = 443\n").unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o644)).unwrap();
        let key = live.join("a-key.pem");
        std::fs::write(&key, "OLD KEY").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let new = live.join("new/notes.txt");
        // The last target can't be written: its parent is a file.
        let blocked = live.join("config.toml/inside");
        for (n, body) in [("cfg", "[server]\nname = \"backup\"\n"), ("key", "NEW KEY"), ("new", "hello"), ("zz", "x")] {
            std::fs::write(x.join(n), body).unwrap();
        }
        let plan: BTreeMap<PathBuf, PathBuf> =
            [(cfg.clone(), x.join("cfg")), (key.clone(), x.join("key")), (new.clone(), x.join("new")), (blocked.clone(), x.join("zz"))]
                .into();
        let created = save_for_rollback(&plan, &rb).unwrap();
        assert_eq!(created, vec![blocked.clone(), new.clone()], "in plan order");
        let err = write_plan(&plan, &rb, &cfg, "wlan0").unwrap_err().to_string();
        assert!(err.contains("inside"), "says which file failed: {err}");
        assert_eq!(std::fs::read_to_string(&key).unwrap(), "NEW KEY", "the failure came after some writes");
        put_back(&plan, &rb, &created);
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "[server]\nname = \"here\"\nhttps_port = 443\n");
        assert_eq!(std::fs::read_to_string(&key).unwrap(), "OLD KEY");
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600, "mode kept");
        assert!(!new.exists(), "files the restore created are removed");
        let leftovers: Vec<_> = walk(&live).into_iter().filter(|p| p.to_string_lossy().contains("restore-tmp")).collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        // Retry (the blocking file dealt with), reusing the rollback folder the
        // failed attempt left: everything is written, nothing stale is restored.
        let mut plan2 = plan.clone();
        plan2.remove(&blocked);
        let created2 = save_for_rollback(&plan2, &rb).unwrap();
        assert_eq!(created2, vec![new.clone()]);
        write_plan(&plan2, &rb, &cfg, "wlan0").unwrap();
        assert_eq!(std::fs::read_to_string(&key).unwrap(), "NEW KEY");
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "hello");
        assert!(std::fs::read_to_string(&cfg).unwrap().contains("name = \"backup\""));
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600, "mode kept on the retry too");
        // And the retry can itself be undone to the state before it.
        put_back(&plan2, &rb, &created2);
        assert_eq!(std::fs::read_to_string(&key).unwrap(), "OLD KEY");
        assert!(!new.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A restore that succeeds writes every file, merges the config file
    /// with this device's (keeping what must not move), keeps an existing
    /// file's mode and gives a new key file 0600.
    #[test]
    fn a_successful_restore_writes_merged_files_with_safe_modes() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::testtmp::dir("restore-apply");
        let (x, live, rb) = (d.join("x"), d.join("live"), d.join("rollback"));
        for p in [&x, &live] {
            std::fs::create_dir_all(p).unwrap();
        }
        let cfg = live.join("config.toml");
        std::fs::write(&cfg, "[server]\nname = \"here\"\n").unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::fs::write(x.join("cfg"), "[server]\nname = \"backup\"\n").unwrap();
        std::fs::write(x.join("key"), "KEY").unwrap();
        let key = live.join("tls/server-key.pem");
        let plan: BTreeMap<PathBuf, PathBuf> = [(cfg.clone(), x.join("cfg")), (key.clone(), x.join("key"))].into();
        let created = save_for_rollback(&plan, &rb).unwrap();
        write_plan(&plan, &rb, &cfg, "wlan0").unwrap();
        let merged = std::fs::read_to_string(&cfg).unwrap();
        assert_eq!(merged, merge_config("[server]\nname = \"backup\"\n", "[server]\nname = \"here\"\n").unwrap(), "merged, not copied");
        assert_eq!(std::fs::metadata(&cfg).unwrap().permissions().mode() & 0o777, 0o640, "existing file keeps its mode");
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600, "new key file is private");
        assert_eq!(created, vec![key]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// D133 (and D111): a plain archive, hand-made or from before encrypted
    /// backups, is refused outright and leaves nothing staged.
    #[tokio::test]
    async fn an_unencrypted_archive_is_refused() {
        let d = crate::testtmp::dir("plain-restore");
        let src = d.join("src");
        std::fs::create_dir_all(src.join("tapkvm-data")).unwrap();
        std::fs::write(src.join("tapkvm-data/tapkvm.db"), b"x").unwrap();
        let data = d.join("data");
        std::fs::create_dir_all(staging(&data)).unwrap();
        let upload = staging(&data).join("upload");
        let st = std::process::Command::new("tar")
            .args(["-czf", &upload.to_string_lossy(), "-C", &src.to_string_lossy(), "tapkvm-data"])
            .status()
            .unwrap();
        assert!(st.success());
        let e = prepare(upload.clone(), None, &data, "").await.unwrap_err().to_string();
        assert!(e.contains("only .tapkvmbak"), "{e}");
        assert!(!upload.exists() && !staging(&data).join("archive.tar.gz").exists() && !staging(&data).join("x").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hardware_keys_stay_with_the_device() {
        let backup = "# from the Pi\n[server]\nhttps_port = 8443\ndata_dir = \"/var/lib/tapkvm\"\n[video]\ndevice = \"/dev/video0\"\nfps = 25\n[network]\nwifi_iface = \"wlan0\"\n";
        let here = "[server]\ndata_dir = \"/data/tapkvm\"\n[video]\ndevice = \"/dev/video2\"\n[network]\nwifi_iface = \"wlp2s0\"\n";
        let m = merge_config(backup, here).unwrap();
        assert!(m.starts_with("# from the Pi"), "comments stay: {m}");
        assert!(m.contains("https_port = 8443") && m.contains("fps = 25"), "the backup's own settings: {m}");
        assert!(m.contains("\"/data/tapkvm\"") && m.contains("\"/dev/video2\"") && m.contains("\"wlp2s0\""), "this device's hardware: {m}");
        assert!(!m.contains("wlan0") && !m.contains("/dev/video0"), "{m}");
        // A key this device leaves at its default isn't taken from the backup.
        let m = merge_config(backup, "").unwrap();
        assert!(!m.contains("wifi_iface") && !m.contains("/dev/video0"), "{m}");
    }

    #[test]
    fn wifi_profiles_fit_any_interface_and_the_hotspot_this_one() {
        let client = crate::netd::nm::wifi_keyfile("u1", "Home", "wlan0", "secret", "wpa-psk");
        let f = fit_profile(&client, "wlp2s0");
        assert!(!f.contains("interface-name"), "client profiles attach to any Wi-Fi: {f}");
        assert!(f.contains(&format!("ssid={}", crate::netd::nm::keyfile_ssid("Home"))) && f.contains("psk=secret"), "the rest stays: {f}");
        let ap = crate::netd::nm::hotspot_keyfile("u2", "TapKVM-Setup", "wlan0", "secretpass");
        let f = fit_profile(&ap, "wlp2s0");
        assert!(f.contains("interface-name=wlp2s0") && !f.contains("wlan0"), "{f}");
    }

    #[test]
    fn only_known_files_are_installed_wherever_the_data_folder_is() {
        let d = Path::new("/data/tapkvm");
        assert_eq!(target_of("tapkvm-data/tapkvm.db", d, false), Some(PathBuf::from("/data/tapkvm/tapkvm.db")));
        assert_eq!(target_of("var/lib/tapkvm/cert.pem", d, false), Some(PathBuf::from("/data/tapkvm/cert.pem")), "older backups");
        assert_eq!(target_of("var/lib/tapkvm/storage/x", d, false), None, "only the known data files");
        assert_eq!(target_of("etc/tapkvm/config.toml", d, false), Some(PathBuf::from("/etc/tapkvm/config.toml")));
        assert_eq!(target_of("etc/hostname", d, false), None, "identity keep: this device's name stays");
        assert_eq!(target_of("etc/hostname", d, true), Some(PathBuf::from("/etc/hostname")));
        assert_eq!(target_of("tapkvm-manifest/accounts.json", d, true), None, "replayed, not installed");
        assert!(target_of("etc/NetworkManager/system-connections/tapkvm-home.nmconnection", d, false).is_some());
        assert_eq!(target_of("etc/passwd", d, true), None);
        assert_eq!(target_of("etc/tapkvm/../shadow", d, true), None);
        for bad in [
            "etc/tapkvm/..",
            "etc/tapkvm/sub/..",
            "etc/tapkvm/./x",
            "etc/tapkvm//x",
            "/etc/tapkvm/x",
            "tapkvm-data/../tapkvm.db",
            "etc/NetworkManager/system-connections/...nmconnection/..",
        ] {
            assert_eq!(target_of(bad, d, true), None, "{bad}");
        }
        assert_eq!(
            target_of("./etc/tapkvm/config.toml", d, false),
            Some(PathBuf::from("/etc/tapkvm/config.toml")),
            "tar's ./ prefix is fine"
        );
    }

    #[test]
    fn restored_files_get_safe_modes() {
        assert_eq!(mode_for(Path::new("/var/lib/tapkvm/key.pem")), 0o600);
        assert_eq!(mode_for(Path::new("/var/lib/tapkvm/tapkvm.db")), 0o600);
        assert_eq!(mode_for(Path::new("/etc/NetworkManager/system-connections/a.nmconnection")), 0o600);
        assert_eq!(mode_for(Path::new("/var/lib/tapkvm/cert.pem")), 0o644);
        assert_eq!(space_needed(100 * 1024 * 1024), 464 * 1024 * 1024);
    }
}
