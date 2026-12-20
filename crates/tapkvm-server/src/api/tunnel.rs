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

pub(crate) async fn tunnel_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView).or_else(|_| need(&app, &h, &m, Perm::SecurityManage))?;
    let helper = netd(&app, NetdRequest::Tunnel { action: "status".into(), token: None }).await.map(|j| j.0).unwrap_or(Value::Null);
    Ok(Json(json!({
        "enabled": crate::tunnel::enabled(&app),
        "host": app.db.setting(KEY_HOST)?.unwrap_or_default(),
        "helper": helper,
    })))
}

#[derive(Deserialize)]
pub(crate) struct TunnelSet {
    enabled: bool,
    #[serde(default)]
    host: String,
    /// Needed to turn it on; never stored by the server.
    #[serde(default)]
    token: Option<String>,
}

pub(crate) async fn tunnel_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<TunnelSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let ip = ip_of(&addr);
    if !b.enabled {
        let r = netd(&app, NetdRequest::Tunnel { action: "off".into(), token: None }).await;
        app.db.set_setting(KEY_ENABLED, "0")?;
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
        return r;
    }
    let host = b.host.trim().to_ascii_lowercase();
    if tapkvm_reach::tunnel_url(&host).is_none() || host.contains("//") || host.contains('/') {
        return Err(ApiErr::bad("the hostname must look like kvm.example.com (the Published application's hostname in Cloudflare)"));
    }
    let token = b.token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let Some(token) = token else {
        return Err(ApiErr::bad("paste the tunnel's token from Cloudflare to turn remote access on"));
    };
    let r = netd(&app, NetdRequest::Tunnel { action: "on".into(), token: Some(Token(token.clone())) }).await;
    if r.is_ok() {
        app.db.set_setting(KEY_HOST, &host)?;
        app.db.set_setting(KEY_ENABLED, "1")?;
    }
    // A failure records why; the token never reaches the trail, even if a
    // message were to quote it.
    let why = match &r {
        Ok(_) => "ok".to_string(),
        Err(e) => e.1.replace(token.as_str(), "[token]"),
    };
    audit(&app, &a.username, &ip, "tunnel.on", &host, &why);
    r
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
