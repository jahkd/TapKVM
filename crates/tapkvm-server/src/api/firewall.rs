//! Firewall settings (D84): what is open, the owner's rules, on and off.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).
//!
//! A change is applied by the root helper at once but only **kept** when the
//! browser confirms it over the network within `CONFIRM_SECS`; otherwise the
//! helper puts the previous rules back (`firewall.rs` has that logic, shared
//! with the command line).

use super::*;
use crate::firewall::Rule;

pub(crate) async fn firewall_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SecurityManage)?;
    Ok(Json(crate::firewall::status_json(&app).await))
}

#[derive(Deserialize)]
pub(crate) struct FirewallSet {
    enabled: bool,
    #[serde(default)]
    rules: Vec<Rule>,
}

pub(crate) async fn firewall_set(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FirewallSet>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SecurityManage)?;
    let what = format!("{}, {} own rules (to be confirmed)", if b.enabled { "on" } else { "off" }, b.rules.len());
    let r = crate::firewall::apply_pending(&app, b.enabled, b.rules).await;
    audit(&app, &a.username, &ip_of(&addr), "firewall.change", &what, if r.is_ok() { "ok" } else { "failed" });
    r.map(Json).map_err(ApiErr::bad)
}

/// The browser reached us through the new rules: keep them.
pub(crate) async fn firewall_confirm(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage)?;
    let r = crate::firewall::confirm_pending(&app).await;
    let (target, outcome) = match &r {
        Ok(Some(true)) => ("on", "ok"),
        Ok(Some(false)) => ("off", "ok"),
        Ok(None) => return Ok(Json(json!({ "confirmed": false, "note": "nothing was waiting" }))),
        Err(_) => ("", "undone"),
    };
    audit(&app, &a.username, &ip_of(&addr), "firewall.confirm", target, outcome);
    r.map(|e| Json(json!({ "confirmed": true, "enabled": e }))).map_err(ApiErr::bad)
}
