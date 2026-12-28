//! Connected devices (D54) and network shares (D55).
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

// ------------------------------------------------ connected devices (D54)

pub(crate) async fn connected_get(State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need(&app, &h, &m, Perm::DashboardView)?;
    let show_mac = s.perms.contains(&Perm::NetworkManage);
    let usb = crate::devices::usb_devices(std::path::Path::new("/sys/bus/usb/devices"));
    let gadget: Vec<Value> = crate::devices::usb_gadget_links(std::path::Path::new("/sys/class/udc"))
        .into_iter()
        .map(|(udc, state, speed)| json!({ "controller": udc, "state": state, "speed": speed, "words": crate::devices::gadget_state_words(&state) }))
        .collect();
    let arp = std::fs::read_to_string("/proc/net/arp").unwrap_or_default();
    let input = app.input.lock().unwrap().clone();
    Ok(Json(json!({
        "usb": usb,
        "usb_host_link": gadget,
        "hdmi": { "source": input.source, "device": input.device, "backend": input.backend, "lost_since": input.lost_since, "hint": input.hint },
        "network": crate::devices::arp_neighbours(&arp, show_mac),
        "viewers": app.hub.viewer_count(),
    })))
}

/// The hardware inventory (D122): interfaces, Bluetooth, disks, PCI, USB,
/// sensors. Hardware addresses and serial numbers only for people who manage
/// the network or the system.
pub(crate) async fn hardware_get(State(app): St, h: HeaderMap, m: Method) -> R {
    let s = need(&app, &h, &m, Perm::DashboardView)?;
    Ok(Json(inventory(&app, &s).await?))
}

/// The same list as a file. It can hold hardware addresses and serial
/// numbers, so taking it away is in the audit trail.
pub(crate) async fn hardware_download(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let s = need(&app, &h, &m, Perm::DashboardView)?;
    let v = inventory(&app, &s).await?;
    audit(
        &app,
        &s.username,
        &ip_of(&addr),
        "hardware.download",
        if v["ids_shown"] == true { "with identifiers" } else { "without identifiers" },
        "ok",
    );
    let name = format!("{}-hardware.json", crate::config::hostname());
    Ok(attachment(&name, "application/json", Body::from(serde_json::to_vec_pretty(&v).unwrap_or_default())))
}

async fn inventory(app: &App, s: &crate::db::Session) -> Result<Value, ApiErr> {
    let show_ids = s.perms.contains(&Perm::NetworkManage) || s.perms.contains(&Perm::SystemManage);
    // Reads a few hundred small files (and pci.ids): off the async threads.
    let mut v = tokio::task::spawn_blocking(move || crate::hwinfo::collect(show_ids)).await.map_err(|e| ApiErr::bad(format!("{e}")))?;
    // Memory modules and a PC's serial number are root-only; without the
    // root helper the list lacks them.
    if app.netd.enabled()
        && let Ok(r) = app.netd.request(&NetdRequest::HardwareRoot).await
        && r.ok
    {
        crate::hwinfo::merge_root(&mut v, r.data, show_ids);
    }
    Ok(v)
}

/// The video encoders: which of them work, why the others do not, and how fast the one
/// in use is (`crate::encoders`).
pub(crate) async fn encoders_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    Ok(Json(encoders_json(&app)))
}

fn encoders_json(app: &App) -> Value {
    let backend = app.input.lock().unwrap().backend.clone();
    app.encoders.json(crate::pipeline::Backend::parse(&backend).unwrap_or(crate::pipeline::Backend::Uvc))
}

/// Test them again, after a new driver or on a computer that was busy. It answers at
/// once. The list says `testing` until the end.
pub(crate) async fn encoders_test(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SettingsManage)?;
    let Some(one) = app.encoders.try_start() else {
        return Err(ApiErr(StatusCode::CONFLICT, "A test of the video encoders runs already. Wait until it ends.".into(), None, None));
    };
    audit(&app, &a.username, &ip_of(&addr), "hardware.encoder_test", "", "ok");
    let v = encoders_json(&app);
    tokio::spawn(crate::encoders::test_again(app, one));
    Ok(Json(v))
}

// --------------------------------------------------- network shares (D55)

pub(crate) fn shares_list(app: &App) -> Vec<crate::shares::Share> {
    app.db.setting("shares.list").ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub(crate) async fn shares_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    let list = shares_list(&app);
    let names: Vec<String> = list.iter().map(|s| s.name.clone()).collect();
    let status = if app.netd.enabled() && !names.is_empty() {
        app.netd.request(&NetdRequest::ShareStatus { names }).await.ok().filter(|r| r.ok).map(|r| r.data).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let shares: Vec<Value> = list
        .iter()
        .map(|s| {
            let mut v = serde_json::to_value(s).unwrap_or_default();
            v["mount_point"] = json!(s.mount_point());
            v["status"] = status.get(&s.name).cloned().unwrap_or(Value::Null);
            v
        })
        .collect();
    Ok(Json(json!({ "shares": shares, "max": crate::shares::MAX_SHARES })))
}

#[derive(Deserialize)]
pub(crate) struct ShareSaveReq {
    share: crate::shares::Share,
    /// SMB only; omitted = keep the stored password.
    password: Option<String>,
}

pub(crate) async fn share_save(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<ShareSaveReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    b.share.validate().map_err(|e| ApiErr::bad(&e))?;
    let mut list = shares_list(&app);
    let exists = list.iter().any(|s| s.name == b.share.name);
    if !exists && list.len() >= crate::shares::MAX_SHARES {
        return Err(ApiErr::bad("at most 8 network shares"));
    }
    let what = format!("{} {:?} {}", b.share.name, b.share.kind, b.share.what());
    let r = netd(&app, NetdRequest::ShareSave { share: b.share.clone(), password: b.password }).await;
    // Saved in the list even when mounting failed now (it retries at boot);
    // only a validation error from the helper leaves the list unchanged.
    let keep = r.is_ok() || r.as_ref().err().is_some_and(|e| e.1.contains("mounting failed"));
    if keep {
        list.retain(|s| s.name != b.share.name);
        list.push(b.share);
        app.db.set_setting("shares.list", &serde_json::to_string(&list).unwrap_or_default())?;
    }
    audit(&app, &a.username, &ip_of(&addr), "share.save", &what, if r.is_ok() { "ok" } else { "failed" });
    r
}

pub(crate) async fn share_delete(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(name): Path<String>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    let mut list = shares_list(&app);
    let Some(share) = list.iter().find(|s| s.name == name) else {
        return Err(ApiErr::not_found());
    };
    // In use: like a USB drive (P-B7), choose another location first.
    let r = match in_use(&app, std::path::Path::new(&share.mount_point()), "share") {
        Ok(()) => netd(&app, NetdRequest::ShareRemove { name: name.clone() }).await,
        Err(e) => Err(e),
    };
    if r.is_ok() {
        list.retain(|s| s.name != name);
        app.db.set_setting("shares.list", &serde_json::to_string(&list).unwrap_or_default())?;
    }
    audit(&app, &a.username, &ip_of(&addr), "share.remove", &name, if r.is_ok() { "ok" } else { "failed" });
    r
}

// ---------------------------------------------- storage locations (D97)

/// Where recordings and backups can go: this device, memory, network
/// shares, USB drives. Also for those who may record (P-B8), to pick one.
pub(crate) async fn storage_locations(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView).or_else(|_| need(&app, &h, &m, Perm::RecordingManage))?;
    Ok(Json(json!({ "locations": crate::storage_locations::list(&app).await })))
}

/// USB drives plugged in (and added ones that aren't).
pub(crate) async fn usb_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView)?;
    if !app.netd.enabled() {
        return Ok(Json(json!({ "volumes": [], "note": "the system helper is not running" })));
    }
    let r = app.netd.request(&NetdRequest::UsbList).await.map_err(|e| ApiErr::unavailable(e.to_string()))?;
    if !r.ok {
        return Err(ApiErr::unavailable(r.error.unwrap_or_default()));
    }
    Ok(Json(r.data))
}

#[derive(Deserialize)]
pub(crate) struct UsbAddReq {
    uuid: String,
}

pub(crate) async fn usb_add(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<UsbAddReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    crate::usb_storage::id_for(&b.uuid).map_err(ApiErr::bad)?;
    let r = app.netd.request(&NetdRequest::UsbAdd { uuid: b.uuid.clone() }).await.map_err(|e| ApiErr::unavailable(e.to_string()))?;
    let outcome = if r.ok { "ok" } else { "failed" };
    audit(&app, &a.username, &ip_of(&addr), "usb.add", format!("{} {}", b.uuid, r.error.clone().unwrap_or_default()).trim(), outcome);
    if !r.ok {
        return Err(ApiErr::bad(r.error.unwrap_or_default()));
    }
    Ok(Json(r.data))
}

pub(crate) async fn usb_remove(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<String>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SystemManage)?;
    if !crate::usb_storage::valid_id(&id) {
        return Err(ApiErr::bad("invalid drive id"));
    }
    let r = match in_use(&app, std::path::Path::new(&crate::usb_storage::mount_point(&id)), "drive") {
        Ok(()) => netd(&app, NetdRequest::UsbRemove { id: id.clone() }).await,
        Err(e) => Err(e),
    };
    // The name on the page, not only the id of the mount.
    let text = |k: &str| r.as_ref().ok().and_then(|v| v[k].as_str()).filter(|t| !t.is_empty());
    let what = match (text("label"), text("uuid")) {
        (Some(label), Some(uuid)) => format!("{label} ({uuid})"),
        _ => id,
    };
    audit(&app, &a.username, &ip_of(&addr), "usb.remove", &what, if r.is_ok() { "ok" } else { "failed" });
    r
}

/// The storage location a recordings/backup folder is in (D97); a network
/// share must be one set up here (P-B6).
pub(crate) fn storage_root(app: &App, p: &std::path::Path) -> Result<std::path::PathBuf, ApiErr> {
    let root = crate::storage_locations::root_of(p, &app.cfg.server.data_dir).map_err(ApiErr::bad)?;
    if let Ok(name) = root.strip_prefix(crate::shares::MOUNT_ROOT) {
        let name = name.to_string_lossy();
        if !shares_list(app).iter().any(|s| s.name == name) {
            return Err(ApiErr::bad(format!("{name} is not a network share set up here (System → Storage & backup → Network shares)")));
        }
    }
    Ok(root)
}

/// P-B6: refused while the share or drive the folder is on isn't mounted
/// (asked on a separate thread: a share that stopped answering can't hold a worker).
pub(crate) async fn storage_mounted(p: &std::path::Path) -> Result<(), ApiErr> {
    let d = p.to_path_buf();
    crate::fsprobe::run(p, move || crate::storage_locations::check_mounted(&d)).await.map_err(ApiErr::bad)?.map_err(ApiErr::bad)
}

/// A share or drive (mounted at `mp`) recordings or scheduled backups are set
/// to use, or a recording is writing to, isn't removed (`what`: "share" or "drive").
fn in_use(app: &App, mp: &std::path::Path, what: &str) -> Result<(), ApiErr> {
    for (uses, key) in [("recordings", "recording.dir"), ("scheduled backups", "backup.dir")] {
        if app.db.setting(key)?.is_some_and(|d| std::path::Path::new(&d).starts_with(mp)) {
            return Err(ApiErr::bad(format!("{uses} are set to go to this {what}: choose another location first")));
        }
    }
    let st = app.recorder.status.lock().unwrap().clone();
    if st.active && st.dir.is_some_and(|d| std::path::Path::new(&d).starts_with(mp)) {
        return Err(ApiErr::bad(format!("a recording is running there: stop it before removing this {what}")));
    }
    Ok(())
}

/// Check a recordings/backup folder against the storage locations and
/// create it (owned by the TapKVM service account). Memory folders are made
/// directly: the runtime folder belongs to TapKVM.
pub(crate) async fn prepare_storage_dir(app: &App, dir: &str) -> Result<(), ApiErr> {
    let p = std::path::Path::new(dir);
    let root = storage_root(app, p)?;
    storage_mounted(p).await?;
    if root == crate::storage_locations::ram_root() || !app.netd.enabled() {
        let p = p.to_path_buf();
        let made = crate::fsprobe::run_change(&p.clone(), move |late| {
            // The wait (a dead share) is in looking; nothing is made after the caller gave up.
            crate::fsprobe::test_hang(&p);
            let _ = p.ancestors().find(|a| a.exists());
            if late() {
                return Ok(());
            }
            std::fs::create_dir_all(&p)
        })
        .await
        .map_err(ApiErr::bad)?;
        return made.map_err(|e| ApiErr::bad(format!("{dir}: {e}")));
    }
    let r = app.netd.request(&NetdRequest::StorageDir { path: dir.into() }).await.map_err(|e| ApiErr::unavailable(e.to_string()))?;
    if r.ok { Ok(()) } else { Err(ApiErr::bad(r.error.unwrap_or_default())) }
}
