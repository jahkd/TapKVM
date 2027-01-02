//! What goes through the root helper: Wi-Fi and hotspot, system actions, SSH keys and Linux users, the file manager.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;
use crate::page::Page;

// --------------------------------------------------------------------- wifi

pub(crate) async fn wifi_status(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let mut v = netd(&app, NetdRequest::Status).await?.0;
    if let Some(o) = v.as_object_mut() {
        o.remove("events");
    }
    Ok(Json(v))
}

pub(crate) async fn wifi_scan(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::NetworkManage)?;
    netd(&app, NetdRequest::Scan).await
}

#[derive(Deserialize)]
pub struct WifiConnect {
    pub ssid: String,
    pub password: Option<String>,
    /// A network that doesn't broadcast its name ("Other network…" on the page).
    #[serde(default)]
    pub hidden: bool,
}

pub(crate) async fn wifi_connect(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<WifiConnect>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let t = b.ssid.clone();
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "wifi.connect",
        &t,
        NetdRequest::Connect { ssid: b.ssid, password: b.password, hidden: b.hidden },
    )
    .await
}

#[derive(Deserialize)]
pub(crate) struct Ssid {
    ssid: String,
}

pub(crate) async fn wifi_forget(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Ssid>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let t = b.ssid.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "wifi.forget", &t, NetdRequest::Forget { ssid: b.ssid }).await
}

#[derive(Deserialize)]
pub(crate) struct Hotspot {
    password: Option<String>,
    /// Empty or missing keeps the saved name.
    ssid: Option<String>,
    /// Back to the default name (the given `ssid` is then ignored).
    #[serde(default)]
    reset_ssid: bool,
}

pub(crate) async fn hotspot_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Hotspot>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let req = NetdRequest::SetHotspot {
        password: b.password.filter(|p| !p.is_empty()),
        ssid: b.ssid.filter(|s| !s.is_empty() && !b.reset_ssid),
        reset_ssid: b.reset_ssid,
    };
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.settings", "", req).await
}

pub(crate) async fn hotspot_start(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.start", "", NetdRequest::StartHotspot).await
}

/// Exactly one of the two.
#[derive(Deserialize)]
pub(crate) struct Radio {
    wifi: Option<crate::netd_compliance::WifiChoice>,
    bluetooth: Option<bool>,
}

/// The change, for the audit trail. `None`: not exactly one of the two.
pub(crate) fn radio_target(wifi: Option<crate::netd_compliance::WifiChoice>, bluetooth: Option<bool>) -> Option<String> {
    match (wifi, bluetooth) {
        (Some(w), None) => Some(format!("wifi: {}", w.label())),
        (None, Some(on)) => Some(format!("bluetooth: {}", if on { "on" } else { "off" })),
        _ => None,
    }
}

/// Wi-Fi: on, only for the setup hotspot, or off. Bluetooth: on or off (D220).
pub(crate) async fn radio_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Radio>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let target = radio_target(b.wifi, b.bluetooth).ok_or_else(|| ApiErr::bad("send either wifi or bluetooth"))?;
    let req = NetdRequest::SetRadio { wifi: b.wifi, bluetooth: b.bluetooth };
    netd_audited(&app, &a.username, &ip_of(&addr), "wifi.radio", &target, req).await
}

pub(crate) async fn hotspot_stop(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.stop", "", NetdRequest::StopHotspot).await
}

// ------------------------------------------------------------------- system

/// The optional body of a reboot or restart: the accepted risks, if any.
#[derive(Deserialize, Default)]
pub(crate) struct PowerBody {
    pub(crate) risk_ack: Option<String>,
}

/// The body is optional (older pages and scripts send none).
pub(crate) fn power_body(b: &axum::body::Bytes) -> PowerBody {
    crate::bounded_json::parse(b, crate::bounded_json::SMALL_BODY, "body").unwrap_or_default()
}

pub(crate) async fn reboot(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, b: axum::body::Bytes) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let (ip, ack) = (ip_of(&addr), power_body(&b).risk_ack);
    let req = reboot_request(&app, &a.username, &ip, ack.as_deref())?;
    let r = saved_then(&app, &a.username, &ip, "system.reboot", "reboot", req, ack.as_deref()).await;
    r.map_err(reboot_question)
}

/// The restart to ask the helper for. It refuses the usual one during the
/// system updates (D197), unless that risk was accepted.
pub(crate) fn reboot_request(app: &App, actor: &str, ip: &str, ack: Option<&str>) -> Result<NetdRequest, ApiErr> {
    if !crate::risk::acked(ack, crate::risk::REBOOT_UPDATES) {
        return Ok(NetdRequest::Reboot);
    }
    crate::risk::check(app, crate::risk::REBOOT_UPDATES, None, ack, "", (actor, ip))?;
    Ok(NetdRequest::RebootDuringUpdates)
}

/// A refusal of the helper that names a risk becomes the question.
pub(crate) fn reboot_question(e: ApiErr) -> ApiErr {
    crate::risk::from_helper(e.message()).unwrap_or(e)
}

pub(crate) async fn restart(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, b: axum::body::Bytes) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let ack = power_body(&b).risk_ack;
    saved_then(&app, &a.username, &ip_of(&addr), "system.restart", "restart", NetdRequest::RestartServer, ack.as_deref()).await
}

/// A reboot or restart (D142): the request goes into the audit trail first,
/// then that and everything else only in RAM (the database, the event log)
/// is saved to the system disk, and only then is the root helper asked. A
/// save that fails asks first (accepted risk `reboot.unsaved`, every time):
/// rebooting then loses what the disk doesn't have.
pub(crate) async fn saved_then(app: &App, actor: &str, ip: &str, action: &str, what: &str, req: NetdRequest, ack: Option<&str>) -> R {
    saved_or_accepted(app, actor, ip, action, "", what, ack)?;
    let r = netd(app, req).await;
    if let Err(e) = &r {
        audit(app, actor, ip, action, "", &e.1);
    }
    r
}

/// The gate before a reboot or restart (D142; also Run now on a restart job,
/// P-B4): the request goes into the audit trail, then everything only in RAM
/// is saved; a failed save is refused with the reason unless the caller
/// accepts the `reboot.unsaved` risk (`ack`), every time.
pub(crate) fn saved_or_accepted(
    app: &App,
    actor: &str,
    ip: &str,
    action: &str,
    target: &str,
    what: &str,
    ack: Option<&str>,
) -> Result<(), ApiErr> {
    audit(app, actor, ip, action, target, "requested. Saving to the system disk first");
    if let Err(e) = save_for_power(app) {
        audit(app, actor, ip, action, target, &format!("not saved to the system disk: {e}"));
        let detail = format!(
            "Could not save to the system disk first ({e}), so the {what} was not started. Check the disk (Dashboard → Storage & integrity)."
        );
        crate::risk::check(app, crate::risk::REBOOT_UNSAVED, None, ack, &detail, (actor, ip))?;
        audit(app, actor, ip, action, target, "unsaved: started anyway (risk accepted)");
    }
    Ok(())
}

/// Save what is only in RAM (the event log, then the database) to the system
/// disk, as before a reboot; the error says why it could not be saved.
pub(crate) fn save_for_power(app: &App) -> Result<(), String> {
    flush_events(app);
    let saved = app.db.flush();
    app.storage.lock().unwrap().record(saved.as_ref().map_err(|e| format!("{e:#}")));
    saved.map(|_| ()).map_err(|e| format!("{e:#}"))
}

pub(crate) async fn flush_db(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    flush_events(&app);
    let r = app.db.flush()?;
    audit(&app, &a.username, &ip_of(&addr), "db.flush", "", "ok");
    app.storage.lock().unwrap().record(Ok(&r));
    Ok(Json(json!(r)))
}

// ------------------------------------------------------------------ backups (D107)

/// The backup list: every backup in the backup folder, the one being made,
/// the schedule and the key status. A read (names and dates only):
/// `settings.view`; everything that makes, hands out or changes a backup is
/// `system.manage` (always elevated).
pub(crate) async fn backups_list(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let mut v = crate::monitor::backup_status(&app);
    let dir = crate::monitor::backup_dir(&app).await.map_err(ApiErr::bad)?;
    let r = app.netd.request(&NetdRequest::BackupList { dir }).await.map_err(|e| ApiErr::unavailable(e.to_string()))?;
    if !r.ok {
        return Err(ApiErr::bad(r.error.unwrap_or_default()));
    }
    for (k, x) in r.data.as_object().cloned().unwrap_or_default() {
        v[k.as_str()] = x;
    }
    v["running"] = json!(crate::monitor::backup_running(&app).map(|(k, t)| json!({ "kind": k, "started": t })));
    #[cfg(unix)]
    {
        v["max_age_days"] = json!(crate::netd_admin::SCHEDULED_MAX_AGE_DAYS);
    }
    Ok(Json(v))
}

/// Make a backup by hand, in the background (kept until deleted). Elevated.
pub(crate) async fn backups_create(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    if let Some((k, _)) = crate::monitor::backup_running(&app) {
        return Err(ApiErr::bad(format!("a {k} backup is being made already")));
    }
    flush_events(&app);
    let (user, ip) = (a.username.clone(), ip_of(&addr));
    audit(&app, &user, &ip, "backup.create", "manual", "started");
    let app2 = app.clone();
    let work = async move {
        let r = crate::monitor::backup_now(&app2, "manual").await;
        let what = match &r {
            Ok(v) => v["name"].as_str().unwrap_or_default().to_string(),
            Err(e) => e.clone(),
        };
        audit(&app2, &user, &ip, "backup.created", &what, if r.is_ok() { "ok" } else { "failed" });
    };
    if crate::tunnel::tunnelled() {
        tokio::spawn(crate::tunnel::as_tunnelled(work))
    } else {
        tokio::spawn(work)
    };
    Ok(Json(json!({ "started": true })))
}

#[derive(Deserialize)]
pub(crate) struct BackupName {
    name: String,
    #[serde(default)]
    passphrase: Option<String>,
}

/// Download one backup from the list (as stored, encrypted): elevated.
pub(crate) async fn backups_download(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Query(q): Query<BackupName>,
) -> Result<Response, ApiErr> {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let dir = crate::monitor::backup_dir(&app).await.map_err(ApiErr::bad)?;
    audit(&app, &a.username, &ip_of(&addr), "backup.download", &q.name, "ok");
    let _ = app.db.set_setting("backup.last_download", &unix_now().to_string());
    netd_download(&app, NetdRequest::BackupFetch { dir, name: q.name.clone() }, &q.name).await
}

/// Add a backup file to the list (D112): the raw `.tapkvmbak` as the body.
/// Elevated and audited like the other backup actions; the root helper checks
/// the file and names it from its own header.
pub(crate) async fn backups_upload(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, body: Body) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let size = content_length(&h)?;
    let dir = crate::monitor::backup_dir(&app).await.map_err(ApiErr::bad)?;
    let r = netd_upload(&app, NetdRequest::BackupUpload { size, dir }, body).await;
    let what = match &r {
        Ok(Json(v)) => format!("{} ({size} bytes)", v["name"].as_str().unwrap_or_default()),
        Err(_) => format!("upload, {size} bytes"),
    };
    audit(&app, &a.username, &ip_of(&addr), "backup.upload", &what, if r.is_ok() { "ok" } else { "failed" });
    let _ = app.db.flush();
    r
}

/// Delete one backup from the list: elevated.
pub(crate) async fn backups_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<BackupName>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let dir = crate::monitor::backup_dir(&app).await.map_err(ApiErr::bad)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "backup.delete", &b.name, NetdRequest::BackupDelete { dir, name: b.name.clone() }).await
}

/// A fresh install: only the first admin, no paired apps. Then a restore
/// brings the backup's accounts back by default (D108); otherwise this
/// device's accounts are kept.
fn fresh_install(app: &App) -> bool {
    app.db.list_users().map(|u| u.len() <= 1).unwrap_or(false) && app.db.list_devices().map(|d| d.is_empty()).unwrap_or(false)
}

/// Add what the page needs to choose to a restore preflight.
fn with_defaults(app: &App, r: R) -> R {
    let Json(mut v) = r?;
    let fresh = fresh_install(app);
    v["fresh_install"] = json!(fresh);
    v["default_identity"] = json!(if fresh { "backup" } else { "keep" });
    Ok(Json(v))
}

/// Prepare a restore of one backup from the list (D108): checked and
/// unpacked, nothing changed yet. Elevated.
pub(crate) async fn backups_restore(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<BackupName>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let dir = crate::monitor::backup_dir(&app).await.map_err(ApiErr::bad)?;
    let passphrase = b.passphrase.filter(|p| !p.is_empty());
    let r = netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "backup.restore_prepare",
        &b.name,
        NetdRequest::BackupRestoreFile { dir, name: b.name.clone(), passphrase },
    )
    .await;
    with_defaults(&app, r)
}

#[derive(Deserialize)]
pub(crate) struct RestoreApply {
    token: String,
    identity: String,
}

/// Apply a prepared restore (D108). The service restarts; it is rolled back
/// by itself if it doesn't come back. Elevated, audited with the choice.
pub(crate) async fn backups_restore_apply(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Json(b): Json<RestoreApply>,
) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    if !["keep", "backup"].contains(&b.identity.as_str()) {
        return Err(ApiErr::bad("identity must be keep or backup"));
    }
    flush_events(&app);
    let _ = app.db.flush();
    let what = format!("identity: {}", b.identity);
    let r = netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "backup.restore",
        &what,
        NetdRequest::RestoreApply { token: b.token, identity: b.identity },
    )
    .await;
    let _ = app.db.flush();
    r
}

#[derive(Deserialize)]
pub(crate) struct Recovery {
    passphrase: Option<String>,
}

/// Set or remove the recovery passphrase that lets a new device open this
/// device's backups: `security.manage`, elevated, audited (never the passphrase).
pub(crate) async fn backups_recovery(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Recovery>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let p = b.passphrase.filter(|p| !p.is_empty());
    if let Some(p) = &p
        && p.chars().count() < crate::backup_crypt::MIN_PASSPHRASE
    {
        return Err(ApiErr::bad(format!("the recovery passphrase needs at least {} characters", crate::backup_crypt::MIN_PASSPHRASE)));
    }
    let what = if p.is_some() { "backup.recovery_set" } else { "backup.recovery_removed" };
    netd_audited(&app, &a.username, &ip_of(&addr), what, "", NetdRequest::BackupRecovery { passphrase: p }).await
}

/// Restore from an uploaded backup (encrypted `.tapkvmbak` only, D133);
/// the passphrase, when needed, comes in `X-Backup-Passphrase`.
pub(crate) async fn restore(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, body: Body) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let size = content_length(&h)?;
    let passphrase = h.get("x-backup-passphrase").and_then(|v| v.to_str().ok()).map(str::to_string).filter(|p| !p.is_empty());
    let r = with_defaults(&app, netd_upload(&app, NetdRequest::Restore { size, passphrase }, body).await);
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "backup.restore_prepare",
        &format!("upload, {size} bytes"),
        if r.is_ok() { "ok" } else { "failed" },
    );
    let _ = app.db.flush();
    r
}

pub(crate) async fn diagnostics(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let a = need_elev(&app, &h, &m, Perm::LogsView)?;
    flush_events(&app);
    let dump = crate::app::runtime_dir().join("events.txt");
    let evs = app.db.query_events("info", "", 0, None)?;
    let text: String =
        evs.iter().rev().map(|e| format!("{}\t{}\t{}\t{}\n", crate::events::fmt_ts(e.ts), e.level, e.source, e.message)).collect();
    std::fs::write(&dump, text)?;
    audit(&app, &a.username, &ip_of(&addr), "diagnostics.download", "", "ok");
    netd_download(&app, NetdRequest::Diagnostics { extra: Some(dump.to_string_lossy().into_owned()) }, "tapkvm-diagnostics.tar.gz").await
}

// ---------------------------------------------------------------------- SSH

#[derive(Deserialize)]
pub(crate) struct UserQ {
    user: String,
}

pub(crate) async fn ssh_users(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SshManage)?;
    netd(&app, NetdRequest::LinuxUsers).await
}

pub(crate) async fn ssh_keys(State(app): St, h: HeaderMap, m: Method, Query(q): Query<UserQ>) -> R {
    need(&app, &h, &m, Perm::SshManage)?;
    let mut v = netd(&app, NetdRequest::SshKeys { user: q.user }).await?.0;
    if let Some(o) = v.as_object_mut() {
        o.remove("raw");
    }
    Ok(Json(v))
}

pub(crate) async fn ssh_keys_download(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Query(q): Query<UserQ>,
) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let v = netd(&app, NetdRequest::SshKeys { user: q.user.clone() }).await?.0;
    audit(&app, &a.username, &ip_of(&addr), "ssh.keys.download", &q.user, "ok");
    Ok(attachment(&format!("authorized_keys-{}", q.user), "text/plain", Body::from(v["raw"].as_str().unwrap_or("").to_string())))
}

#[derive(Deserialize)]
pub(crate) struct KeyAdd {
    user: String,
    key: String,
}

pub(crate) async fn ssh_key_add(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<KeyAdd>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = b.user.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "ssh.key.add", &t, NetdRequest::AddSshKey { user: b.user, key: b.key }).await
}

#[derive(Deserialize)]
pub(crate) struct KeyDel {
    user: String,
    fingerprint: String,
}

pub(crate) async fn ssh_key_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<KeyDel>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} {}", b.user, b.fingerprint);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "ssh.key.remove",
        &t,
        NetdRequest::RemoveSshKey { user: b.user, fingerprint: b.fingerprint },
    )
    .await
}

#[derive(Deserialize)]
pub(crate) struct Keygen {
    user: String,
    comment: Option<String>,
    #[serde(default)]
    authorize: bool,
    key_type: Option<String>,
    passphrase: Option<String>,
}

pub(crate) async fn ssh_keygen(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Keygen>) -> R {
    // A new key is a credential: elevated, and audited with its type (never the passphrase).
    let a = need_elev(&app, &h, &m, Perm::SshManage)?;
    let kt = b.key_type.clone().unwrap_or_else(|| "ed25519".into());
    let pp = b.passphrase.clone().unwrap_or_default();
    let t = format!("{} ({kt}, passphrase={}, authorize={})", b.user, !pp.is_empty(), b.authorize);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "ssh.keygen",
        &t,
        NetdRequest::SshKeygen {
            user: b.user,
            comment: b.comment.unwrap_or_default(),
            authorize: b.authorize,
            key_type: kt,
            passphrase: pp,
        },
    )
    .await
}

#[derive(Deserialize)]
pub(crate) struct SshSet {
    password_auth: Option<bool>,
    root_login: Option<String>,
}

pub(crate) async fn ssh_settings(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SshSet>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("password_auth={:?} root_login={:?}", b.password_auth, b.root_login);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "sshd.settings",
        &t,
        NetdRequest::SetSshSettings { password_auth: b.password_auth, root_login: b.root_login },
    )
    .await
}

#[derive(Deserialize)]
pub(crate) struct LinuxUser {
    name: String,
    password: Option<String>,
    #[serde(default)]
    sudo: bool,
    #[serde(default)]
    remove_home: bool,
}

pub(crate) async fn linux_user_create(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<LinuxUser>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} (sudo={})", b.name, b.sudo);
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "linux.user.create",
        &t,
        NetdRequest::CreateLinuxUser { name: b.name, password: b.password, sudo: b.sudo },
    )
    .await
}

pub(crate) async fn linux_user_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<LinuxUser>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} (remove_home={})", b.name, b.remove_home);
    let req = NetdRequest::DeleteLinuxUser { name: b.name.clone(), remove_home: b.remove_home };
    let r = netd(&app, req).await;
    // The account can be gone while its home folder stayed: the entry says so.
    let t = match r.as_ref().ok().and_then(|d| d["warning"].as_str()) {
        Some(w) => format!("{t}: {w}"),
        None => t,
    };
    audit(&app, &a.username, &ip_of(&addr), "linux.user.delete", &t, r.as_ref().map_or_else(|e| e.1.as_str(), |_| "ok"));
    // The web terminal keeps names: a later account of this name must not get one.
    let mut users = crate::terminal::users(&app);
    if r.is_ok() && users.contains(&b.name) {
        users.retain(|u| *u != b.name);
        app.db.set_setting("terminal.user", &users.join(" "))?;
        if users.is_empty() {
            app.db.set_setting("terminal.enabled", "0")?;
        }
        let now = if crate::terminal::enabled(&app) { format!("on, as {}", users.join(" ")) } else { "off".into() };
        audit(&app, &a.username, &ip_of(&addr), "terminal.settings", &format!("{now} (the account {} was deleted)", b.name), "ok");
    }
    r
}

pub(crate) async fn linux_user_password(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<LinuxUser>) -> R {
    let a = need(&app, &h, &m, Perm::SshManage)?;
    let t = b.name.clone();
    let pw = b.password.ok_or_else(|| ApiErr::bad("password required"))?;
    netd_audited(&app, &a.username, &ip_of(&addr), "linux.user.password", &t, NetdRequest::SetLinuxPassword { name: b.name, password: pw })
        .await
}

// -------------------------------------------------------------------- files

#[derive(Deserialize)]
pub(crate) struct PathQ {
    path: String,
    #[serde(default)]
    overwrite: bool,
}

pub(crate) async fn files_list(State(app): St, h: HeaderMap, m: Method, Query(q): Query<PathQ>, Query(page): Query<Page>) -> R {
    need(&app, &h, &m, Perm::FilesRead)?;
    netd(&app, NetdRequest::ListDir { path: q.path, page }).await
}

pub(crate) async fn files_download(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Query(q): Query<PathQ>,
) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::FilesRead)?;
    let r = netd_download(&app, NetdRequest::Download { path: q.path.clone() }, "download").await;
    audit(&app, &a.username, &ip_of(&addr), "file.download", &q.path, if r.is_ok() { "ok" } else { "failed" });
    r
}

/// An absolute path that doesn't climb (`..`, `.`) or hide a NUL: checked
/// here too, so such a path never reaches the root helper.
fn plain_path(p: &str) -> Result<(), ApiErr> {
    let path = std::path::Path::new(p);
    let climbs = path.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir));
    if !path.is_absolute() || p.contains('\0') || climbs || p.split('/').any(|s| s == "." || s == "..") {
        return Err(ApiErr::bad("use an absolute path without . or .."));
    }
    Ok(())
}

/// Show a file in the browser (item 9): the part a `Range` header asks for,
/// inline, with a content type by extension (web pages and SVG as text), in
/// a sandbox. The same permission and elevation as a download; audited.
pub(crate) async fn files_view(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Query(q): Query<PathQ>,
) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::FilesRead)?;
    let range = h.get(header::RANGE).and_then(|v| v.to_str().ok()).map(String::from);
    let r = match plain_path(&q.path) {
        Ok(()) => netd_view(&app, NetdRequest::FileView { path: q.path.clone(), range }).await,
        Err(e) => Err(e),
    };
    audit(&app, &a.username, &ip_of(&addr), "file.view", &q.path, if r.is_ok() { "ok" } else { "failed" });
    r
}

pub(crate) async fn files_upload(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Query(q): Query<PathQ>, body: Body) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let size = content_length(&h)?;
    let r = netd_upload(&app, NetdRequest::Upload { path: q.path.clone(), size, overwrite: q.overwrite }, body).await;
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "file.upload",
        &format!("{} ({size} bytes)", q.path),
        match &r {
            Ok(_) => "ok",
            Err(e) => &e.1,
        },
    );
    r
}

#[derive(Deserialize)]
pub(crate) struct FileOp {
    path: Option<String>,
    /// New folder (item 16 F7): one name inside `path`, joined here.
    name: Option<String>,
    from: Option<String>,
    to: Option<String>,
    #[serde(default)]
    recursive: bool,
}

pub(crate) async fn files_mkdir(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FileOp>) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let mut p = b.path.ok_or_else(|| ApiErr::bad("path required"))?;
    if let Some(name) = b.name {
        let name = name.trim();
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
            return Err(ApiErr::bad("name: one folder name, without \"/\" (not . or ..)"));
        }
        p = format!("{}/{name}", p.trim_end_matches('/'));
    }
    netd_audited(&app, &a.username, &ip_of(&addr), "file.mkdir", &p.clone(), NetdRequest::Mkdir { path: p }).await
}

pub(crate) async fn files_rename(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FileOp>) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let (f, t) = (b.from.ok_or_else(|| ApiErr::bad("from required"))?, b.to.ok_or_else(|| ApiErr::bad("to required"))?);
    netd_audited(&app, &a.username, &ip_of(&addr), "file.rename", &format!("{f} -> {t}"), NetdRequest::Rename { from: f, to: t }).await
}

pub(crate) async fn files_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FileOp>) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let p = b.path.ok_or_else(|| ApiErr::bad("path required"))?;
    let t = format!("{p} (recursive={})", b.recursive);
    netd_audited(&app, &a.username, &ip_of(&addr), "file.delete", &t, NetdRequest::Delete { path: p, recursive: b.recursive }).await
}

#[cfg(test)]
mod power_body_tests {
    use axum::body::Bytes;

    #[test]
    fn reads_the_accepted_risk_from_a_small_body_only() {
        let ack = |s: String| super::power_body(&Bytes::from(s)).risk_ack;
        assert_eq!(ack(r#"{"risk_ack":"reboot.unsaved"}"#.into()).as_deref(), Some("reboot.unsaved"));
        assert_eq!(ack(String::new()), None, "older pages send no body");
        assert_eq!(ack("[1]".into()), None, "a body of another shape accepts nothing");
        // Just under the limit is read; over it accepts nothing.
        let padded = |n: usize| format!(r#"{{"risk_ack":"reboot.unsaved","pad":"{}"}}"#, "x".repeat(n));
        let fixed = padded(0).len();
        assert_eq!(ack(padded(crate::bounded_json::SMALL_BODY - fixed)).as_deref(), Some("reboot.unsaved"));
        assert_eq!(ack(padded(crate::bounded_json::SMALL_BODY - fixed + 1)), None, "an oversized body accepts nothing");
    }
}
