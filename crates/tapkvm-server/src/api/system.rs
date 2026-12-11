//! What goes through the root helper: Wi-Fi and hotspot, system actions, SSH keys and Linux users, the file manager.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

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
}

pub(crate) async fn wifi_connect(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<WifiConnect>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let t = b.ssid.clone();
    netd_audited(&app, &a.username, &ip_of(&addr), "wifi.connect", &t, NetdRequest::Connect { ssid: b.ssid, password: b.password }).await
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
    ssid: Option<String>,
}

pub(crate) async fn hotspot_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<Hotspot>) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    let req = NetdRequest::SetHotspot { password: b.password.filter(|p| !p.is_empty()), ssid: b.ssid.filter(|s| !s.is_empty()) };
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.settings", "", req).await
}

pub(crate) async fn hotspot_start(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.start", "", NetdRequest::StartHotspot).await
}

pub(crate) async fn hotspot_stop(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::NetworkManage)?;
    netd_audited(&app, &a.username, &ip_of(&addr), "hotspot.stop", "", NetdRequest::StopHotspot).await
}

// ------------------------------------------------------------------- system

pub(crate) async fn reboot(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let _ = app.db.flush();
    netd_audited(&app, &a.username, &ip_of(&addr), "system.reboot", "", NetdRequest::Reboot).await
}

pub(crate) async fn restart(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let _ = app.db.flush();
    netd_audited(&app, &a.username, &ip_of(&addr), "system.restart", "", NetdRequest::RestartServer).await
}

pub(crate) async fn flush_db(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    flush_events(&app);
    let r = app.db.flush()?;
    audit(&app, &a.username, &ip_of(&addr), "db.flush", "", "ok");
    app.storage.lock().unwrap().record(Ok(&r));
    Ok(Json(json!(r)))
}

pub(crate) async fn backup(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    flush_events(&app);
    let snap = crate::app::runtime_dir().join("backup.db");
    app.db.snapshot_to(&snap)?;
    audit(&app, &a.username, &ip_of(&addr), "backup.download", "", "ok");
    let _ = app.db.set_setting("backup.last_download", &unix_now().to_string());
    let r = netd_download(&app, NetdRequest::Backup { db_snapshot: snap.to_string_lossy().into_owned() }, "tapkvm-backup.tar.gz").await;
    // The netd side reads the snapshot before streaming starts; remove it shortly after.
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let _ = std::fs::remove_file(snap);
    });
    r
}

pub(crate) async fn restore(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, body: Body) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let size = content_length(&h)?;
    let _ = app.db.flush();
    let r = netd_upload(&app, NetdRequest::Restore { size }, body).await;
    audit(&app, &a.username, &ip_of(&addr), "backup.restore", &format!("{size} bytes"), if r.is_ok() { "ok" } else { "failed" });
    let _ = app.db.flush();
    r
}

pub(crate) async fn update(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, body: Body) -> R {
    let a = need(&app, &h, &m, Perm::SystemManage)?;
    let size = content_length(&h)?;
    let r = netd_upload(&app, NetdRequest::Update { size }, body).await;
    let target = r.as_ref().ok().and_then(|j| j.0["version"].as_str().map(String::from)).unwrap_or_default();
    audit(
        &app,
        &a.username,
        &ip_of(&addr),
        "server.update",
        &format!("from {} to {target}", env!("CARGO_PKG_VERSION")),
        match &r {
            Ok(_) => "ok",
            Err(e) => &e.1,
        },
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
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "linux.user.delete",
        &t,
        NetdRequest::DeleteLinuxUser { name: b.name, remove_home: b.remove_home },
    )
    .await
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

pub(crate) async fn files_list(State(app): St, h: HeaderMap, m: Method, Query(q): Query<PathQ>) -> R {
    need(&app, &h, &m, Perm::FilesRead)?;
    netd(&app, NetdRequest::ListDir { path: q.path }).await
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
    from: Option<String>,
    to: Option<String>,
    #[serde(default)]
    recursive: bool,
}

pub(crate) async fn files_mkdir(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FileOp>) -> R {
    let a = need(&app, &h, &m, Perm::FilesWrite)?;
    let p = b.path.ok_or_else(|| ApiErr::bad("path required"))?;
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
