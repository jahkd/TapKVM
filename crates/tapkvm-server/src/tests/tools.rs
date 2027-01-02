//! fail2ban, needrestart, apt-listbugs and libpam-tmpdir (D119) through the
//! API, against a fake root helper: permissions, elevation, audit, the
//! hardening bookkeeping and the values refused before root is asked.

use super::*;
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;

async fn admin(app: &Arc<App>, elevated: bool) -> Http {
    let mut h = Http::new(app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    if elevated {
        assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    }
    h
}

fn audited(app: &App, action: &str, target: &str) -> bool {
    app.db.audit_list(200, None, "").unwrap().iter().any(|r| r.action == action && r.target.starts_with(target))
}

/// A Debian-like root helper with fail2ban and needrestart installed.
fn netd(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match r["cmd"].as_str() {
        Some("tools_status") => NetdResponse::ok(json!({
            "pm": "apt", "mem_mb": 427,
            "tools": {
                "fail2ban": { "supported": true, "installed": true, "active": true },
                "needrestart": { "supported": true, "installed": true, "mode": "l" },
                "apt-listbugs": { "supported": true, "installed": false },
                "libpam-tmpdir": { "supported": true, "installed": false },
            },
            "needrestart_last": { "services": [{ "name": "ssh.service", "protected": false }], "kernel": { "reboot": false } },
        })),
        Some("fail2ban_status") => NetdResponse::ok(
            json!({ "installed": true, "active": true, "jails": [{ "name": "sshd", "banned_now": 1, "banned": ["203.0.113.7"] }], "limits": { "maxretry": 5, "findtime_min": 10, "bantime_min": 60, "ignoreip": [] } }),
        ),
        Some("fail2ban_unban") => NetdResponse::ok(json!({ "unbanned": r["ip"] })),
        Some("fail2ban_settings") => NetdResponse::ok(json!({ "limits": r["limits"] })),
        Some("needrestart_status") => NetdResponse::ok(json!({ "installed": true, "services": [], "kernel": { "reboot": false } })),
        // The real helper refuses TapKVM and the network stack (netd_tools::protected_service).
        Some("needrestart_restart") if r["service"].as_str().is_some_and(crate::netd_tools::protected_service) => {
            NetdResponse::err("is not restarted from here")
        }
        Some("needrestart_restart") => NetdResponse::ok(json!({ "restarted": r["service"] })),
        Some("needrestart_mode") => NetdResponse::ok(json!({ "mode": r["mode"] })),
        Some("tool_remove") => NetdResponse::ok(json!({ "removed": r["tool"] })),
        Some("listbugs_check") => NetdResponse::ok(json!({ "started": true })),
        Some("listbugs_result") => NetdResponse::ok(json!({ "last": null, "running": true })),
        Some("compliance_fix") => NetdResponse::ok(json!({ "started": true })),
        _ => NetdResponse::ok(json!({})),
    })
}

#[tokio::test]
async fn status_is_readable_without_elevation_and_reports_the_hardening_list() {
    let n = netd("tools-status");
    let (app, _rx, dir) = test_app_netd("tools-status", &n);
    let a = admin(&app, false).await;
    let r = a.get("/api/tools").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(r.json["tools"]["fail2ban"]["installed"], true);
    assert!(r.json["applied"].is_array(), "the page knows what the daily job keeps");
    let f = a.get("/api/fail2ban").await;
    assert_eq!(f.json["jails"][0]["banned"][0], "203.0.113.7");
    assert!(f.json["your_ip"].is_string(), "for \"Add my address\"");
    assert_eq!(a.get("/api/needrestart").await.json["installed"], true);
    assert_eq!(a.get("/api/listbugs").await.json["running"], true);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn installing_through_the_fix_is_kept_and_removing_forgets_it() {
    let n = netd("tools-remove");
    let (app, _rx, dir) = test_app_netd("tools-remove", &n);
    let a = admin(&app, true).await;
    // Install = the Security checks Fix; the daily hardening job keeps it.
    assert_eq!(a.post("/api/compliance/fix", json!({ "id": "needrestart_on" })).await.status, S::OK);
    assert!(crate::jobs::hardening_applied(&app).contains(&"needrestart_on".to_string()));
    // Remove = the helper removes it, and the job must not put it back.
    let r = a.post("/api/tools/remove", json!({ "tool": "needrestart" })).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(n.sent("tool_remove")[0]["tool"], "needrestart");
    assert!(!crate::jobs::hardening_applied(&app).contains(&"needrestart_on".to_string()), "no reinstall by the daily job");
    assert!(audited(&app, "tools.remove", "needrestart"));
    assert_eq!(a.post("/api/tools/remove", json!({ "tool": "nmap" })).await.status, S::BAD_REQUEST, "only the four tools");
    assert!(n.sent("tool_remove").len() == 1, "an unknown tool never reaches root");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn changes_need_elevation_and_the_right_permission() {
    let n = netd("tools-perm");
    let (app, _rx, dir) = test_app_netd("tools-perm", &n);
    let a = admin(&app, false).await;
    for (path, body) in [
        ("/api/tools/remove", json!({ "tool": "fail2ban" })),
        ("/api/fail2ban/unban", json!({ "jail": "sshd", "ip": "203.0.113.7" })),
        ("/api/fail2ban/settings", json!({ "maxretry": 5, "findtime_min": 10, "bantime_min": 60, "ignoreip": [] })),
        ("/api/needrestart/restart", json!({ "service": "ssh.service" })),
        ("/api/needrestart/mode", json!({ "mode": "a" })),
    ] {
        assert_eq!(a.post(path, body).await.json["code"], "elevation_required", "{path}");
    }
    assert!(n.sent("tool_remove").is_empty() && n.sent("fail2ban_unban").is_empty());
    // An auditor may look at the bans but change nothing.
    let e = admin(&app, true).await;
    super::perms::user_in(&app, &e, "aud", &[crate::perm::AUDITOR.id]).await;
    let mut v = Http::new(&app);
    assert_eq!(v.login_web("aud", "user-password-1", None).await.status, S::OK);
    assert_eq!(v.get("/api/fail2ban").await.status, S::OK, "may see the bans");
    assert_eq!(v.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
    assert_eq!(v.post("/api/fail2ban/unban", json!({ "jail": "sshd", "ip": "203.0.113.7" })).await.status, S::FORBIDDEN);
    assert_eq!(v.post("/api/needrestart/restart", json!({ "service": "ssh.service" })).await.status, S::FORBIDDEN);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn fail2ban_limits_that_would_lock_out_or_misbehave_are_refused_before_root() {
    let n = netd("tools-f2b");
    let (app, _rx, dir) = test_app_netd("tools-f2b", &n);
    let a = admin(&app, true).await;
    for bad in [
        json!({ "maxretry": 1, "findtime_min": 10, "bantime_min": 60, "ignoreip": [] }),
        json!({ "maxretry": 5, "findtime_min": 10, "bantime_min": 0, "ignoreip": [] }),
        json!({ "maxretry": 5, "findtime_min": 10, "bantime_min": 60, "ignoreip": ["example.com"] }),
        json!({ "maxretry": 5, "findtime_min": 10, "bantime_min": 60, "ignoreip": ["1.2.3.4; rm -rf /"] }),
    ] {
        assert_eq!(a.post("/api/fail2ban/settings", bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    assert!(n.sent("fail2ban_settings").is_empty(), "nothing invalid reaches root");
    let ok = json!({ "maxretry": 3, "findtime_min": 30, "bantime_min": 1440, "ignoreip": ["192.168.1.0/24"] });
    assert_eq!(a.post("/api/fail2ban/settings", ok).await.status, S::OK);
    assert_eq!(n.sent("fail2ban_settings")[0]["limits"]["maxretry"], 3);
    assert!(audited(&app, "fail2ban.settings", "3 tries in 30 min"));
    assert_eq!(a.post("/api/fail2ban/unban", json!({ "jail": "sshd", "ip": "203.0.113.7" })).await.status, S::OK);
    assert!(audited(&app, "fail2ban.unban", "203.0.113.7 in sshd"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn needrestart_restarts_are_audited_and_tapkvm_itself_is_refused() {
    let n = netd("tools-nr");
    let (app, _rx, dir) = test_app_netd("tools-nr", &n);
    let a = admin(&app, true).await;
    assert_eq!(a.post("/api/needrestart/restart", json!({ "service": "ssh.service" })).await.status, S::OK);
    assert!(audited(&app, "needrestart.restart", "ssh.service"));
    let r = a.post("/api/needrestart/restart", json!({ "service": "tapkvm-server.service" })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{}", r.json);
    assert!(
        app.db.audit_list(200, None, "").unwrap().iter().any(|e| e.action == "needrestart.restart" && e.result != "ok"),
        "the refusal is audited too"
    );
    assert_eq!(a.post("/api/needrestart/mode", json!({ "mode": "a" })).await.status, S::OK);
    assert!(audited(&app, "needrestart.mode", "a"));
    // The bug check only reads, so it needs no elevation, but it is audited.
    let r = a.post("/api/listbugs", json!({})).await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert!(audited(&app, "listbugs.check", "pending updates"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_new_security_checks_offer_fixes_and_skip_tools_this_os_lacks() {
    use crate::compliance::{FIXES, HARDENING};
    for id in ["needrestart_on", "listbugs_on", "pam_tmpdir_on"] {
        assert!(HARDENING.contains(&id) && FIXES.contains(&id), "{id}");
    }
    assert!(FIXES.contains(&"needrestart_restart"));
    // Every tool's installer is a hardening item, and vice versa for these four.
    for t in crate::netd_tools::TOOLS {
        assert!(HARDENING.contains(&crate::netd_tools::hardening_id(t).unwrap()), "{t}");
    }
}

/// D121: the installer's `admin tools enable` schedules what this OS supports
/// and skips the rest; `--once` never re-offers.
#[test]
fn the_installer_schedules_only_what_the_system_supports() {
    use crate::control::plan_tools;
    let debian = json!({ "tools": {
        "fail2ban": { "supported": true }, "needrestart": { "supported": true },
        "apt-listbugs": { "supported": true }, "libpam-tmpdir": { "supported": true } } });
    let (on, off) = plan_tools(&debian, &[]);
    assert_eq!(on.len(), 4);
    assert!(off.is_empty());
    let arch = json!({ "tools": {
        "fail2ban": { "supported": true }, "needrestart": { "supported": false },
        "apt-listbugs": { "supported": false }, "libpam-tmpdir": { "supported": false } } });
    let (on, off) = plan_tools(&arch, &[]);
    assert_eq!(on, ["fail2ban"]);
    assert_eq!(off.len(), 3);
    let (on, off) = plan_tools(&arch, &["needrestart".to_string()]);
    assert!(on.is_empty(), "a named tool the OS lacks is reported, not forced");
    assert_eq!(off, ["needrestart"]);
}

#[tokio::test]
async fn admin_tools_enable_marks_them_kept_once_and_is_audited() {
    use crate::control::{Ctl, execute};
    let n = netd("tools-cli");
    let (app, _rx, dir) = test_app_netd("tools-cli", &n);
    let r = execute(&app.db, Some(&app), Ctl::Tools { enable: None, once: false }).await.unwrap();
    assert_eq!(r["tools"]["fail2ban"]["installed"], true);
    assert!(r["enabled"].is_null(), "status changes nothing");
    assert!(crate::jobs::hardening_applied(&app).is_empty());
    let r = execute(&app.db, Some(&app), Ctl::Tools { enable: Some(vec![]), once: true }).await.unwrap();
    assert_eq!(r["enabled"].as_array().unwrap().len(), 4, "{r}");
    for id in ["fail2ban_on", "needrestart_on", "listbugs_on", "pam_tmpdir_on"] {
        assert!(crate::jobs::hardening_applied(&app).contains(&id.to_string()), "{id} is kept by the daily job");
    }
    // D271: on a new device, the two protections that stop no function are on from the start.
    for id in crate::netd_hardening::NEW_DEVICE {
        assert!(crate::jobs::hardening_applied(&app).contains(&id.to_string()), "{id}");
        assert!(crate::compliance::HARDENING.contains(&id), "{id} has a Fix, and the daily job knows it");
    }
    for id in ["ssh_harden", "login_banner", "umask_strict", "auditd_on"] {
        assert!(!crate::jobs::hardening_applied(&app).contains(&id.to_string()), "{id} stays the choice of an admin");
    }
    let last = format!("job.{}.last", crate::jobs::find("hardening").unwrap().id);
    assert_eq!(app.db.setting(&last).unwrap().as_deref(), Some("0"), "the job is due now");
    assert!(audited(&app, "tools.enable", "fail2ban needrestart"));
    let rows = app.db.audit_list(200, None, "tools.enable").unwrap();
    assert!(rows.iter().any(|r| crate::netd_hardening::NEW_DEVICE.iter().all(|id| r.target.contains(id))), "the trail names them too");
    // An admin removes one; a later installer run (--once) must not bring it back.
    app.db.set_setting("hardening.applied", "[]").unwrap();
    let r = execute(&app.db, Some(&app), Ctl::Tools { enable: Some(vec![]), once: true }).await.unwrap();
    assert!(r["skipped"].is_string(), "{r}");
    assert!(crate::jobs::hardening_applied(&app).is_empty());
    assert!(execute(&app.db, Some(&app), Ctl::Tools { enable: Some(vec!["nmap".into()]), once: false }).await.is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_lynis_lock_whose_scan_is_gone_is_stale() {
    use crate::netd_compliance::lynis_lock_stale;
    assert!(lynis_lock_stale("4711\n", None), "no such process");
    assert!(lynis_lock_stale("4711", Some("/usr/lib/systemd/systemd --user")), "the number was reused");
    assert!(lynis_lock_stale("", None) && lynis_lock_stale("abc", Some("lynis")), "not a number");
    assert!(!lynis_lock_stale("4711", Some("/bin/sh ./lynis audit system --quick")), "a scan is really running");
}

fn audit_rows(app: &crate::app::App) -> Vec<crate::db::AuditRow> {
    app.db.audit_list(500, None, "").unwrap()
}

/// D122: the hardware inventory is for everyone who may see the dashboard,
/// but hardware addresses and serial numbers only for people who manage the
/// network or the system.
#[tokio::test]
async fn hardware_inventory_hides_identifiers_from_people_who_only_look() {
    let (app, _rx) = test_app();
    let a = admin(&app, true).await;
    let r = a.get("/api/system/hardware").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    for k in ["system", "firmware", "cpu_clock", "interfaces", "bluetooth", "disks", "pci", "usb", "sensors"] {
        assert!(!r.json[k].is_null(), "{k}");
    }
    assert_eq!(r.json["ids_shown"], true, "an administrator sees addresses and serial numbers");
    super::perms::user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    let mut o = Http::new(&app);
    assert_eq!(o.login_web("op", "user-password-1", None).await.status, S::OK);
    let r = o.get("/api/system/hardware").await;
    assert_eq!(r.status, S::OK);
    assert_eq!(r.json["ids_shown"], false);
    assert!(r.json["firmware"]["serial"].is_null());
    for i in r.json["interfaces"].as_array().unwrap() {
        assert!(i["mac"].is_null(), "{i}");
    }
    for d in r.json["disks"].as_array().unwrap() {
        assert!(d["serial"].is_null(), "{d}");
    }
    assert_eq!(Http::new(&app).get("/api/system/hardware").await.status, S::UNAUTHORIZED, "not without signing in");
    for k in ["capture", "sound", "power", "memory_modules"] {
        assert!(r.json[k].is_array(), "{k}");
    }
    // Taking the list away as a file is audited, and says whether identifiers were in it.
    assert_eq!(o.get("/api/system/hardware/download").await.status, S::OK);
    assert_eq!(a.get("/api/system/hardware/download").await.status, S::OK);
    let got: Vec<(String, String)> =
        audit_rows(&app).into_iter().filter(|r| r.action == "hardware.download").map(|r| (r.actor, r.target)).collect();
    assert!(got.contains(&("op".into(), "without identifiers".into())), "{got:?}");
    assert!(got.iter().any(|(who, t)| who != "op" && t == "with identifiers"), "{got:?}");
    assert_eq!(Http::new(&app).get("/api/system/hardware/download").await.status, S::UNAUTHORIZED);
}

/// D122: the watch job records what is there the first time, reports no
/// change after that, and audits a part that went or appeared.
#[tokio::test]
async fn hardware_watch_audits_what_appeared_and_what_went() {
    let (app, _rx) = test_app();
    let first = crate::hwinfo::watch(&app).await.unwrap();
    assert!(first.starts_with("recorded "), "{first}");
    assert!(
        crate::hwinfo::watch(&app).await.unwrap().starts_with("no change"),
        "nothing is audited the first time or when nothing changed"
    );
    assert!(audit_rows(&app).iter().all(|r| !r.action.starts_with("hardware.")));
    // A disk that was there last time and a part list without it.
    let mut known: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&app.db.setting("job.hardware.data").unwrap().unwrap()).unwrap();
    known.insert("disk|sdz|Test|S1|1000".into(), "disk sdz (USB drive, Test, 0.0 GB)".into());
    app.db.set_setting_quiet("job.hardware.data", &serde_json::to_string(&known).unwrap()).unwrap();
    assert_eq!(crate::hwinfo::watch(&app).await.unwrap(), "0 appeared, 1 gone");
    let rows = audit_rows(&app);
    assert!(
        rows.iter().any(|r| r.action == "hardware.removed" && r.target == "disk sdz (USB drive, Test, 0.0 GB)" && r.actor == "system"),
        "audited"
    );
    assert!(crate::hwinfo::watch(&app).await.unwrap().starts_with("no change"), "reported once");
    assert!(crate::jobs::find("hardware").is_some());
}

/// D122: what only root can read comes from the root helper and is merged in;
/// a module's size is for everyone, its serial number is not; a helper that
/// answers nothing (an older one, a board without SMBIOS) changes nothing.
#[tokio::test]
async fn hardware_inventory_takes_memory_modules_from_the_root_helper() {
    let n = FakeNetd::start("hw-root", |r| match r["cmd"].as_str() {
        Some("hardware_root") => NetdResponse::ok(json!({
            "memory_modules": [{ "slot": "DIMM_A1", "size_mb": 16384, "kind": "DDR5", "speed_mhz": 5600, "maker": "Kingston", "part": "KF556", "serial": "1A2B3C4D" }],
            "serial": "PC-SERIAL-1",
        })),
        _ => NetdResponse::ok(json!({})),
    });
    let (app, _rx, dir) = test_app_netd("hw-root", &n);
    let a = admin(&app, true).await;
    let r = a.get("/api/system/hardware").await;
    assert_eq!(r.status, S::OK, "{}", r.json);
    assert_eq!(r.json["memory_modules"][0]["slot"], "DIMM_A1");
    assert_eq!(r.json["memory_modules"][0]["serial"], "1A2B3C4D");
    assert!(n.requests.lock().unwrap().iter().any(|q| q["cmd"] == "hardware_root"), "asked the root helper");
    super::perms::user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    let mut o = Http::new(&app);
    assert_eq!(o.login_web("op", "user-password-1", None).await.status, S::OK);
    let r = o.get("/api/system/hardware").await;
    assert_eq!(r.json["memory_modules"][0]["size_mb"], 16384);
    assert!(r.json["memory_modules"][0]["serial"].is_null(), "{}", r.json["memory_modules"]);
    assert_ne!(r.json["firmware"]["serial"], "PC-SERIAL-1");
    let _ = std::fs::remove_dir_all(dir);

    let n = FakeNetd::start("hw-root-empty", |_| NetdResponse::ok(json!({})));
    let (app, _rx, dir) = test_app_netd("hw-root-empty", &n);
    let r = admin(&app, true).await.get("/api/system/hardware").await;
    assert_eq!(r.status, S::OK);
    assert_eq!(r.json["memory_modules"], json!([]));
    let _ = std::fs::remove_dir_all(dir);

    let n = FakeNetd::start("hw-root-err", |_| NetdResponse::err("no"));
    let (app, _rx, dir) = test_app_netd("hw-root-err", &n);
    assert_eq!(admin(&app, true).await.get("/api/system/hardware").await.status, S::OK, "the list never fails because the helper did");
    let _ = std::fs::remove_dir_all(dir);
}

/// D122: the watch is a job like the others: listed with its schedule, run
/// from the Jobs page, and switched off with its setting.
#[tokio::test]
async fn hardware_watch_is_a_job_that_runs_from_the_page() {
    let n = FakeNetd::start("hw-job", |_| NetdResponse::ok(json!({})));
    let (app, _rx, dir) = test_app_netd("hw-job", &n);
    let a = admin(&app, true).await;
    let jobs = a.get("/api/jobs").await.json;
    let j = jobs["jobs"].as_array().unwrap().iter().find(|j| j["id"] == "hardware").expect("listed").clone();
    assert_eq!((j["schedule"].as_str(), j["can_run"].as_bool()), (Some("hourly"), Some(true)), "{j}");
    let r = jobs["jobs"].as_array().unwrap().iter().find(|j| j["id"] == "restarts").unwrap();
    assert_eq!(r["can_run"], true, "every job with a runner can be run from the page");
    assert_eq!(a.post("/api/jobs/hardware/run", json!({})).await.status, S::OK);
    eventually("the first run recorded the parts", 10, || app.db.setting("job.hardware.data").ok().flatten().is_some()).await;
    assert!(audit_rows(&app).iter().all(|r| r.action != "hardware.added" && r.action != "hardware.removed"), "the first run only records");
    let _ = std::fs::remove_dir_all(dir);
}
