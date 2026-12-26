//! The Security checks page (D52, D53): gathering facts, running fixes.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

// ---------------------------------------------------- compliance (D53)

/// Facts for [`crate::compliance::evaluate`]: database and settings here, the
/// rest from the root helper (missing helper = those checks show "unknown").
pub(crate) async fn compliance_facts(app: &App) -> crate::compliance::Facts {
    let web_users = app
        .db
        .list_users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled)
        .map(|u| {
            let web = app.db.user_perms(u.id).map(|p| crate::perm::web_access(&p)).unwrap_or(false);
            (u.username, web, u.totp_enabled)
        })
        .collect();
    let ha = crate::ha::HaSettings::load(app);
    let times = crate::sessions_cfg::SessionTimes::load(app);
    let backup = crate::monitor::backup_status(app);
    let now = unix_now();
    let health = crate::health::last(app);
    let security_admins = app
        .db
        .list_users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled)
        .filter(|u| {
            app.db.user_perms(u.id).is_ok_and(|p| {
                // Gap G16: system, terminal, file writing and SSH keys are root on the device too.
                [Perm::SecurityManage, Perm::UsersManage, Perm::SystemManage, Perm::TerminalUse, Perm::FilesWrite, Perm::SshManage]
                    .iter()
                    .any(|x| p.contains(x))
            })
        })
        .map(|u| u.username)
        .collect();
    let control_no_mfa = app
        .db
        .list_users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled && !u.totp_enabled)
        .filter(|u| app.db.user_perms(u.id).is_ok_and(|p| p.contains(&Perm::KvmControl) && !crate::perm::web_access(&p)))
        .map(|u| u.username)
        .collect();
    let mfa_blocked = app
        .db
        .list_users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled && app.db.user_perms(u.id).is_ok_and(|p| super::mfa_blocked(app, u.id, &p)))
        .map(|u| u.username)
        .collect();
    let remote_admins = app
        .db
        .list_users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled && app.db.user_perms(u.id).is_ok_and(|p| crate::perm::remote_admin(&p)))
        .map(|u| u.username)
        .collect();
    let control_on = crate::kvm::KvmSettings::load(app).enabled;
    let mut root = None;
    let mut hotspot_default = None;
    let mut backup_recovery = None;
    let (mut wifi_present, mut hotspot_unavailable) = (None, None);
    if app.netd.enabled()
        && let Ok(r) = app.netd.request(&NetdRequest::ComplianceProbe).await
        && r.ok
    {
        hotspot_default = r.data["hotspot_default_password"].as_bool();
        backup_recovery = r.data["backup_recovery"].as_bool();
        wifi_present = r.data["wifi_present"].as_bool();
        hotspot_unavailable = r.data["hotspot_unavailable"].as_str().map(String::from);
        root = Some(r.data);
    }
    crate::compliance::Facts {
        web_users,
        audit_ok: app.db.audit_verify().ok().map(|c| c.ok),
        clock_synced: app.clock.kernel_synced(),
        custom_tls: crate::tls::is_custom(&app.cfg.server.data_dir),
        dev_build: DEV_BUILD,
        rtsp_enabled: ha.rtsp_enabled,
        rtsp_public: ha.rtsp_allow_public,
        plain_lan: crate::plain::enabled(app),
        self_update: Some((crate::auto_update::on(app), !github_repo(app).is_empty())),
        backup_schedule: app.db.setting("backup.schedule").ok().flatten(),
        alert_channels: crate::alerts::AlertCfg::load(app).channels().len(),
        journal_on_sd: crate::storage::StorageSettings::load(app).journal_on_sd,
        hotspot_default_password: hotspot_default,
        backup_recovery,
        wifi_present,
        hotspot_unavailable,
        control_no_mfa,
        control_on,
        require_totp: app.setting_bool("auth.require_totp", false),
        mfa_blocked,
        remote_admins,
        password_min: crate::auth::password_min(&app.db),
        hardware: Some(crate::hwtrust::json()),
        lynis_accepted: lynis_accepted(app).keys().cloned().collect(),
        console_enabled: crate::console::Cfg::load(app).enabled,
        media_enabled: crate::kvm::KvmSettings::load(app).media,
        media_inserted: crate::kvm::media::status(&std::path::Path::new(crate::netd_kvm::GADGET_ROOT).join(crate::netd_kvm::GADGET))
            .1
            .map(|i| i.name),
        terminal_user: crate::terminal::enabled(app).then(|| crate::terminal::users(app).join(" ")),
        mqtt_enabled: ha.mqtt_enabled,
        mqtt_control_host: (ha.mqtt_enabled && ha.allow_control).then(|| ha.mqtt_host.clone()),
        os: Some(match crate::distro::current() {
            Some(o) => (o.id.clone(), o.supported, o.missing.clone()),
            None => ("unknown".into(), false, "No OS profile in distros/ matches this system. To add one, see distros/README.md.".into()),
        }),
        other_firewall: other_firewall(app).await,
        plain_shares: crate::api::shares_list(app).into_iter().filter(|s| !s.encrypted()).map(|s| s.name).collect(),
        remote_access: crate::tunnel::enabled(app),
        remote_page: crate::tunnel::admin_page(app),
        syslog_remote: app.db.setting("syslog.target").ok().flatten().is_some_and(|t| !t.trim().is_empty()),
        session: Some((times.max_hours, times.idle_minutes, times.elevated_minutes)),
        app_token_days: Some(times.app_token_days),
        backup_age_days: backup["last"].as_i64().map(|t| ((now - t).max(0) / 86_400) as u64),
        backup_period_days: match backup["schedule"].as_str() {
            Some("daily") => Some(1),
            Some("weekly") => Some(7),
            _ => None,
        },
        backup_error: backup["last_error"].as_str().map(str::to_string),
        flush_error: app.storage.lock().unwrap().last_error.clone(),
        health_worst: health.as_ref().and_then(|v| v["worst"].as_str().map(String::from)),
        health_age_secs: health.as_ref().and_then(|v| Some(now - v["checked"].as_i64()?)),
        security_admins,
        init_password: crate::auth::init_password_unchanged(&app.db),
        root,
    }
}

pub(crate) async fn compliance_get(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::ComplianceView)?;
    let facts = compliance_facts(&app).await;
    record_fix_results(&app, facts.root.as_ref());
    let checks = crate::compliance::evaluate(&facts);
    Ok(Json(json!({
        "summary": crate::compliance::summary(&checks),
        "checks": checks,
        "note": "These checks support SOC 2 controls. They are evidence for an audit, not a certification.",
    })))
}

/// Audit how background fixes ended, once each (the helper keeps the last
/// result per fix; `compliance.fix_results_seen` is the newest one audited).
pub(crate) fn record_fix_results(app: &App, root: Option<&Value>) {
    let Some(r) = root.and_then(|r| r["fix_results"].as_object()) else { return };
    let seen = app.setting_u32("compliance.fix_results_seen", 0) as u64;
    let mut newest = seen;
    for (id, v) in r {
        let at = v["at"].as_u64().unwrap_or(0);
        if at > seen {
            let ok = v["ok"].as_bool() == Some(true);
            let what = if ok { id.clone() } else { format!("{id}: {}", v["error"].as_str().unwrap_or("")) };
            let _ = app.db.audit("system", "", "compliance.fix.result", &what, if ok { "ok" } else { "failed" });
            newest = newest.max(at);
        }
    }
    if newest > seen {
        let _ = app.db.set_setting_quiet("compliance.fix_results_seen", &newest.to_string());
    }
}

#[derive(Deserialize)]
pub(crate) struct FixReq {
    id: String,
}

pub(crate) async fn compliance_fix(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<FixReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::ComplianceFix)?;
    if !crate::compliance::FIXES.contains(&b.id.as_str()) {
        return Err(ApiErr::bad("unknown fix"));
    }
    let res: Result<Value, ApiErr> = match b.id.as_str() {
        "ssh_password_off" => netd(&app, NetdRequest::SetSshSettings { password_auth: Some(false), root_login: None }).await.map(|j| j.0),
        "ssh_root_keys_only" => {
            netd(&app, NetdRequest::SetSshSettings { password_auth: None, root_login: Some("prohibit-password".into()) }).await.map(|j| j.0)
        }
        "rtsp_local_only" => setting_fix(&app, &[("ha.rtsp_allow_public", "0")]).await,
        "plain_off" => setting_fix(&app, &[(crate::plain::KEY_ENABLED, "0")]).await,
        "clock_sync" => crate::timefix::push_ntp(&app, true).await.map_err(|e| ApiErr::bad(&e)),
        "journal_on_sd" => {
            let mut s = crate::storage::StorageSettings::load(&app);
            s.journal_on_sd = true;
            match netd(&app, NetdRequest::SetJournal { on_sd: true, sync_minutes: s.journal_sync_minutes, max_mb: s.journal_max_mb }).await
            {
                // A fixed choice now, not the hardware's recommendation (D93).
                Ok(_) => s.save(&app).and_then(|_| app.db.set_setting("storage.auto", "0")).map(|_| json!({})).map_err(ApiErr::from),
                Err(e) => Err(e),
            }
        }
        // D84: on, with the rules as they are; the page confirms it like any firewall change.
        // Only the blocked ports: another one may be limited to one network on purpose.
        "other_firewall_open" => match blocked_ports(&app).await {
            Ok((_, ports)) if ports.is_empty() => Ok(json!({ "message": "No TapKVM port is blocked now. Nothing was changed." })),
            Ok((_, ports)) => netd(&app, NetdRequest::FirewallOthersOpen { ports }).await.map(|j| j.0),
            Err(e) => Err(e),
        },
        "firewall_on" => crate::firewall::apply_pending(&app, true, crate::firewall::custom_rules(&app)).await.map_err(ApiErr::bad),
        "require_totp_on" => setting_fix(&app, &[("auth.require_totp", "1")]).await,
        "password_min_raise" => setting_fix(&app, &[("auth.password_min_length", "12")]).await,
        "ha_control_off" => setting_fix(&app, &[("ha.allow_control", "0")]).await,
        "terminal_off" => setting_fix(&app, &[("terminal.enabled", "0")]).await,
        "admin_page_off" => super::admin_page::turn_off(&app).map(|_| json!({})).map_err(ApiErr::from),
        "console_off" => setting_fix(&app, &[("console.enabled", "0")]).await,
        "media_off" => {
            // Eject first (best effort), then rebuild the USB device without the drive.
            let _ = crate::kvm::media_set(&app, None, false, true).await;
            match app.db.set_setting("kvm.media", "0") {
                Ok(()) => crate::kvm::apply_gadget(&app).await.map(|_| json!({})).or_else(|_| Ok(json!({}))),
                Err(e) => Err(ApiErr::from(e)),
            }
        }
        "session_defaults" => {
            // A limit that is stricter than the default stays.
            let (d, now) = (crate::sessions_cfg::SessionTimes::defaults(&app), crate::sessions_cfg::SessionTimes::load(&app));
            let d = crate::sessions_cfg::SessionTimes {
                max_hours: d.max_hours.min(now.max_hours),
                idle_minutes: d.idle_minutes.min(now.idle_minutes),
                elevated_minutes: d.elevated_minutes.min(now.elevated_minutes),
                app_token_days: d.app_token_days.min(now.app_token_days),
            };
            match d.save(&app) {
                Ok(()) => {
                    d.apply(&app);
                    Ok(json!({}))
                }
                Err(e) => Err(ApiErr::bad(e.to_string())),
            }
        }
        // G18: a random password, returned once for the page to show; never audited or logged.
        // Not while the hotspot runs: it restarts before the reply, so a page on it never gets the password.
        "hotspot_password_new" => match netd(&app, NetdRequest::Status).await {
            Err(e) => Err(e),
            Ok(s) if s.0["mode"] == "hotspot" => Err(ApiErr::bad(
                "the setup hotspot is running, and a new password disconnects its devices. Choose the password yourself under Settings → Network → Setup hotspot",
            )),
            Ok(_) => {
                let pw = crate::ha::new_password();
                netd(&app, NetdRequest::SetHotspot { password: Some(pw.clone()), ssid: None, reset_ssid: false }).await.map(|_| {
                    json!({ "secret": pw, "message": "New setup hotspot password. It is shown only now: write it down. The first-run file's copy of the old one no longer works." })
                })
            }
        },
        "db_save_now" => {
            crate::api::logs::flush_events(&app);
            let r = app.db.flush();
            app.storage.lock().unwrap().record(r.as_ref().map_err(|e| e.to_string()));
            r.map(|r| json!(r)).map_err(|e| ApiErr::bad(format!("still cannot save: {e}")))
        }
        "first_run_file_remove" => {
            // Only once the password in that file is no longer the one in use.
            if matches!(crate::auth::init_password_unchanged(&app.db), Some((_, false))) {
                netd(&app, NetdRequest::ComplianceFix { id: "first_run_file_remove".into() }).await.map(|j| j.0)
            } else {
                Err(ApiErr::bad("change the first admin password first: this file may be its only copy"))
            }
        }
        other => netd(&app, NetdRequest::ComplianceFix { id: other.into() }).await.map(|j| j.0),
    };
    // Slow fixes run in the background: "started" here, the outcome is
    // audited when it is known (record_fix_results).
    let outcome = match &res {
        Ok(v) if v["started"] == json!(true) => "started",
        Ok(_) => "ok",
        Err(_) => "failed",
    };
    audit(&app, &a.username, &ip_of(&addr), "compliance.fix", &b.id, outcome);
    // D102: remember applied hardening so the daily job keeps it in place.
    if outcome != "failed" && crate::compliance::HARDENING.contains(&b.id.as_str()) {
        let mut l = crate::jobs::hardening_applied(&app);
        if !l.contains(&b.id) {
            l.push(b.id.clone());
            let _ = app.db.set_setting("hardening.applied", &serde_json::to_string(&l).unwrap_or_default());
        }
    }
    res.map(Json)
}

#[derive(Deserialize)]
pub(crate) struct SudoReq {
    name: String,
    nopasswd: bool,
}

/// Passwordless sudo on/off for a Linux account (Clients & users → Linux users).
pub(crate) async fn linux_user_sudo(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<SudoReq>) -> R {
    let a = need_elev(&app, &h, &m, Perm::SshManage)?;
    let t = format!("{} nopasswd={}", b.name, b.nopasswd);
    netd_audited(&app, &a.username, &ip_of(&addr), "linux.user.sudo", &t, NetdRequest::SetSudoNopasswd { name: b.name, on: b.nopasswd })
        .await
}

// ------------------------------------------------- Lynis results (D99)

/// Findings an administrator accepted as a known risk: `{TEST-ID: {note, by, at}}`.
fn lynis_accepted(app: &App) -> serde_json::Map<String, Value> {
    app.db.setting("lynis.accepted").ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// How long an accepted risk's reason may be, in characters (pure.js `LYNIS_NOTE`).
pub(crate) const LYNIS_NOTE_LEN: (usize, usize) = (5, 300);

#[derive(Deserialize)]
pub(crate) struct LynisAccept {
    id: String,
    /// Why the risk is accepted (required when accepting).
    #[serde(default)]
    note: String,
    accept: bool,
}

/// Mark a finding as an accepted risk, with the reason, or withdraw that.
/// Both are recorded in the audit trail (who, when, why).
pub(crate) async fn lynis_accept(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip, Json(b): Json<LynisAccept>) -> R {
    let a = need_elev(&app, &h, &m, Perm::ComplianceFix)?;
    let id = b.id.trim();
    if !(3..=24).contains(&id.len()) || !id.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-') {
        return Err(ApiErr::bad("not a Lynis test ID"));
    }
    // One line, counted in characters, the same rule as the page (pure.js lynisNote).
    let note = b.note.replace(['\n', '\r', '\t'], " ");
    let note = note.trim();
    let mut acc = lynis_accepted(&app);
    if b.accept {
        let n = note.chars().count();
        if n < LYNIS_NOTE_LEN.0 || n > LYNIS_NOTE_LEN.1 || note.chars().any(|c| c.is_control()) {
            return Err(ApiErr::bad("say why this risk is accepted (5–300 characters)"));
        }
        acc.insert(id.into(), json!({ "note": note, "by": a.username, "at": crate::db::unix_now() }));
        audit(&app, &a.username, &ip_of(&addr), "lynis.accept", &format!("{id}: {note}"), "ok");
    } else {
        acc.remove(id);
        audit(&app, &a.username, &ip_of(&addr), "lynis.unaccept", id, "ok");
    }
    app.db.set_setting("lynis.accepted", &Value::Object(acc).to_string())?;
    Ok(Json(json!({ "ok": true })))
}

/// firewalld or ufw, and the TapKVM ports it blocks (G10). `None` without one or
/// without the root helper.
async fn other_firewall(app: &crate::app::App) -> Option<(String, Vec<String>)> {
    let (mgr, blocked) = blocked_ports(app).await.ok()?;
    Some((mgr?, blocked.iter().map(|(p, proto)| format!("{p}/{proto}")).collect()))
}

/// The other firewall manager, if one runs, and the TapKVM ports it blocks.
async fn blocked_ports(app: &crate::app::App) -> Result<(Option<String>, Vec<(u16, String)>), ApiErr> {
    let r = netd(app, NetdRequest::FirewallOthers { ports: crate::firewall::served_ports(app) }).await?.0;
    let port = |b: &Value| Some((u16::try_from(b["port"].as_u64()?).ok()?, b["proto"].as_str().unwrap_or("tcp").to_string()));
    let blocked = r["blocked"].as_array().map(|a| a.iter().filter_map(port).collect()).unwrap_or_default();
    Ok((r["manager"].as_str().map(String::from), blocked))
}

/// A Fix that only changes settings: stored and applied exactly as the
/// command line and the pages do (G27).
async fn setting_fix(app: &crate::app::App, pairs: &[(&str, &str)]) -> Result<Value, ApiErr> {
    crate::settings_apply::set_and_apply(app, pairs).await.map(|_| json!({})).map_err(|e| ApiErr::bad(e.to_string()))
}
