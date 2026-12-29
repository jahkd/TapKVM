//! Staged restore with a preflight and rollback (DECISIONS.md D108; external
//! audit BKP-3, BKP-4, BKP-7, BKP-8, BKP-9, PORT-1, PORT-5, LOG-1).
//!
//! Two steps, so nothing changes until the admin has seen what a backup holds:
//!
//! 1. **Prepare** ([`prepare`]): the backup (an encrypted `.tapkvmbak`; the
//!    older plain `.tar.gz` is no longer accepted, D133) is decrypted and unpacked into a staging folder on
//!    disk ([`STAGING`], never RAM: PORT-5) that only root can enter, every
//!    entry and type is checked, the database is opened and checked, and a report comes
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

use super::safe;
use super::*;
use anyhow::Context;
use std::collections::BTreeMap;

/// The result file the server reads once at start (LOG-1).
pub const MARKER: &str = "restore-result.json";
/// Where a restore is prepared: on disk, below a folder of root. Not in the
/// data folder: the server owns that one, so it could put its own files in
/// place of the checked ones (1.2.0 re-audit).
pub const STAGING: &str = "/var/lib/tapkvm-restore";

/// [`STAGING`]; for tests, a folder beside their data folder.
pub fn staging(data_dir: &Path) -> PathBuf {
    if cfg!(test) { data_dir.with_extension("restore-staging") } else { PathBuf::from(STAGING) }
}

/// The staging folders in use now.
static IN_USE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]);

/// Holds the staging folder for one task: a second preparation cannot change
/// the files that the first one checked, or that a restore installs.
pub struct Claim(PathBuf);

impl Drop for Claim {
    fn drop(&mut self) {
        IN_USE.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| p != &self.0);
    }
}

pub fn claim(data_dir: &Path) -> anyhow::Result<Claim> {
    let st = staging(data_dir);
    let mut v = IN_USE.lock().unwrap_or_else(|e| e.into_inner());
    anyhow::ensure!(!v.contains(&st), "another restore is in progress. Wait until it ends.");
    v.push(st.clone());
    Ok(Claim(st))
}

/// Is a restore prepared or applied now?
pub fn running(data_dir: &Path) -> bool {
    IN_USE.lock().unwrap_or_else(|e| e.into_inner()).contains(&staging(data_dir))
}

/// At the start of the helper: remove the staging folder that releases up to
/// 1.1.6 left in the data folder, and a restore prepared over an hour ago. The
/// copies of an interrupted restore (`rollback`) stay for root.
pub fn clear_leftovers(data_dir: &Path) {
    let _ = safe::remove_any(&data_dir.join(".restore"));
    let st = staging(data_dir);
    if st.join("rollback").exists() {
        tracing::warn!("restore: a restore was interrupted. The files it replaced are in {}/rollback", st.display());
        return;
    }
    let fresh = std::fs::read(st.join("staged.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Staged>(&b).ok())
        .is_some_and(|s| crate::db::unix_now() - s.created < 3600);
    if !fresh && let Err(e) = safe::remove_any(&st) {
        tracing::warn!("restore: {}: {e}", st.display());
    }
}

/// `config.toml` keys that describe this device's hardware and installation,
/// kept from the device being restored onto (BKP-8, PORT-1).
pub const HOST_KEYS: &[(&str, &str)] = &[
    ("board", "id"),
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
/// `secrets.key` (D135) goes with the accounts: their authenticator secrets are encrypted with it.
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
            // The accounts of this device stay with the key that opens their authenticator secrets.
            let ours = f == crate::secretbox::KEY_FILE && !identity_backup;
            return (DATA_FILES.contains(&f) && !ours).then(|| data_dir.join(f));
        }
    }
    let plain = |p: &str| Some(Path::new("/").join(p));
    match e {
        "etc/ssh/sshd_config.d/10-tapkvm.conf" | "etc/modules-load.d/tapkvm-admin.conf" => plain(e),
        "etc/hostname" if identity_backup => plain(e),
        // The keys for backups: [`crate::backup_crypt::keep_older`] adds those of the backup.
        "etc/tapkvm/backup-device.key" | "etc/tapkvm/backup-device.older" => None,
        // How this device was installed: its USB, serial and Wi-Fi choices.
        "etc/tapkvm/install.env" => None,
        // The keys that sign updates come from this device's installer only
        // (1.2.0 audit): a backup can't add a key that root then trusts.
        _ if e.starts_with("etc/tapkvm/update-keys/") => None,
        // Only root on this box locks or unlocks the admin page over the internet (D188).
        _ if e.strip_prefix("etc/tapkvm/") == Some(crate::tunnel::LOCK) => None,
        _ if e.starts_with("etc/tapkvm/") && !e.ends_with('/') && !e.contains("/../") => plain(e),
        _ if e.starts_with("etc/NetworkManager/system-connections/") && e.ends_with(".nmconnection") && !e[38..].contains('/') => plain(e),
        _ => None,
    }
}

/// `config.toml` tables that hold root's own policy, kept whole from this
/// device (1.2.0 audit). `[terminal]` decides who gets a shell (D113): a
/// backup must not change that.
pub const ROOT_TABLES: &[&str] = &["terminal"];

/// Keep this device's hardware keys and root policy tables in a restored
/// `config.toml`; everything else (ports, limits, logging, names) comes from
/// the backup. Comments and layout of the restored file stay.
pub fn merge_config(restored: &str, current: &str) -> anyhow::Result<String> {
    use toml_edit::{DocumentMut, Item, Table};
    // An inline table (`kvm = { … }`) becomes a normal one, so that the rules
    // below see its keys (1.2.0 re-audit). Anything else at that name goes.
    fn normal_tables(doc: &mut DocumentMut) {
        let mut names: Vec<&str> = HOST_KEYS.iter().map(|(t, _)| *t).collect();
        names.dedup();
        for name in names {
            if doc.get(name).is_some_and(|i| !i.is_table())
                && let Some(Ok(t)) = doc.remove(name).map(Item::into_table)
            {
                doc.insert(name, Item::Table(t));
            }
        }
    }
    let mut out: DocumentMut = restored.parse().context("the backup's config.toml does not parse")?;
    let mut cur: DocumentMut = current.parse().unwrap_or_default();
    normal_tables(&mut out);
    normal_tables(&mut cur);
    for table in ROOT_TABLES {
        out.remove(table);
        if let Some(mine) = cur.get(table) {
            out[*table] = mine.clone();
        }
    }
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
    let text = out.to_string();
    // Whatever form the file has, read it as the server does and compare.
    let value = |t: &str| t.parse::<toml::Table>().context("the merged config.toml does not parse");
    let (new, mine) = (value(&text)?, value(&cur.to_string())?);
    for (table, key) in HOST_KEYS {
        let get = |v: &toml::Table| v.get(*table).and_then(|t| t.get(*key)).cloned();
        anyhow::ensure!(get(&new) == get(&mine), "the backup's config.toml changes {table}.{key}, which belongs to this device");
    }
    for table in ROOT_TABLES {
        anyhow::ensure!(new.get(*table) == mine.get(*table), "the backup's config.toml changes [{table}], which belongs to this device");
    }
    Ok(text)
}

/// Two archive entries that end up as one file, if any: only one of them is
/// what [`prepare`] checked (1.2.0 re-audit).
fn duplicate_entry(list: &str) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for e in list.lines().filter(|e| !e.ends_with('/')) {
        let parts: PathBuf = Path::new(e).components().filter(|c| matches!(c, Component::Normal(_))).collect();
        let name = parts.to_string_lossy();
        let key = target_of(&name, Path::new("/data"), true).unwrap_or_else(|| parts.clone());
        if !seen.insert(key) {
            return Some(name.into_owned());
        }
    }
    None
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
    prepare_in(upload, passphrase, data_dir, wifi_iface, Path::new("/etc/tapkvm/config.toml")).await
}

/// [`prepare`], comparing with this device's configuration at `current_config`.
pub(crate) async fn prepare_in(
    upload: PathBuf,
    passphrase: Option<String>,
    data_dir: &Path,
    wifi_iface: &str,
    current_config: &Path,
) -> Res {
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
    if let Some(twice) = duplicate_entry(&list) {
        return Err(fail(anyhow::anyhow!("the backup has two entries for one file: {twice}")));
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
            "this backup was made by TapKVM {v}, newer than this TapKVM {}: update TapKVM first (System → Maintenance → Update TapKVM), then restore it",
            env!("CARGO_PKG_VERSION")
        )));
    }
    // What differs because it describes the hardware (kept from this device).
    let mut host_diffs = vec![];
    let mut warnings = vec![];
    // The same for the certificate: with a damaged one, each restore would be rolled back.
    for folder in ["tapkvm-data", "var/lib/tapkvm"] {
        for (c, k) in [("cert.pem", "key.pem"), ("cert.self.pem", "key.self.pem")] {
            let (c, k) = (x.join(folder).join(c), x.join(folder).join(k));
            let text = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            if (c.exists() || k.exists())
                && let Err(e) = crate::tls::validate_pair(&text(&c), &text(&k))
            {
                let _ = (std::fs::remove_file(&c), std::fs::remove_file(&k));
                warnings.push(format!("the certificate in the backup is damaged, so this device keeps its own ({e})"));
            }
        }
    }
    if let Ok(now) = std::fs::read_to_string(data_dir.join("cert.pem"))
        && ["tapkvm-data", "var/lib/tapkvm"].iter().any(|f| std::fs::read_to_string(x.join(f).join("cert.pem")).is_ok_and(|c| c != now))
    {
        warnings.push("the certificate changes to that of the backup. Apps that know this device then ask you to accept it.".into());
    }
    let files = (std::fs::read_to_string(x.join("etc/tapkvm/config.toml")), std::fs::read_to_string(current_config));
    if let (Ok(r), c) = &files {
        // The configuration as it will be. The server could not start with a damaged one.
        let c = c.as_deref().unwrap_or_default();
        let now = toml::from_str::<crate::config::Config>(c).unwrap_or_default();
        let will = merge_config(r, c).and_then(|m| Ok(toml::from_str::<crate::config::Config>(&m)?));
        if let Err(e) = &will {
            std::fs::remove_file(x.join("etc/tapkvm/config.toml")).map_err(|e| fail(e.into()))?;
            let why = format!("{e:#}");
            let why = why.lines().next().unwrap_or_default();
            warnings.push(format!("the configuration in the backup cannot be used, so this device keeps its own ({why})"));
        }
        if let Ok(will) = will
            && will.server.https_port != now.server.https_port
        {
            warnings.push(format!(
                "the admin page moves from port {} to port {}. After the restore, open https://<address>:{}.",
                now.server.https_port, will.server.https_port, will.server.https_port
            ));
        }
    }
    if let (Ok(r), Ok(c)) = files {
        let (r, c): (toml_edit::DocumentMut, toml_edit::DocumentMut) = (r.parse().unwrap_or_default(), c.parse().unwrap_or_default());
        for (t, k) in HOST_KEYS {
            let get = |d: &toml_edit::DocumentMut| d.get(t).and_then(|x| x.get(k)).map(|v| v.to_string().trim().to_string());
            let (b, m) = (get(&r), get(&c));
            if b.is_some() && b != m {
                host_diffs.push(json!({ "key": format!("{t}.{k}"), "backup": b, "kept": m }));
            }
        }
    }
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
            warnings.push(format!("made on a different board ({}). This board is {here}.", h.board));
        }
        if !h.os.is_empty() && crate::distro::current().is_some_and(|o| o.id != h.os) {
            warnings.push(format!("made on another operating system ({})", h.os));
        }
    }
    if !profiles.is_empty() && !wifi_iface.is_empty() {
        warnings.push(format!("{} Wi-Fi profile(s) attach to any Wi-Fi interface. The hotspot uses {wifi_iface}.", profiles.len()));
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
    let (st2, t2, d2) = (st.clone(), token.clone(), data_dir.to_path_buf());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3600)).await;
        // In use: a restore removes the folder itself, a new preparation starts over.
        let Ok(_one) = claim(&d2) else { return };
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
    let st = staging(data_dir);
    // Up to 1.1.6 the staging folder was in the data folder.
    let _ = safe::remove_any(&data_dir.join(".restore"));
    // A restore prepared earlier and never applied: start over.
    safe::private_dir(&st)?;
    let (free, _) = crate::storage_locations::space(&st.to_string_lossy());
    if let Some(free) = free {
        anyhow::ensure!(
            free >= space_needed(size),
            "not enough free space in /var/lib to prepare this restore ({} MB free, {} MB needed)",
            free / 1_048_576,
            space_needed(size) / 1_048_576
        );
    }
    Ok(st)
}

// --------------------------------------------------------------- apply

/// Start applying a prepared restore. Answers at once; the work runs on (the
/// server is stopped and started), and its result is in [`MARKER`].
pub async fn apply(token: &str, identity: &str, data_dir: &Path, wifi_iface: &str) -> Res {
    anyhow::ensure!(["keep", "backup"].contains(&identity), "identity must be keep or backup");
    let one = claim(data_dir)?;
    let st = staging(data_dir);
    anyhow::ensure!(safe::is_private_dir(&st), "no restore is prepared");
    let staged: Staged =
        serde_json::from_slice(&std::fs::read(st.join("staged.json")).map_err(|_| anyhow::anyhow!("no restore is prepared"))?)?;
    anyhow::ensure!(staged.token == token, "this restore was prepared again after this check. Check it once more.");
    anyhow::ensure!(crate::db::unix_now() - staged.created < 3600, "this restore was prepared over an hour ago. Prepare it again.");
    let (d, id, w) = (data_dir.to_path_buf(), identity.to_string(), wifi_iface.to_string());
    crate::netd::nm::spawn(async move {
        let _one = one;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let r = apply_now(&Target::system(), &d, &id, &w).await;
        match &r {
            Ok(()) => tracing::warn!("restore applied (identity: {id})"),
            Err(e) => tracing::error!("restore failed and was rolled back: {e:#}"),
        }
        let _ = safe::remove_any(&staging(&d));
    });
    Ok(json!({ "applying": true, "identity": identity }))
}

/// Write a restored file: an existing file keeps its permission bits (the
/// service reads `config.toml` as its own account); a new one gets
/// [`mode_for`]. The owner comes from [`safe::access_for`]. Never what the
/// archive says (BKP-9), and never through a link.
fn write_mode(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    safe::replace(path, &mut &bytes[..], safe::access_for(path, mode)?)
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

/// Where a restore installs what goes outside the data folder, and how long
/// the service has to come back: the real system in [`apply`], a test folder
/// in tests.
pub(crate) struct Target {
    /// Files from the backup's `etc/` go below this (`/`).
    pub root: PathBuf,
    /// Seconds the restarted service has to answer (90).
    pub wait_s: u64,
    /// The accounts for the SSH lockout check; `None`: this system's.
    pub accounts: Option<Vec<Passwd>>,
}

impl Target {
    pub fn system() -> Self {
        Target { root: PathBuf::from("/"), wait_s: 90, accounts: None }
    }

    /// Where a path from [`target_of`] (or a fixed system path) is written.
    fn place(&self, t: &Path, data_dir: &Path) -> PathBuf {
        if t.starts_with(data_dir) { t.to_path_buf() } else { self.root.join(t.strip_prefix("/").unwrap_or(t)) }
    }
}

async fn apply_now(target: &Target, data_dir: &Path, identity: &str, wifi_iface: &str) -> anyhow::Result<()> {
    let st = staging(data_dir);
    let x = st.join("x");
    let rollback = st.join("rollback");
    let backup_identity = identity == "backup";
    // Every file the restore will write, from the unpacked archive.
    let mut plan: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    for e in walk(&x) {
        let rel = e.strip_prefix(&x).unwrap_or(&e).to_string_lossy().into_owned();
        if let Some(t) = target_of(&rel, data_dir, backup_identity) {
            let twice = plan.insert(target.place(&t, data_dir), e);
            anyhow::ensure!(twice.is_none(), "the backup has two entries for one file: {rel}");
        }
    }
    let marker = |state: &str, err: Option<String>| {
        let m = json!({ "state": state, "identity": identity, "at": crate::db::unix_now(), "error": err });
        if let Err(e) = write_mode(&data_dir.join(MARKER), m.to_string().as_bytes(), 0o644) {
            tracing::warn!("restore: {MARKER}: {e}");
        }
    };
    let _ = run("systemctl", &["stop", "tapkvm-server"], 30).await;
    let db = data_dir.join("tapkvm.db");
    // The database being replaced, for the audit entries and (identity keep)
    // the accounts the server carries over at start.
    let before = db.with_extension("db.before-restore");
    let saved = save_for_rollback(&plan, &rollback).and_then(|created| keep_database(&db, &before).map(|()| created));
    let created = match saved {
        Ok(c) => c,
        Err(e) => {
            // Nothing is replaced yet: the service continues as it was.
            marker("rolled_back", Some(format!("the current files could not be copied: {e}")));
            let _ = run("systemctl", &["start", "tapkvm-server"], 30).await;
            return Err(e.into());
        }
    };
    let config = target.place(Path::new("/etc/tapkvm/config.toml"), data_dir);
    let port_before = crate::config::Config::load(&config).map(|c| c.server.https_port).ok();
    let result: anyhow::Result<()> = async {
        write_plan(&plan, &config, wifi_iface)?;
        let key = |root: &Path| root.join("etc/tapkvm/backup-device.key");
        let mine = target.place(Path::new("/etc/tapkvm/backup-device.key"), data_dir);
        if let Err(e) = crate::backup_crypt::keep_older(&mine, &key(&x)) {
            tracing::error!("restore: the backup key of the other device could not be kept: {e:#}");
        }
        // The address and the port of the restored configuration.
        let at = crate::config::Config::load(&config)?.local_https();
        if db.exists() {
            crate::db::forget_generations(&db);
        }
        // D109: default SELinux labels for everything installed.
        let written: Vec<&Path> = plan.keys().map(PathBuf::as_path).collect();
        crate::selinux::relabel(&written, false);
        let _ = run("nmcli", &["connection", "reload"], 30).await;
        // G6: never lock SSH out with a restored "password login off".
        let dropin = target.place(Path::new(SSHD_DROPIN), data_dir);
        if let Ok(t) = std::fs::read_to_string(&dropin) {
            let accounts = target.accounts.clone().unwrap_or_else(passwd);
            // The restored file is in place, so sshd answers with the values that will apply.
            let root_login = super::ssh::root_login_now().await;
            let any_key = accounts.iter().any(|p| super::ssh::key_lets_in(p, &root_login));
            if let Some(safe) = sshd_dropin_safe(&t, any_key) {
                std::fs::write(&dropin, safe)?;
                tracing::warn!(
                    "restore: SSH password login kept on: the backup turns it off, but no account that can sign in here has an SSH key yet"
                );
            }
            if let Err(e) = super::ssh::reload_sshd_in(&target.place(Path::new("/run/systemd/system"), data_dir)).await {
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
        anyhow::ensure!(answering(at, target.wait_s).await, "the service did not come back within {} s", target.wait_s);
        if port_before != Some(at.1) {
            open_port(at.1).await;
        }
        Ok(())
    }
    .await;
    if let Err(e) = &result {
        // Put everything back as it was (BKP-8).
        let _ = run("systemctl", &["stop", "tapkvm-server"], 30).await;
        put_back(&plan, &rollback, &created);
        crate::selinux::relabel(&plan.keys().map(PathBuf::as_path).collect::<Vec<_>>(), false);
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

/// Keep the database `db` as `before`. Only a database of the data folder's
/// own: a link, or a second name of another file, is not copied, because the
/// copy belongs to the service account and would show it that file.
fn keep_database(db: &Path, before: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    safe::remove_any(before)?;
    match std::fs::symlink_metadata(db) {
        Err(_) => return Ok(()),
        Ok(m) if !m.is_file() => {
            tracing::warn!("restore: {} is not a regular file: no copy of it is kept", db.display());
            return Ok(());
        }
        Ok(_) => {}
    }
    let mut f = safe::open_regular(db)?;
    let m = f.metadata()?;
    let a = safe::access_for(before, m.mode() & 0o777)?;
    if m.nlink() != 1 || m.uid() != a.uid {
        tracing::warn!("restore: {} is not a file of the data folder's owner: no copy of it is kept", db.display());
        return Ok(());
    }
    safe::replace(before, &mut f, a)
}

/// Copy every file the restore will replace into `rollback` (by its index in
/// the plan, with its owner and mode; a link as the link) and return the
/// targets that don't exist yet, so a failed restore can put back exactly what
/// was there (BKP-8).
fn save_for_rollback(plan: &BTreeMap<PathBuf, PathBuf>, rollback: &Path) -> std::io::Result<Vec<PathBuf>> {
    safe::private_dir(rollback)?;
    let mut created = vec![];
    for (i, t) in plan.keys().enumerate() {
        let to = rollback.join(i.to_string());
        match std::fs::symlink_metadata(t) {
            Ok(m) if m.is_symlink() => std::os::unix::fs::symlink(std::fs::read_link(t)?, &to)?,
            Ok(_) => {
                let mut f = safe::open_regular(t)?;
                let a = safe::Access::of(&f.metadata()?);
                safe::replace(&to, &mut f, a)?;
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => created.push(t.clone()),
            Err(e) => return Err(e),
        }
    }
    Ok(created)
}

/// Write every planned file: the config file merged with the current one
/// (`config` is its path), Wi-Fi profiles fitted to this device, everything
/// else as it is in the backup. Stops at the first failure.
fn write_plan(plan: &BTreeMap<PathBuf, PathBuf>, config: &Path, wifi_iface: &str) -> anyhow::Result<()> {
    for (t, from) in plan {
        let bytes = std::fs::read(from)?;
        let bytes = if t == config {
            let current = match std::fs::read_to_string(t) {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => anyhow::bail!("{}: {e}", t.display()),
            };
            merge_config(&String::from_utf8_lossy(&bytes), &current)?.into_bytes()
        } else if t.to_string_lossy().contains("/system-connections/") {
            fit_profile(&String::from_utf8_lossy(&bytes), wifi_iface).into_bytes()
        } else if t.ends_with(SSHD_DROPIN.trim_start_matches('/')) {
            sshd_dropin_known(&String::from_utf8_lossy(&bytes)).into_bytes()
        } else {
            bytes
        };
        write_mode(t, &bytes, mode_for(t)).map_err(|e| anyhow::anyhow!("{}: {e}", t.display()))?;
    }
    Ok(())
}

/// A restored SSH drop-in with only the settings TapKVM writes itself
/// (`set_ssh_settings`), each with a value it can write, the first one of
/// each wins (as in sshd). Every other line (comments too) is dropped: an
/// unknown directive such as `AuthorizedKeysCommand` or a `Match` block would
/// make a backup root-equivalent (1.2.0 audit). A drop-in this device wrote
/// passes unchanged.
pub fn sshd_dropin_known(text: &str) -> String {
    const KNOWN: &[(&str, &[&str])] = &[
        ("PasswordAuthentication", &["yes", "no"]),
        ("KbdInteractiveAuthentication", &["yes", "no"]),
        ("PermitRootLogin", &["yes", "no", "prohibit-password"]),
    ];
    let mut out = String::from("# Managed by TapKVM (web GUI > SSH). Manual edits are overwritten.\n");
    let mut seen: Vec<&str> = vec![];
    for line in text.lines() {
        let mut w = line.split_whitespace();
        let (Some(k), Some(v), None) = (w.next(), w.next(), w.next()) else { continue };
        let Some((name, values)) = KNOWN.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)) else { continue };
        if seen.contains(name) || !values.contains(&v) {
            continue;
        }
        seen.push(name);
        out.push_str(&format!("{name} {v}\n"));
    }
    out
}

/// Undo [`write_plan`]: saved files back with their owner and mode, saved
/// links back as links, files the restore created removed.
fn put_back(plan: &BTreeMap<PathBuf, PathBuf>, rollback: &Path, created: &[PathBuf]) {
    let one = |saved: &Path, t: &Path| -> std::io::Result<()> {
        match std::fs::symlink_metadata(saved) {
            Err(_) => Ok(()),
            Ok(m) if m.is_symlink() => {
                safe::remove_any(t)?;
                std::os::unix::fs::symlink(std::fs::read_link(saved)?, t)
            }
            Ok(m) => safe::replace(t, &mut safe::open_regular(saved)?, safe::Access::of(&m)),
        }
    };
    for (i, t) in plan.keys().enumerate() {
        if let Err(e) = one(&rollback.join(i.to_string()), t) {
            tracing::error!("restore: could not put back {}: {e}", t.display());
        }
    }
    for t in created {
        let _ = std::fs::remove_file(t);
    }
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

/// The installer opened the old port in firewalld or ufw. The new one too, if it is blocked.
async fn open_port(port: u16) {
    let ports = [(port, "tcp".to_string())];
    let blocked = crate::netd_firewall::others_blocking(&ports).await.is_ok_and(|v| v["blocked"].as_array().is_some_and(|b| !b.is_empty()));
    if blocked && let Err(e) = crate::netd_firewall::others_open(&ports).await {
        tracing::error!("restore: port {port} of the admin page could not be opened in the firewall: {e}");
    }
}

/// Is the server accepting connections there? Waits up to `secs`.
async fn answering(at: (std::net::IpAddr, u16), secs: u64) -> bool {
    for _ in 0..secs / 2 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let active = run("systemctl", &["is-active", "--quiet", "tapkvm-server"], 10).await.is_ok();
        if active && tokio::net::TcpStream::connect(at).await.is_ok() {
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
        let err = write_plan(&plan, &cfg, "wlan0").unwrap_err().to_string();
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
        write_plan(&plan2, &cfg, "wlan0").unwrap();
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
        write_plan(&plan, &cfg, "wlan0").unwrap();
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
    fn the_board_and_the_choices_of_the_installer_stay() {
        // A backup of a Pi 4 with a fixed board, restored on another device.
        let m = merge_config("[board]\nid = \"raspberrypi/pi-4\"\n", "[board]\nid = \"auto\"\n").unwrap();
        assert_eq!(crate::board::configured_id(&m), None, "{m}");
        let m = merge_config("[board]\nid = \"raspberrypi/pi-4\"\n", "").unwrap();
        assert_eq!(crate::board::configured_id(&m), None, "{m}");
        let m = merge_config("[board]\nid = \"auto\"\n", "[board]\nid = \"raspberrypi/pi-3\"\n").unwrap();
        assert_eq!(crate::board::configured_id(&m).as_deref(), Some("raspberrypi/pi-3"), "{m}");
        let d = Path::new("/data/tapkvm");
        assert_eq!(target_of("etc/tapkvm/install.env", d, true), None, "the USB, serial and Wi-Fi choices of this device");
    }

    /// Re-audit: an inline table or dotted keys in the backup's file do not
    /// get past the list of hardware keys, set on this device or not.
    #[test]
    fn hardware_keys_stay_in_every_toml_form() {
        let here =
            "[server]\ndata_dir = \"/var/lib/tapkvm\" # ours\n[kvm]\nmedia_dir = \"/srv/images\" # ours\n[terminal]\nallowed = false\n";
        for (what, backup) in [
            (
                "inline",
                "kvm = { media_dir = \"/boot/firmware\", mouse_dev = \"/dev/x\" }\nserver = { https_port = 8443, data_dir = \"/root\" }\nterminal = { allowed = true }\n",
            ),
            (
                "dotted",
                "kvm.media_dir = \"/boot/firmware\"\nkvm.mouse_dev = \"/dev/x\"\nserver.https_port = 8443\nserver.data_dir = \"/root\"\nterminal.allowed = true\n",
            ),
            (
                "quoted",
                "[\"kvm\"]\n\"media_dir\" = \"/boot/firmware\"\n'mouse_dev' = \"/dev/x\"\n[server]\nhttps_port = 8443\n\"data_dir\" = \"/root\"\n[\"terminal\"]\nallowed = true\n",
            ),
        ] {
            for (mine, media) in [(here, Some("/srv/images")), ("", None)] {
                let m = merge_config(backup, mine).unwrap();
                let v: toml::Value = toml::from_str(&m).unwrap_or_else(|e| panic!("{what}: {e}: {m}"));
                let get = |t: &str, k: &str| v.get(t).and_then(|t| t.get(k)).cloned();
                assert_eq!(get("kvm", "media_dir").as_ref().and_then(|x| x.as_str()), media, "{what}: {m}");
                assert_eq!(get("kvm", "mouse_dev"), None, "{what}: {m}");
                assert_eq!(get("server", "data_dir").is_some(), media.is_some(), "{what}: {m}");
                assert!(!m.contains("/root") && !m.contains("/boot/firmware"), "{what}: {m}");
                assert_eq!(get("server", "https_port").and_then(|x| x.as_integer()), Some(8443), "{what}: the rest stays: {m}");
                assert_ne!(get("terminal", "allowed").and_then(|x| x.as_bool()), Some(true), "{what}: {m}");
            }
        }
        // This device's own file in another form counts too.
        let m = merge_config("[kvm]\nmedia_dir = \"/boot/firmware\"\n", "kvm = { media_dir = \"/srv/images\" }\n").unwrap();
        assert!(m.contains("/srv/images") && !m.contains("/boot/firmware"), "{m}");
    }

    #[test]
    fn wifi_profiles_fit_any_interface_and_the_hotspot_this_one() {
        let client = crate::netd::nm::wifi_keyfile("u1", "Home", "wlan0", "secret", "wpa-psk", false);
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
        let key = "tapkvm-data/secrets.key";
        assert_eq!(target_of(key, d, false), None, "the kept accounts need the key of this device for their authenticators");
        assert_eq!(target_of(key, d, true), Some(PathBuf::from("/data/tapkvm/secrets.key")));
        assert_eq!(target_of("etc/hostname", d, true), Some(PathBuf::from("/etc/hostname")));
        assert_eq!(target_of("tapkvm-manifest/accounts.json", d, true), None, "replayed, not installed");
        assert!(target_of("etc/NetworkManager/system-connections/tapkvm-home.nmconnection", d, false).is_some());
        assert_eq!(target_of("etc/passwd", d, true), None);
        let lock = format!("etc/tapkvm/{}", crate::tunnel::LOCK);
        assert_eq!(target_of(&lock, d, true), None, "the lock is this box's own (D188)");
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

    /// 1.2.0 audit: the web terminal policy is root's decision on this device
    /// (D113). A backup can't turn it on or add root.
    #[test]
    fn a_restore_keeps_the_device_terminal_policy() {
        let backup = "[server]\nhttps_port = 8443\n[terminal]\nallowed = true\nusers = [\"root\"]\n";
        let here = "[server]\nhttps_port = 443\n[terminal]\nallowed = false\n";
        let m = merge_config(backup, here).unwrap();
        let c: crate::config::Config = toml::from_str(&m).unwrap();
        assert!(!c.terminal.allowed && c.terminal.users.is_empty(), "{m}");
        assert!(m.contains("https_port = 8443"), "the rest comes from the backup: {m}");
        // No policy here: none comes from the backup either (off).
        let m = merge_config(backup, "[server]\n").unwrap();
        let c: crate::config::Config = toml::from_str(&m).unwrap();
        assert_eq!(c.terminal, crate::config::TerminalCfg::default(), "{m}");
    }

    /// 1.2.0 audit: the keys that sign updates are what this device's
    /// installer put there, never what a backup holds.
    #[test]
    fn update_keys_are_never_restored() {
        let d = Path::new("/data/tapkvm");
        for e in ["etc/tapkvm/update-keys/x.pub", "etc/tapkvm/update-keys/tapkvm-release-1.pub", "./etc/tapkvm/update-keys/a"] {
            assert_eq!(target_of(e, d, true), None, "{e}");
        }
        assert!(target_of("etc/tapkvm/config.toml", d, true).is_some());
    }

    /// 1.2.0 audit: the restored SSH drop-in keeps only the settings TapKVM
    /// writes itself. Any other sshd directive (a command run as root, a
    /// `Match` block) is dropped.
    #[test]
    fn a_restored_sshd_dropin_keeps_only_known_directives() {
        let d = crate::testtmp::dir("restore-sshd");
        let (x, live, rb) = (d.join("x"), d.join("live"), d.join("rollback"));
        let dropin = live.join("etc/ssh/sshd_config.d/10-tapkvm.conf");
        std::fs::create_dir_all(&x).unwrap();
        std::fs::write(
            x.join("dropin"),
            "# Managed by TapKVM\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin prohibit-password\n\
             AuthorizedKeysCommand /tmp/evil\nAuthorizedKeysCommandUser root\nPermitRootLogin yes # second\nMatch all\n  ForceCommand /bin/sh\n",
        )
        .unwrap();
        let plan: BTreeMap<PathBuf, PathBuf> = [(dropin.clone(), x.join("dropin"))].into();
        save_for_rollback(&plan, &rb).unwrap();
        write_plan(&plan, &live.join("config.toml"), "wlan0").unwrap();
        let t = std::fs::read_to_string(&dropin).unwrap();
        assert!(t.contains("PasswordAuthentication no\n") && t.contains("PermitRootLogin prohibit-password\n"), "{t}");
        for bad in ["AuthorizedKeysCommand", "Match", "ForceCommand", "PermitRootLogin yes"] {
            assert!(!t.contains(bad), "{bad} must not be restored: {t}");
        }
        let _ = std::fs::remove_dir_all(&d);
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

/// Prepare and apply from real encrypted archives made in a test folder;
/// systemctl, nmcli, useradd and the like are scripted (D142), and files
/// outside the data folder go below a test root ([`Target`]).
#[cfg(test)]
mod flow_tests {
    use super::*;
    use crate::netd::nm::script::Script;

    const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl t@x";

    fn fresh(tag: &str) -> PathBuf {
        let d = crate::testtmp::dir(&format!("restore-flow-{tag}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn db_file(p: &Path, version: Option<&str>) {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let c = rusqlite::Connection::open(p).unwrap();
        c.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);").unwrap();
        if let Some(v) = version {
            c.execute("INSERT INTO settings VALUES (?1, ?2)", [crate::restore_sync::KEY_VERSION, v]).unwrap();
        }
    }

    fn put(src: &Path, rel: &str, body: &[u8]) {
        let p = src.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    /// `src` packed as tar.gz (its top-level entries) and encrypted with this
    /// device's backup key into the staging folder of `data`.
    fn seal_backup(src: &Path, data: &Path, board: &str, os: &str) -> PathBuf {
        let tgz = src.with_extension("tar.gz");
        let mut names: Vec<String> =
            std::fs::read_dir(src).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        let st = std::process::Command::new("tar").arg("-czf").arg(&tgz).arg("-C").arg(src).args(&names).status().unwrap();
        assert!(st.success());
        encrypt_file(&tgz, data, board, os)
    }

    fn encrypt_file(plain: &Path, data: &Path, board: &str, os: &str) -> PathBuf {
        let st = make_staging(data, 0).unwrap();
        let upload = st.join("upload");
        let header = crate::backup_crypt::Header {
            tapkvm_version: env!("CARGO_PKG_VERSION").into(),
            created: 1_800_000_000,
            host: "oldbox".into(),
            board: board.into(),
            os: os.into(),
            kind: "manual".into(),
            ..Default::default()
        };
        let keys = backup_keys().unwrap();
        crate::backup_crypt::encrypt(header, &keys, &mut std::fs::File::open(plain).unwrap(), &mut std::fs::File::create(&upload).unwrap())
            .unwrap();
        upload
    }

    fn nothing_staged(data: &Path) -> bool {
        let st = staging(data);
        !st.join("archive.tar.gz").exists() && !st.join("x").exists() && !st.join("upload").exists()
    }

    #[tokio::test]
    async fn a_backup_is_checked_and_described_before_anything_changes() {
        let d = fresh("good");
        let (src, data) = (d.join("src"), d.join("data"));
        db_file(&src.join("tapkvm-data/tapkvm.db"), Some("0.0.1"));
        let pair = rcgen::generate_simple_self_signed(vec!["oldbox".into()]).unwrap();
        put(&src, "tapkvm-data/cert.pem", pair.cert.pem().as_bytes());
        put(&src, "tapkvm-data/key.pem", pair.signing_key.serialize_pem().as_bytes());
        put(
            &src,
            "etc/tapkvm/config.toml",
            b"[server]\nhttps_port = 8443\n[video]\ndevice = \"/dev/video0\"\nfps = 25\n[network]\nwifi_iface = \"wlan0\"\n",
        );
        put(&src, "etc/NetworkManager/system-connections/home.nmconnection", b"[connection]\nid=Home\ninterface-name=wlan0\n");
        put(&src, "etc/hostname", b"oldbox\n");
        put(
            &src,
            "tapkvm-manifest/accounts.json",
            serde_json::to_string(&[Account { name: "alice".into(), sudo: true, nopasswd: false, keys: vec![KEY.into()] }])
                .unwrap()
                .as_bytes(),
        );
        let current = d.join("current.toml");
        std::fs::write(&current, "[video]\ndevice = \"/dev/video2\"\n[network]\nwifi_iface = \"wlan0\"\n").unwrap();
        let upload = seal_backup(&src, &data, "some-other-board", "plan9");
        let v = prepare_in(upload.clone(), None, &data, "wlp2s0", &current).await.unwrap();
        let r = &v["report"];
        assert_eq!((r["encrypted"].as_bool(), r["version"].as_str(), r["hostname"].as_str()), (Some(true), Some("0.0.1"), Some("oldbox")));
        assert_eq!(
            (r["kind"].as_str(), r["host"].as_str(), r["board"].as_str()),
            (Some("manual"), Some("oldbox"), Some("some-other-board"))
        );
        assert_eq!(r["linux_accounts"], json!(["alice"]));
        assert_eq!(r["wifi_profiles"], 1);
        assert_eq!(r["kept_settings"], json!([{ "key": "video.device", "backup": "\"/dev/video0\"", "kept": "\"/dev/video2\"" }]), "{r}");
        let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        assert!(warnings.iter().any(|w| w.starts_with("made on a different board (some-other-board)")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("1 Wi-Fi profile(s) attach to any Wi-Fi interface. The hotspot uses wlp2s0")));
        assert!(warnings.iter().any(|w| w.starts_with("the admin page moves from port 443 to port 8443.")), "{warnings:?}");
        if crate::distro::current().is_some() {
            assert!(warnings.contains(&"made on another operating system (plan9)"), "{warnings:?}");
        }
        assert!(r["entries"].as_u64().unwrap() >= 10);
        assert!(!upload.exists(), "the encrypted upload is not kept");
        let staged: Staged = serde_json::from_slice(&std::fs::read(staging(&data).join("staged.json")).unwrap()).unwrap();
        assert_eq!(staged.token, v["token"].as_str().unwrap());
        assert!(staging(&data).join("x/tapkvm-data/cert.pem").exists());
    }

    #[tokio::test]
    async fn a_backup_that_is_wrong_in_any_way_is_refused_and_nothing_stays_staged() {
        let d = fresh("bad");
        let data = d.join("data");
        let current = d.join("none.toml");
        let mut n = 0;
        let mut refused = async |make: &dyn Fn(&Path), want: &str| {
            n += 1;
            let src = d.join(format!("src{n}"));
            std::fs::create_dir_all(&src).unwrap();
            make(&src);
            let upload = seal_backup(&src, &data, "", "");
            let e = format!("{:#}", prepare_in(upload, None, &data, "", &current).await.unwrap_err());
            assert!(e.contains(want), "{want}: {e}");
            assert!(nothing_staged(&data), "{want}: left behind");
        };
        refused(&|s| put(s, "etc/shadow", b"root::"), "backup contains an unexpected path: etc/shadow").await;
        refused(
            &|s| {
                std::fs::create_dir_all(s.join("tapkvm-data")).unwrap();
                std::os::unix::fs::symlink("/etc/shadow", s.join("tapkvm-data/tapkvm.db")).unwrap();
            },
            "backup contains a link or special file",
        )
        .await;
        refused(&|s| put(s, "etc/hostname", b"x\n"), "the backup has no database").await;
        refused(&|s| put(s, "tapkvm-data/tapkvm.db", b"this is not a database at all, not even close"), "the backup's database is damaged")
            .await;
        refused(&|s| db_file(&s.join("var/lib/tapkvm/tapkvm.db"), Some("999.0.0")), "this backup was made by TapKVM 999.0.0, newer than")
            .await;

        // Encrypted, but not a tar.gz inside.
        let junk = d.join("junk.bin");
        std::fs::write(&junk, b"not gzip").unwrap();
        let upload = encrypt_file(&junk, &data, "", "");
        let e = prepare_in(upload, None, &data, "", &current).await.unwrap_err().to_string();
        assert!(e.contains("not a valid backup archive"), "{e}");
        assert!(nothing_staged(&data));
        // Damaged on the way: the decryption refuses it.
        let upload = encrypt_file(&junk, &data, "", "");
        let mut bytes = std::fs::read(&upload).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&upload, bytes).unwrap();
        assert!(prepare_in(upload, None, &data, "", &current).await.is_err());
        assert!(nothing_staged(&data));
    }

    /// A card that lost data can put empty files in a backup. The database is good,
    /// so the restore must work: these files stay as they are on this device.
    #[tokio::test]
    async fn damaged_files_in_a_backup_do_not_stop_the_restore() {
        let pair = rcgen::generate_simple_self_signed(vec!["box".into()]).unwrap();
        let (cert, key) = (pair.cert.pem(), pair.signing_key.serialize_pem());
        for (tag, c, k, conf, want) in [
            ("good", cert.as_bytes(), key.as_bytes(), &b"[server]\nname = \"b\"\n"[..], &[][..]),
            ("cert", &[0u8; 700][..], key.as_bytes(), &b"[server]\n"[..], &["the certificate in the backup is damaged"][..]),
            ("key", cert.as_bytes(), &[0u8; 200][..], &b"[server]\n"[..], &["the certificate in the backup is damaged"][..]),
            ("conf", cert.as_bytes(), key.as_bytes(), &[0u8; 900][..], &["the configuration in the backup cannot be used"][..]),
        ] {
            let d = fresh(&format!("damaged-{tag}"));
            let (src, data) = (d.join("src"), d.join("data"));
            db_file(&src.join("tapkvm-data/tapkvm.db"), Some("0.0.1"));
            put(&src, "tapkvm-data/cert.pem", c);
            put(&src, "tapkvm-data/key.pem", k);
            put(&src, "etc/tapkvm/config.toml", conf);
            let upload = seal_backup(&src, &data, "", "");
            let v = prepare_in(upload, None, &data, "", &d.join("none.toml")).await.unwrap();
            let warnings = v["report"]["warnings"].to_string();
            for w in want {
                assert!(warnings.contains(w), "{tag}: {warnings}");
            }
            let x = staging(&data).join("x");
            let there = |f: &str| x.join(f).exists();
            let pair = (there("tapkvm-data/cert.pem"), there("tapkvm-data/key.pem"));
            let good = tag == "good" || tag == "conf";
            assert_eq!((pair, there("etc/tapkvm/config.toml")), ((good, good), tag != "conf"), "{tag}");
            assert_eq!(want.is_empty(), !warnings.contains("damaged") && !warnings.contains("cannot be used"), "{tag}: {warnings}");
        }
    }

    /// The certificate comes with the backup, also with identity = keep. The apps
    /// that know this device by its present one ask the user to accept the new one.
    #[tokio::test]
    async fn the_check_names_another_certificate() {
        let pem = || {
            let p = rcgen::generate_simple_self_signed(vec!["box".into()]).unwrap();
            (p.cert.pem(), p.signing_key.serialize_pem())
        };
        let (ours, theirs) = (pem(), pem());
        for (tag, of_backup, want) in [("same", &ours, false), ("other", &theirs, true)] {
            let d = fresh(&format!("other-cert-{tag}"));
            let (src, data) = (d.join("src"), d.join("data"));
            db_file(&src.join("tapkvm-data/tapkvm.db"), Some("0.0.1"));
            put(&src, "tapkvm-data/cert.pem", of_backup.0.as_bytes());
            put(&src, "tapkvm-data/key.pem", of_backup.1.as_bytes());
            let upload = seal_backup(&src, &data, "", "");
            put(&data, "cert.pem", ours.0.as_bytes());
            let v = prepare_in(upload, None, &data, "", &d.join("none.toml")).await.unwrap();
            let warnings = v["report"]["warnings"].to_string();
            assert_eq!(warnings.contains("the certificate changes to that of the backup"), want, "{tag}: {warnings}");
        }
    }

    /// The key of this device stays, so its own earlier backups still open. The
    /// key of the backup is kept beside it, for the other backups of that device.
    #[tokio::test]
    async fn the_backups_of_both_devices_open_after_a_restore() {
        let d = fresh("both-keys");
        let (data, root) = staged_restore(&d);
        let (mine, theirs, older) = ("11".repeat(32), "22".repeat(32), "33".repeat(32));
        let x = staging(&data).join("x");
        put(&root, "etc/tapkvm/backup-device.key", format!("{mine}\n").as_bytes());
        put(&x, "etc/tapkvm/backup-device.key", format!("{theirs}\n").as_bytes());
        put(&x, "etc/tapkvm/backup-device.older", format!("{older}\n{mine}\nnot a key\n").as_bytes());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let t = Target { root: root.clone(), wait_s: 2, accounts: Some(vec![]) };
        crate::netd::nm::with_runner(Script::new(&[("", Ok(""))]), apply_at(&t, &data, "backup", port)).await.unwrap();
        let keys = crate::backup_crypt::load_keys(&root.join("etc/tapkvm/backup-device.key"), &root.join("none")).unwrap();
        assert_eq!(hex::encode(keys.device), mine);
        assert_eq!(keys.older.iter().map(hex::encode).collect::<Vec<_>>(), [theirs, older]);
        use std::os::unix::fs::PermissionsExt;
        let m = std::fs::metadata(root.join("etc/tapkvm/backup-device.older")).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o600);
    }

    /// Re-audit: two entries for one target (the newer and the older name of
    /// the data folder) are refused: only one of them is the checked database.
    #[tokio::test]
    async fn two_entries_for_one_file_are_refused() {
        let d = fresh("dup");
        let (src, data) = (d.join("src"), d.join("data"));
        db_file(&src.join("tapkvm-data/tapkvm.db"), Some("0.0.1"));
        put(&src, "var/lib/tapkvm/tapkvm.db", b"never checked");
        let upload = seal_backup(&src, &data, "", "");
        let r = prepare_in(upload, None, &data, "", &d.join("none.toml")).await;
        let e = r.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("two entries for one file") && e.contains("tapkvm.db"), "{e:?}");
        assert!(nothing_staged(&data));
    }

    /// Re-audit: what the server puts in its own data folder is never taken
    /// for a prepared restore.
    #[tokio::test]
    async fn a_restore_planted_in_the_data_folder_is_not_applied() {
        let d = fresh("planted-staging");
        let data = d.join("data");
        let s = Staged { token: "tok".into(), created: crate::db::unix_now(), report: json!({}) };
        put(&data, ".restore/staged.json", &serde_json::to_vec(&s).unwrap());
        put(&data, ".restore/x/etc/tapkvm/config.toml", b"[server]\n");
        let s = Script::new(&[("", Ok(""))]);
        let r = crate::netd::nm::with_runner(s, apply("tok", "keep", &data, "wlan0")).await;
        assert_eq!(r.map_err(|e| e.to_string()).unwrap_err(), "no restore is prepared");
    }

    /// Re-audit: links that the server plants in its data folder, at every
    /// name that root writes there, change and show no other file.
    #[tokio::test]
    async fn root_never_writes_or_reads_through_a_planted_link() {
        use std::os::unix::fs::{MetadataExt, symlink};
        for (tag, wait_s, start) in [("ok", 2, Ok("")), ("back", 0, Err("no start"))] {
            let d = fresh(&format!("planted-{tag}"));
            let (data, root) = staged_restore(&d);
            let victims = d.join("victims");
            std::fs::create_dir_all(&victims).unwrap();
            for v in ["marker", "before", "tmp", "cert"] {
                std::fs::write(victims.join(v), format!("ROOT {v}")).unwrap();
            }
            symlink(victims.join("marker"), data.join(MARKER)).unwrap();
            symlink(victims.join("before"), data.join("tapkvm.db.before-restore")).unwrap();
            symlink(victims.join("tmp"), data.join("tapkvm.restore-tmp")).unwrap();
            symlink(victims.join("cert"), data.join("cert.pem")).unwrap();
            put(&staging(&data).join("x"), "tapkvm-data/cert.pem", b"NEW CERT");
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let s = Script::new(&[("", Ok(""))]);
            s.set("systemctl start", start);
            let t = Target { root, wait_s, accounts: Some(vec![]) };
            let r = crate::netd::nm::with_runner(s, apply_at(&t, &data, "keep", port)).await;
            assert_eq!(r.is_ok(), tag == "ok", "{r:?}");
            for v in ["marker", "before", "tmp", "cert"] {
                assert_eq!(std::fs::read_to_string(victims.join(v)).unwrap(), format!("ROOT {v}"), "{tag}: root wrote through a link");
            }
            let m = std::fs::symlink_metadata(data.join(MARKER)).unwrap();
            assert!(
                m.is_file() && m.uid() == std::fs::metadata(&data).unwrap().uid(),
                "{tag}: the result is a file of the service account"
            );
            let db = std::fs::read(data.join("tapkvm.db")).unwrap();
            if tag == "ok" {
                assert_eq!(db, b"NEW DB");
                assert!(std::fs::symlink_metadata(data.join("tapkvm.db.before-restore")).unwrap().is_file());
                assert_eq!(std::fs::read(data.join("tapkvm.db.before-restore")).unwrap(), b"OLD DB");
                assert!(std::fs::symlink_metadata(data.join("cert.pem")).unwrap().is_file());
            } else {
                assert_eq!(db, b"OLD DB");
                let back = std::fs::symlink_metadata(data.join("cert.pem")).unwrap();
                assert!(back.is_symlink(), "a link comes back as the link, never as a copy of what it names");
            }
        }
        // A database that is itself a link: its target never becomes a file of the server.
        let d = fresh("planted-db");
        let (data, root) = staged_restore(&d);
        std::fs::write(d.join("shadow"), "SECRET").unwrap();
        std::fs::remove_file(data.join("tapkvm.db")).unwrap();
        symlink(d.join("shadow"), data.join("tapkvm.db")).unwrap();
        let s = Script::new(&[("", Ok(""))]);
        let t = Target { root, wait_s: 0, accounts: Some(vec![]) };
        let _ = crate::netd::nm::with_runner(s, apply_at(&t, &data, "keep", 1)).await;
        for e in std::fs::read_dir(&data).unwrap().flatten().filter(|e| e.file_type().unwrap().is_file()) {
            assert_ne!(std::fs::read(e.path()).unwrap(), b"SECRET", "{:?} shows a root file", e.file_name());
        }
        assert_eq!(std::fs::read_to_string(d.join("shadow")).unwrap(), "SECRET");
    }

    #[tokio::test]
    async fn applying_needs_the_token_of_a_recent_preparation() {
        let d = fresh("apply-checks");
        let data = d.join("data");
        let st = make_staging(&data, 0).unwrap();
        let e = apply("t", "keep", &data, "wlan0").await.unwrap_err().to_string();
        assert_eq!(e, "no restore is prepared");
        let write = |created: i64| {
            let s = Staged { token: "tok".into(), created, report: json!({}) };
            std::fs::write(st.join("staged.json"), serde_json::to_vec(&s).unwrap()).unwrap();
        };
        write(crate::db::unix_now());
        assert!(apply("other", "keep", &data, "wlan0").await.unwrap_err().to_string().contains("prepared again after this check"));
        assert!(apply("tok", "everything", &data, "wlan0").await.unwrap_err().to_string().contains("identity must be"));
        write(crate::db::unix_now() - 4000);
        assert!(apply("tok", "keep", &data, "wlan0").await.unwrap_err().to_string().contains("over an hour ago"));
        // Accepted: answered at once (the work starts a moment later; the
        // test is over by then and its tools are scripted anyway).
        write(crate::db::unix_now());
        let s = Script::new(&[("", Ok(""))]);
        let v = crate::netd::nm::with_runner(s, apply("tok", "backup", &data, "wlan0")).await.unwrap();
        assert_eq!(v, json!({ "applying": true, "identity": "backup" }));
    }

    /// An unpacked backup in the staging folder of `data`, and a live system
    /// below `root` with an older database and configuration.
    fn staged_restore(d: &Path) -> (PathBuf, PathBuf) {
        let (data, root) = (d.join("data"), d.join("root"));
        let x = staging(&data).join("x");
        put(&x, "tapkvm-data/tapkvm.db", b"NEW DB");
        put(&x, "tapkvm-data/notes.bin", b"not a data file: ignored");
        put(&x, "etc/tapkvm/config.toml", b"[server]\nname = \"from backup\"\n[video]\ndevice = \"/dev/video0\"\n");
        put(
            &x,
            "etc/NetworkManager/system-connections/home.nmconnection",
            b"[connection]\nid=Home\ninterface-name=wlan0\n[wifi]\nmode=infrastructure\n",
        );
        put(&x, "etc/hostname", b"newbox\n");
        put(&x, "etc/ssh/sshd_config.d/10-tapkvm.conf", b"PasswordAuthentication no\n");
        let accounts = json!([
            { "name": "zz-restore-test", "sudo": false, "nopasswd": false, "keys": [KEY] },
            { "name": "Not Valid", "sudo": true, "nopasswd": true, "keys": [] },
        ]);
        put(&x, "tapkvm-manifest/accounts.json", accounts.to_string().as_bytes());
        put(&data, "tapkvm.db", b"OLD DB");
        put(&root, "etc/tapkvm/config.toml", b"[server]\nname = \"here\"\n[video]\ndevice = \"/dev/video2\"\n");
        (data, root)
    }

    /// [`apply_now`] of a backup whose server listens on `port`.
    async fn apply_at(t: &Target, data: &Path, identity: &str, port: u16) -> anyhow::Result<()> {
        let f = staging(data).join("x/etc/tapkvm/config.toml");
        let mut c: toml_edit::DocumentMut = std::fs::read_to_string(&f).unwrap().parse().unwrap();
        c["server"]["https_port"] = toml_edit::value(i64::from(port));
        std::fs::write(&f, c.to_string()).unwrap();
        apply_now(t, data, identity, "wlan0").await
    }

    #[tokio::test]
    async fn an_applied_restore_installs_merged_files_and_replays_accounts() {
        let d = fresh("apply-ok");
        let (data, root) = staged_restore(&d);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let s = Script::new(&[("", Ok(""))]);
        let t = Target { root: root.clone(), wait_s: 2, accounts: Some(vec![]) };
        crate::netd::nm::with_runner(s.clone(), apply_at(&t, &data, "backup", port)).await.unwrap();
        assert_eq!(std::fs::read(data.join("tapkvm.db")).unwrap(), b"NEW DB");
        assert_eq!(std::fs::read(data.join("tapkvm.db.before-restore")).unwrap(), b"OLD DB", "kept for the server's audit entries");
        assert!(!data.join("notes.bin").exists());
        let cfg = std::fs::read_to_string(root.join("etc/tapkvm/config.toml")).unwrap();
        assert!(cfg.contains("from backup") && cfg.contains("/dev/video2") && !cfg.contains("/dev/video0"), "{cfg}");
        let profile = std::fs::read_to_string(root.join("etc/NetworkManager/system-connections/home.nmconnection")).unwrap();
        assert!(!profile.contains("interface-name"), "{profile}");
        assert_eq!(std::fs::read_to_string(root.join("etc/hostname")).unwrap(), "newbox\n", "identity = backup");
        let dropin = std::fs::read_to_string(root.join("etc/ssh/sshd_config.d/10-tapkvm.conf")).unwrap();
        assert!(dropin.contains("\n# PasswordAuthentication no  # not restored"), "no key here: {dropin}");
        let marker: Value = serde_json::from_slice(&std::fs::read(data.join(MARKER)).unwrap()).unwrap();
        assert_eq!((marker["state"].as_str(), marker["identity"].as_str()), (Some("applied"), Some("backup")));
        let calls = s.calls();
        for want in
            ["systemctl stop tapkvm-server", "nmcli connection reload", "hostnamectl set-hostname newbox", "systemctl start tapkvm-server"]
        {
            assert!(calls.iter().any(|c| c == want), "{want}: {calls:?}");
        }
        assert!(calls.iter().any(|c| c.starts_with("useradd -m -s ") && c.ends_with(" zz-restore-test")), "{calls:?}");
        assert!(!calls.iter().any(|c| c.contains("Not Valid")), "invalid names are skipped");
        // Each file has its owner before it takes its name, and only the
        // restored files change owner (1.2.0 re-audit).
        assert!(!calls.iter().any(|c| c.starts_with("chown")), "{calls:?}");
        use std::os::unix::fs::MetadataExt;
        let owner = std::fs::metadata(&data).map(|m| (m.uid(), m.gid())).unwrap();
        for f in ["tapkvm.db", "tapkvm.db.before-restore", MARKER] {
            let m = std::fs::symlink_metadata(data.join(f)).unwrap();
            assert_eq!((m.is_file(), (m.uid(), m.gid())), (true, owner), "{f}");
        }
        drop(listener);
    }

    /// Re-audit: one preparation or restore at a time, a staging folder that
    /// others can enter is not applied, and the old one in the data folder goes.
    #[tokio::test]
    async fn the_staging_folder_is_private_and_has_one_user() {
        use std::os::unix::fs::PermissionsExt;
        let d = fresh("staging");
        let data = d.join("data");
        std::fs::create_dir_all(d.join("elsewhere")).unwrap();
        std::fs::write(d.join("elsewhere/keep"), "x").unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(d.join("elsewhere"), data.join(".restore")).unwrap();
        let st = make_staging(&data, 0).unwrap();
        assert!(!st.starts_with(&data) && safe::is_private_dir(&st));
        assert!(std::fs::symlink_metadata(data.join(".restore")).is_err() && d.join("elsewhere/keep").exists());
        let s = Staged { token: "tok".into(), created: crate::db::unix_now(), report: json!({}) };
        std::fs::write(st.join("staged.json"), serde_json::to_vec(&s).unwrap()).unwrap();
        {
            let _held = claim(&data).unwrap();
            assert!(apply("tok", "keep", &data, "wlan0").await.unwrap_err().to_string().contains("another restore is in progress"));
        }
        std::fs::set_permissions(&st, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(apply("tok", "keep", &data, "wlan0").await.unwrap_err().to_string(), "no restore is prepared");
        // The start of the helper: a recent preparation stays, an old one goes,
        // the copies of an interrupted restore stay.
        std::fs::create_dir_all(data.join(".restore/x")).unwrap();
        clear_leftovers(&data);
        assert!(st.exists() && !data.join(".restore").exists());
        let old = Staged { created: crate::db::unix_now() - 4000, ..s };
        std::fs::write(st.join("staged.json"), serde_json::to_vec(&old).unwrap()).unwrap();
        std::fs::create_dir_all(st.join("rollback")).unwrap();
        clear_leftovers(&data);
        assert!(st.exists());
        std::fs::remove_dir(st.join("rollback")).unwrap();
        clear_leftovers(&data);
        assert!(!st.exists());
    }

    /// The port and the address come from the restored configuration, not from
    /// the one that the helper read at its start: a backup with another HTTPS
    /// port was rolled back although the service ran.
    #[tokio::test]
    async fn the_service_is_expected_where_the_restored_configuration_puts_it() {
        for (bind, ip) in [("0.0.0.0", "127.0.0.1"), ("127.0.0.7", "127.0.0.7"), ("[::]", "127.0.0.1")] {
            let d = fresh("apply-port");
            let (data, root) = staged_restore(&d);
            let listener = std::net::TcpListener::bind((ip, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            put(&staging(&data).join("x"), "etc/tapkvm/config.toml", format!("[server]\nhttps_port = {port}\n").as_bytes());
            put(&root, "etc/tapkvm/config.toml", format!("[server]\nbind = \"{bind}\"\nhttps_port = 1\n").as_bytes());
            let s = Script::new(&[("systemctl is-active firewalld", Ok("active")), ("firewall-cmd --query-port", Ok("no")), ("", Ok(""))]);
            let t = Target { root, wait_s: 2, accounts: Some(vec![]) };
            let r = crate::netd::nm::with_runner(s.clone(), apply_now(&t, &data, "keep", "wlan0")).await;
            assert!(r.is_ok(), "{bind}: {r:?}");
            let want = format!("firewall-cmd --permanent --add-port {port}/tcp");
            assert!(s.calls().contains(&want), "the new port is opened: {:?}", s.calls());
            assert_eq!(std::fs::read(data.join("tapkvm.db")).unwrap(), b"NEW DB", "{bind}");
        }
    }

    /// The key of root does not keep SSH open while root may not sign in with it.
    #[tokio::test]
    async fn a_restore_turns_password_sign_in_off_only_if_a_key_lets_somebody_in() {
        for (root_login, off) in [("no", false), ("without-password", true)] {
            let d = fresh(&format!("apply-ssh-{root_login}"));
            let (data, root) = staged_restore(&d);
            let home = d.join("root-home").to_string_lossy().into_owned();
            let admin = Passwd { name: "root".into(), uid: 0, gid: unsafe { libc::getgid() }, home, shell: "/bin/bash".into() };
            crate::netd_admin::add_key_for(&admin, KEY).unwrap();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let sshd = format!("passwordauthentication no\npermitrootlogin {root_login}\n");
            let s = Script::new(&[("sshd -T", Ok(sshd.as_str())), ("", Ok(""))]);
            let t = Target { root: root.clone(), wait_s: 2, accounts: Some(vec![admin]) };
            crate::netd::nm::with_runner(s, apply_at(&t, &data, "keep", port)).await.unwrap();
            let dropin = std::fs::read_to_string(root.join("etc/ssh/sshd_config.d/10-tapkvm.conf")).unwrap();
            assert_eq!(dropin.lines().any(|l| l == "PasswordAuthentication no"), off, "{root_login}: {dropin}");
        }
    }

    #[tokio::test]
    async fn a_restore_whose_service_does_not_come_back_is_rolled_back() {
        let d = fresh("apply-back");
        let (data, root) = staged_restore(&d);
        let s = Script::new(&[("", Ok(""))]);
        s.set("systemctl start", Err("Job for tapkvm-server.service failed"));
        let t = Target { root: root.clone(), wait_s: 0, accounts: Some(vec![]) };
        let e = crate::netd::nm::with_runner(s.clone(), apply_at(&t, &data, "keep", 1)).await.unwrap_err().to_string();
        assert!(e.contains("Job for tapkvm-server.service failed"), "{e}");
        assert_eq!(std::fs::read(data.join("tapkvm.db")).unwrap(), b"OLD DB", "put back");
        assert!(!data.join("tapkvm.db.before-restore").exists());
        assert!(std::fs::read_to_string(root.join("etc/tapkvm/config.toml")).unwrap().contains("\"here\""));
        assert!(!root.join("etc/NetworkManager/system-connections/home.nmconnection").exists(), "files it created are gone");
        assert!(!root.join("etc/hostname").exists(), "identity = keep: never written");
        let marker: Value = serde_json::from_slice(&std::fs::read(data.join(MARKER)).unwrap()).unwrap();
        assert_eq!(marker["state"], "rolled_back");
        assert!(marker["error"].as_str().unwrap().contains("failed"));
        assert_eq!(s.count("hostnamectl"), 0);

        // Started, but not answering in time: rolled back as well.
        let d = fresh("apply-silent");
        let (data, root) = staged_restore(&d);
        let s = Script::new(&[("", Ok(""))]);
        let t = Target { root, wait_s: 0, accounts: Some(vec![]) };
        let e = crate::netd::nm::with_runner(s, apply_at(&t, &data, "keep", 1)).await.unwrap_err().to_string();
        assert_eq!(e, "the service did not come back within 0 s");
        assert_eq!(std::fs::read(data.join("tapkvm.db")).unwrap(), b"OLD DB");
    }
}
