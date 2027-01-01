//! Dashboard status and the list of current viewers.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

// ------------------------------------------------------------------- status

pub(crate) async fn status(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, tok) = own(&app, &h, &m, false)?;
    let me = json!({ "user": s.username, "role": s.role, "elevated_secs": app.sessions.elevation_left(&tok), "perms": crate::perm::keys(&s.perms), "build": { "dev": DEV_BUILD } });
    // The banner of every page (D197).
    let restart = crate::os_updates::restart::notice(&app, crate::os_updates::restart::may_postpone(&app, s.user_id));
    if !s.perms.contains(&Perm::DashboardView) {
        // Signed in, but no dashboard permission: only who they are.
        return Ok(Json(
            json!({ "server": { "name": app.server_name() }, "me": me, "notices": { "unread": super::notices::unread(&app, &s) }, "restart_notice": restart }),
        ));
    }
    let st = app.hub.status();
    let sys = crate::sysinfo::collect(&app.cfg.network.wifi_iface).await;
    let (warns, errors) = app.db.event_counts(crate::events::now_ms() - 86_400_000)?;
    let q = {
        let q = app.quality.lock().unwrap();
        let now = std::time::Instant::now();
        let held = q.held(now);
        json!({
            "level": q.level(),
            // Why level 0 is not in use, and for how many seconds at least.
            "held": held.map(|h| h.0),
            "held_s": held.map(|h| h.1.as_secs_f32().ceil() as u32),
            "pinned": q.pinned(),
            "budget_kbps": q.cfg.budget_kbps,
            "effective_budget_kbps": q.effective_budget(now),
            "ladder": q.ladder().iter().map(|l| json!({"width": l.width, "height": l.height, "fps": l.fps, "bitrate_kbps": l.bitrate_kbps})).collect::<Vec<_>>(),
        })
    };
    let mut wifi = app.wifi.lock().unwrap().clone();
    if let Some(w) = wifi.as_object_mut() {
        w.remove("events");
    }
    Ok(Json(json!({
        "server": { "name": app.server_name(), "version": env!("CARGO_PKG_VERSION"), "uptime_s": app.started.elapsed().as_secs(), "fingerprint": crate::tls::pretty(&app.tls_fingerprint), "custom_tls": crate::tls::is_custom(&app.cfg.server.data_dir) },
        "notices": { "unread": super::notices::unread(&app, &s) },
        "restart_notice": restart,
        "recording": *app.recorder.status.lock().unwrap(),
        "metrics_token": app.db.setting("metrics.token_hash")?.is_some_and(|t| !t.is_empty()),
        "stream": st,
        "video": app.hub.video_config(),
        "input": *app.input.lock().unwrap(),
        "audio": *app.audio.lock().unwrap(),
        "quality": q,
        "viewers": app.hub.viewer_count(),
        "max_viewers": app.cfg.server.max_viewers,
        "web_sessions": app.sessions.active_web_sessions(),
        "system": sys,
        "events_24h": { "warn": warns, "error": errors },
        "storage": *app.storage.lock().unwrap(),
        // The kind of the system disk the database is saved to ("SD card", "SSD"…; null when unknown).
        "disk_kind": Some(crate::hwprofile::current().disk).filter(|d| *d != crate::hwprofile::Disk::Unknown).map(|d| d.label()),
        "wifi": wifi,
        "clock": crate::clock::status_for(&app.clock),
        // D135: a locked device key or a failed hardware clock (banners).
        "hardware": {
            "key_problem": crate::hwtrust::key_status().and_then(|k| k.problem),
            "rtc_problem": crate::hwtrust::rtc_state().and_then(|r| r.problem().map(String::from)),
        },
        "backup": crate::monitor::backup_status(&app),
        "me": me,
    })))
}

/// Statistics and a few minutes of history for the dashboard graphs (D78).
/// Asking keeps the sampler running for 90 s; nobody asking costs nothing.
pub(crate) async fn system_stats(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::DashboardView)?;
    Ok(Json(crate::stats::snapshot(&app)))
}

pub(crate) async fn ws_upgrade(
    State(app): St,
    h: HeaderMap,
    ConnectInfo(addr): Ip,
    Query(q): Query<crate::stream::StreamQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let display = q.display();
    // Through the tunnel (D174): only app sign-ins, and the audit entries say so.
    if crate::tunnel::tunnelled() {
        // The tunnel lets a cookie through only for a page opened there (D185).
        let page = cookie_token(&h).is_some();
        let link = if page { crate::stream::Link::TunnelPage } else { crate::stream::Link::Tunnel };
        return ws
            .max_message_size(64 * 1024)
            .on_upgrade(move |sock| crate::tunnel::as_tunnelled(crate::stream::handle_link(sock, app, addr, link, display)));
    }
    ws.max_message_size(64 * 1024).on_upgrade(move |sock| crate::stream::handle(sock, app, addr, display))
}

// ------------------------------------------------------------------ viewers

pub(crate) async fn viewers(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::UsersView)?;
    Ok(Json(json!(app.hub.viewers_json())))
}

/// The device of a viewer (D259). It is information about a person's device: the caller confirms
/// first, and the audit trail says who looked at whose. The entry has no part of the details.
pub(crate) async fn viewer_details(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<u64>) -> R {
    let a = need_elev(&app, &h, &m, Perm::UsersView)?;
    let v = app.hub.viewers_json().into_iter().find(|v| v["id"] == id).ok_or_else(ApiErr::not_found)?;
    let about = app.hub.about(id).ok_or_else(ApiErr::not_found)?;
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    audit(&app, &a.username, &ip_of(&addr), "viewer.details", &format!("#{id} of {} ({})", text("user"), text("device_name")), "ok");
    let mut j = serde_json::to_value(about)?;
    j["stream"] = app.hub.reports(id).into();
    j["user"] = text("user").into();
    j["device_name"] = text("device_name").into();
    Ok(Json(j))
}

pub(crate) async fn kick_viewer(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Path(id): Path<u64>) -> R {
    let a = need(&app, &h, &m, Perm::DevicesManage)?;
    // Whose viewer it is: never one of an account with more permissions (D60, D175).
    let v = app.hub.viewers_json().into_iter().find(|v| v["id"] == id).ok_or_else(ApiErr::not_found)?;
    let user = v["user"].as_str().unwrap_or("").to_string();
    if let Some(u) = app.db.user_by_name(&user)? {
        not_above(&app, &a, u.id).map_err(|e| refused(&app, &a, &ip_of(&addr), "viewer.kick", &u.username, e))?;
    }
    if !app.hub.kick(id) {
        return Err(ApiErr::not_found());
    }
    let what = format!("#{id} of {user} ({}, {})", v["device_name"].as_str().unwrap_or(""), v["ip"].as_str().unwrap_or(""));
    audit(&app, &a.username, &ip_of(&addr), "viewer.kick", &what, "ok");
    Ok(Json(json!({"ok": true})))
}
