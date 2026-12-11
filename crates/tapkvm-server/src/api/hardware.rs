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
    if !list.iter().any(|s| s.name == name) {
        return Err(ApiErr::not_found());
    }
    let r = netd(&app, NetdRequest::ShareRemove { name: name.clone() }).await;
    if r.is_ok() {
        list.retain(|s| s.name != name);
        app.db.set_setting("shares.list", &serde_json::to_string(&list).unwrap_or_default())?;
    }
    audit(&app, &a.username, &ip_of(&addr), "share.remove", &name, if r.is_ok() { "ok" } else { "failed" });
    r
}
