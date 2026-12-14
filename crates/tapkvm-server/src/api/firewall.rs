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

/// Reading is for everyone who may read settings (gap G11); changing needs
/// security.manage and elevation.
pub(crate) async fn firewall_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::SettingsView).or_else(|_| need(&app, &h, &m, Perm::SecurityManage))?;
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
    // Each rule as typed, before anything else (item 16 F9: a note is refused, never rewritten).
    for r in &b.rules {
        crate::firewall::validate_rule(r).map_err(ApiErr::bad)?;
    }
    let diff = crate::firewall::rules_diff(&crate::firewall::custom_rules(&app), &b.rules);
    let what = format!(
        "{}, {} own rules{} (to be confirmed)",
        if b.enabled { "on" } else { "off" },
        b.rules.len(),
        if diff.is_empty() { String::new() } else { format!(": {diff}") }
    );
    let r = crate::firewall::apply_pending(&app, b.enabled, b.rules).await;
    audit(&app, &a.username, &ip_of(&addr), "firewall.change", &what, if r.is_ok() { "ok" } else { "failed" });
    if r.is_ok() {
        // Not confirmed in time: the helper puts the previous rules back. That
        // is a change too, so it goes into the audit trail (gap G21).
        let snapshot = crate::firewall::pending_snapshot();
        let app = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(crate::firewall::CONFIRM_SECS + 5)).await;
            if crate::firewall::expired_unconfirmed(&snapshot) {
                audit(&app, "system", "", "firewall.undone", "not confirmed in time: the previous rules are back", "ok");
            }
        });
    }
    r.map(Json).map_err(ApiErr::bad)
}

/// The browser reached us through the new rules: keep them. Whoever could
/// apply the change may confirm it: security.manage, or compliance.fix for the
/// Security checks page's *Turn on* (gap G24: otherwise it was always undone).
pub(crate) async fn firewall_confirm(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> R {
    let a = need(&app, &h, &m, Perm::SecurityManage).or_else(|_| need(&app, &h, &m, Perm::ComplianceFix))?;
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
