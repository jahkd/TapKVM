//! Remote access through Cloudflare (D159): the admin page's settings.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).
//! Turning it on needs the tunnel's hostname and token; the token goes to the root
//! helper (`netd_tunnel.rs`) and is never stored by the server, shown again or
//! written to the audit trail. Reading the state is for whoever may read settings;
//! changing it needs security.manage and elevation, as the firewall does.

use super::*;
use crate::netctl::{NetdRequest, Token};
use crate::tunnel::{KEY_ENABLED, KEY_HOST};
use sha2::{Digest, Sha256};
use std::sync::{Mutex, Weak};

pub(crate) async fn tunnel_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView).or_else(|_| need(&app, &h, &m, Perm::SecurityManage))?;
    let helper = netd(&app, NetdRequest::Tunnel { action: "status".into(), token: None }).await.map(|j| j.0).unwrap_or(Value::Null);
    // The "on" that runs now. The token is on the disk before the setting is on, and that is
    // no left-over token. After the helper's answer and before the setting: an "on" that ends
    // in between shows as on.
    let task = app.db.notice_running(TASK)?;
    Ok(Json(json!({
        "task": task,
        "enabled": crate::tunnel::enabled(&app),
        "host": app.db.setting(KEY_HOST)?.unwrap_or_default(),
        "helper": helper,
    })))
}

/// The key of the "on" task in the bell.
const TASK: &str = "tunnel";

/// The "on" request that runs now. In memory only, never in the database or a log.
struct Running {
    app: Weak<App>,
    task: i64,
    /// A SHA-256 of the hostname and the token.
    values: [u8; 32],
}
static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());

#[derive(Deserialize)]
pub(crate) struct TunnelSet {
    enabled: bool,
    #[serde(default)]
    host: String,
    /// Needed to turn it on; never stored by the server.
    #[serde(default)]
    token: Option<String>,
}

pub(crate) async fn tunnel_set(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Json(b): Json<TunnelSet>,
) -> R<(StatusCode, Json<Value>)> {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let ip = ip_of(&addr);
    if !b.enabled {
        let r = netd(&app, NetdRequest::Tunnel { action: "off".into(), token: None }).await;
        // Off only when the helper stopped the tunnel (D175): otherwise it still
        // runs, and the page must keep showing it as on.
        if r.is_ok() {
            app.db.set_setting(KEY_ENABLED, "0")?;
            app.sessions.end_remote_pages();
        }
        audit(
            &app,
            &a.username,
            &ip,
            "tunnel.off",
            "",
            match &r {
                Ok(_) => "ok",
                Err(e) => &e.1,
            },
        );
        return r.map(|j| (StatusCode::OK, j));
    }
    let host = b.host.trim().to_ascii_lowercase();
    if tapkvm_reach::tunnel_url(&host).is_none() || host.contains("//") || host.contains('/') {
        return Err(ApiErr::bad("the hostname must look like kvm.example.com (the Published application's hostname in Cloudflare)"));
    }
    let token = b.token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let Some(token) = token else {
        return Err(ApiErr::bad("paste the tunnel's token from Cloudflare to turn remote access on"));
    };
    // D161: cloudflared may download for minutes on a Pi Zero W, so this answers
    // at once with a task the bell follows; pressing again while it runs hands
    // back the same task. Another hostname or token is another request: refused, because
    // the running task would drop it without a word.
    let values: [u8; 32] = Sha256::digest(format!("{host}\n{token}")).into();
    let (app2, who) = (app.clone(), a.username.clone());
    let work = async move {
        let r = netd(&app2, NetdRequest::Tunnel { action: "on".into(), token: Some(Token(token.clone())) }).await;
        if r.is_ok() {
            let _ = app2.db.set_setting(KEY_HOST, &host);
            let _ = app2.db.set_setting(KEY_ENABLED, "1");
        }
        // A failure records why; the token never reaches the trail or the
        // bell, even if a message were to quote it.
        let r = r
            .map(|j| j["message"].as_str().unwrap_or("remote access is on").to_string())
            .map_err(|e| e.1.replace(token.as_str(), "[token]"));
        audit(&app2, &who, &ip, "tunnel.on", &host, r.as_ref().map(|_| "ok").unwrap_or_else(|e| e));
        r
    };
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let (id, new) =
        crate::bell::task(&app, &a.username, Perm::SecurityManage, TASK, "Remote access: turning on", "#settings/network", work)?;
    let mine = Arc::downgrade(&app);
    if new {
        running.retain(|r| r.app.strong_count() > 0 && !r.app.ptr_eq(&mine));
        running.push(Running { app: mine, task: id, values });
    } else if !running.iter().any(|r| r.app.ptr_eq(&mine) && r.task == id && r.values == values) {
        return Err(ApiErr(
            StatusCode::CONFLICT,
            "Remote access is being turned on with other values. Wait until it is done, then change them.".into(),
            None,
            None,
        ));
    }
    Ok((StatusCode::ACCEPTED, Json(json!({ "task": id }))))
}

/// Update cloudflared now (the same as the daily job).
pub(crate) async fn tunnel_update(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    netd_audited(
        &app,
        &a.username,
        &ip_of(&addr),
        "tunnel.update",
        "cloudflared",
        NetdRequest::Tunnel { action: "update".into(), token: None },
    )
    .await
}
