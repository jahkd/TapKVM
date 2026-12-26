//! Everything that deletes, removes, revokes or resets something is in one table: who may do
//! it, its audit event, how the trail names the thing, and what happens to what refers to it.
//!
//! The routes come from the router and the commands from the command line itself, so a new
//! delete is found without a change here. It fails the test until [`DELETES`] has its line.

use super::access::{handler_body, rows};
use super::perms::{elevated_admin, user_in, web};
use super::soc2::{CLI_CHANGES, audit_events, cli_commands, test_names};
use super::*;
use axum::http::StatusCode as S;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// A word of a path, a handler, a command or an audit event that takes something away.
fn takes_away(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "delete", "remove", "revoke", "reset", "forget", "disable", "unban", "kick", "dismiss", "clear", "drop", "erase", "wipe", "purge",
        "unpair", "discard", "logout",
    ];
    text.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| WORDS.iter().any(|x| w.contains(x)) || ["rm", "del"].contains(&w))
}

struct Delete {
    /// `METHOD path`, or `$ command` as in `CLI_CHANGES`.
    what: &'static str,
    /// The Permission column of docs/ACCESS.md, and whether it needs elevation ("root" for a command).
    access: (&'static str, &'static str),
    /// The audit event, "" for a route in `NO_ENTRY`.
    event: &'static str,
    /// What the audit entry shows, so that a person knows what went.
    named: &'static str,
    /// What happens to the things that refer to it.
    references: &'static str,
    /// A test that does it.
    test: &'static str,
}

const fn d(
    what: &'static str,
    access: (&'static str, &'static str),
    event: &'static str,
    named: &'static str,
    references: &'static str,
    test: &'static str,
) -> Delete {
    Delete { what, access, event, named, references, test }
}

const ROOT: (&str, &str) = ("root", "");
const HERE: &str = "each_delete_names_what_went_and_leaves_no_reference";
const OFFLINE: &str = "the_command_line_edits_the_database_file_when_the_server_is_stopped";

/// Routes that write no audit entry, and why.
const NO_ENTRY: &[(&str, &str)] =
    &[("POST /api/notices/dismiss", "hides items of the bell for the caller only. The items and the trail stay (D161)")];

#[rustfmt::skip]
const DELETES: &[Delete] = &[
    // Accounts and sign-ins.
    d("DELETE /api/users/{id}", ("users.manage", "for some changes"), "user.delete", "the user name",
      "sessions, apps, groups, extra permissions and recovery codes go. Live streams end. Its bell marks go and its tasks get the mark (deleted)", HERE),
    d("POST /api/users/{id}", ("users.manage", "for some changes"), "user.password_reset", "the user name",
      "a new password or a disabled account ends its sessions. The apps stay paired", "a_password_reset_reports_the_sessions_it_ended"),
    d("DELETE /api/groups/{id}", ("users.manage", "yes"), "group.delete", "the group name",
      "refused while a user is in the group", HERE),
    d("DELETE /api/devices/{id}", ("devices.manage", ""), "device.delete", "the app and its user",
      "its sessions go and its streams end", HERE),
    d("POST /api/devices/{id}/revoke", ("devices.manage", ""), "device.revoke", "the app and its user",
      "its sessions go and its streams end. The line of the app stays", HERE),
    d("DELETE /api/ha/logins/{id}", ("security.manage", "yes"), "ha.login.revoke", "the label and the login name",
      "its streams end", HERE),
    d("POST /api/sessions/revoke", ("devices.manage, users.manage", "for some changes"), "session.revoke", "the app or address, and the user",
      "its streams end. The app stays paired", "sessions_view_lists_and_signs_out"),
    d("POST /api/sessions/revoke-others", ("your own account (admin-page sign-in)", ""), "session.revoke_others", "how many",
      "only the caller's own admin pages", "sessions_view_lists_and_signs_out"),
    d("POST /api/logout", ("any signed-in session", ""), "logout", "the kind of session",
      "the preview and remote control of this sign-in end", "signing_out_ends_the_browser_preview_and_remote_control"),
    d("POST /api/elevate/drop", ("any signed-in session", ""), "elevate.drop", "the actor",
      "none: only the caller's own elevation", "elevation_gates_serious_actions_and_can_be_dropped"),
    d("POST /api/me/totp/disable", ("your own account (admin-page sign-in)", "for some changes"), "totp.disable", "the user name",
      "the recovery codes go. Refused where an authenticator is required", "totp_enrol_login_replay_and_disable"),
    d("POST /api/viewers/{id}/kick", ("devices.manage", ""), "viewer.kick", "the user, the app and the address",
      "the stream ends. The app stays paired", "kicking_a_viewer_needs_the_same_rank_and_names_whose"),
    d("POST /api/metrics/token", ("security.manage", "yes"), "metrics.token.disable", "there is one token",
      "the monitoring system is refused from now on", "metrics_need_a_token_or_admin"),
    d("POST /api/notices/dismiss", ("your own account (admin-page sign-in)", ""), "", "",
      "the bell of the others stays as it is", "read_and_dismiss_are_per_user"),
    // Things of the device.
    d("DELETE /api/kvm/macros/{name}", ("security.manage", "yes"), "kvm.macro_delete", "the macro name",
      "none: a run that started goes to its end", HERE),
    d("DELETE /api/kvm/media/images/{name}", ("kvm.media", "yes"), "kvm.media_delete", "the file name",
      "refused while the image is in the drive", "virtual_media_goes_through_the_helper_with_permission_and_elevation"),
    d("POST /api/recording/delete", ("recording.manage", ""), "recording.delete", "the file name",
      "refused while it records to the file", "recording_writes_a_matroska_file"),
    d("POST /api/backups/delete", ("system.manage", "yes"), "backup.delete", "the file name",
      "none", "the_backup_list_is_guarded_and_audited"),
    d("POST /api/backups/recovery", ("security.manage", "yes"), "backup.recovery_removed", "there is one passphrase",
      "backups from before keep the passphrase that they were made with", "the_backup_list_is_guarded_and_audited"),
    d("DELETE /api/shares/{name}", ("system.manage", "yes"), "share.remove", "the share name",
      "refused while backups or recordings go there", "a_share_in_use_is_not_removed"),
    d("DELETE /api/usb/{id}", ("system.manage", "yes"), "usb.remove", "the drive id of the Storage page",
      "refused while backups or recordings go there", "storage_locations_usb_drives_and_shares"),
    d("POST /api/files/delete", ("files.write", "yes"), "file.delete", "the path",
      "the root helper refuses protected paths", "the_file_manager"),
    d("DELETE /api/lynis/reports/{id}", ("compliance.fix", "yes"), "lynis.report_delete", "the time of the report",
      "none", "deleting_a_lynis_report_is_elevated_and_audited"),
    d("POST /api/linux-users/delete", ("ssh.manage", "yes"), "linux.user.delete", "the account name",
      "its SSH keys go with the home folder", "ssh_keys_settings_and_linux_users"),
    d("POST /api/ssh/keys/delete", ("ssh.manage", "yes"), "ssh.key.remove", "the account and the fingerprint",
      "open SSH connections stay until they end", "ssh_keys_settings_and_linux_users"),
    d("POST /api/tools/remove", ("security.manage, system.manage", "yes"), "tools.remove", "the tool name",
      "the daily hardening job forgets it, so it does not come back", "installing_through_the_fix_is_kept_and_removing_forgets_it"),
    d("POST /api/fail2ban/unban", ("security.manage", "yes"), "fail2ban.unban", "the address and the jail",
      "none", "changes_need_elevation_and_the_right_permission"),
    d("POST /api/wifi/forget", ("network.manage", "yes"), "wifi.forget", "the network name",
      "without a saved network the setup hotspot starts", "wifi_and_hotspot_go_to_the_helper_and_are_audited"),
    d("POST /api/risk/reset", ("settings.manage", "yes"), "risk.reset", "the risk and its target",
      "the page asks again. The pipeline starts again after the video limit", "recording_on_a_wearing_disk_asks_first_and_remembers_the_folder"),
    d("POST /api/settings", ("settings.manage", ""), "risk.reset", "the risk",
      "a setting that no longer needs the accepted risk takes it back", ""),
    // The command line.
    d("$ admin user del x", ROOT, "user.delete", "the user name", "as on the page", HERE),
    d("$ admin user passwd x", ROOT, "user.password_reset", "the user name", "its sessions end", OFFLINE),
    d("$ admin user disable x", ROOT, "user.disable", "the user name", "its sessions end", OFFLINE),
    d("$ admin user logout x", ROOT, "sessions.revoke", "the user name", "its sessions and streams end", OFFLINE),
    d("$ admin totp reset x", ROOT, "totp.reset", "the user name", "the recovery codes go", OFFLINE),
    d("$ admin device revoke 1", ROOT, "device.revoke", "the app and its user", "its sessions and streams end", OFFLINE),
    d("$ admin kvm macro-rm x", ROOT, "kvm.macro_delete", "the macro name", "as on the page", OFFLINE),
    d("$ admin power reset", ROOT, "power.reset", "the source", "none: it presses the reset button of the source", ""),
    d("$ admin config delete quality.auto", ("anyone", ""), "settings.change", "the setting, its old and its new value",
      "changes nothing before `admin config commit`, which needs root", OFFLINE),
    d("$ hardware forget rtc", ROOT, "hardware.forgotten", "the clock", "the next clock binds again", "rtc_binding_can_be_forgotten_tpm_binding_cannot"),
    d("$ init --reset-admin", ROOT, "init.reset_admin", "the user name", "its sessions end", "init_creates_the_admin_and_the_hotspot_password_once"),
    d("$ factory-reset --yes", ROOT, "system.factory_reset", "what goes",
      "the database, the keys and the certificate go. The audit trail stays in a file", "a_factory_reset_is_recorded_exported_and_forwarded_before_the_database_goes"),
];

/// Lower-case words with dots in the code of a handler: names of audit events.
fn events_in(body: &str) -> BTreeSet<&str> {
    let event = |l: &&str| l.contains('.') && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
    body.split('"').skip(1).step_by(2).filter(event).collect()
}

/// Each destructive route, with its Permission and Elevated columns and its handler.
fn routes() -> BTreeMap<String, (String, String, String)> {
    let found = rows().into_iter().filter(|r| {
        r.method == "DELETE"
            || (r.method != "GET"
                && (takes_away(&r.path) || takes_away(&r.handler) || events_in(handler_body(&r.handler)).iter().any(|e| takes_away(e))))
    });
    found.map(|r| (format!("{} {}", r.method, r.path), (r.access, r.elevated.to_string(), r.handler))).collect()
}

/// Each destructive command: by its name, by an option, or by the event that it writes.
fn commands() -> BTreeSet<String> {
    fn options(c: &clap::Command, at: &str, out: &mut BTreeSet<String>) {
        for a in c.get_arguments().filter_map(|a| a.get_long()).filter(|l| takes_away(l)) {
            out.insert(format!("{at} --{a}").trim_start().to_string());
        }
        for s in c.get_subcommands().filter(|s| s.get_name() != "help") {
            options(s, format!("{at} {}", s.get_name()).trim_start(), out);
        }
    }
    let mut out = BTreeSet::new();
    options(&<crate::Cli as clap::CommandFactory>::command(), "", &mut out);
    let all = cli_commands();
    out.extend(all.iter().filter(|c| takes_away(c)).cloned());
    for (call, events) in CLI_CHANGES {
        let name = all.iter().filter(|c| call == c || call.starts_with(&format!("{c} "))).max_by_key(|c| c.len()).unwrap();
        let by_option = out.iter().any(|o| o.starts_with(&format!("{name} --")));
        if !by_option && (takes_away(call) || events.iter().any(|e| takes_away(e))) {
            out.insert(name.clone());
        }
    }
    out
}

#[test]
fn every_delete_is_in_the_table() {
    use clap::Parser;
    let (routes, commands) = (routes(), commands());
    // An empty search would let everything through.
    assert!(routes.len() >= 25 && commands.len() >= 10, "found {} routes and {} commands", routes.len(), commands.len());
    for known in ["DELETE /api/users/{id}", "POST /api/wifi/forget", "POST /api/metrics/token"] {
        assert!(routes.contains_key(known), "the search misses {known}");
    }
    for known in ["admin user del", "admin kvm macro-rm", "init --reset-admin", "factory-reset"] {
        assert!(commands.contains(known), "the search misses {known}");
    }
    let covers = |line: &Delete, command: &str| {
        line.what.strip_prefix("$ ").is_some_and(|call| call == command || call.starts_with(&format!("{command} ")))
    };
    let mut wrong: Vec<String> = vec![];
    for r in routes.keys().filter(|r| DELETES.iter().filter(|x| x.what == **r).count() != 1) {
        wrong.push(format!("{r}: needs one line in DELETES"));
    }
    for c in commands.iter().filter(|c| DELETES.iter().filter(|x| covers(x, c)).count() != 1) {
        wrong.push(format!("$ {c}: needs one line in DELETES"));
    }
    let (events, _) = audit_events();
    let tests = test_names();
    let binary = include_str!("../../tests/binary.rs");
    for x in DELETES {
        let mut check = |ok: bool, why: &str| {
            if !ok {
                wrong.push(format!("{}: {why}", x.what));
            }
        };
        check(!x.references.is_empty(), "say what happens to the references");
        check(x.test.is_empty() || tests.contains(x.test) || binary.contains(&format!("fn {}(", x.test)), "no such test");
        if let Some(call) = x.what.strip_prefix("$ ") {
            check(commands.iter().any(|c| covers(x, c)), "no such command, or it deletes nothing");
            let cmd = crate::Cli::try_parse_from(std::iter::once("tapkvm-server").chain(call.split(' '))).unwrap().cmd;
            check(crate::root_command(cmd) == (x.access == ROOT), "the wrong access");
            let listed = CLI_CHANGES.iter().any(|(c, ev)| (call == *c || call.starts_with(&format!("{c} "))) && ev.contains(&x.event));
            check(listed || (x.access != ROOT && events.contains(x.event)), "CLI_CHANGES has another event");
            check(!x.named.is_empty(), "say how the entry names what went");
            continue;
        }
        let Some((access, elevated, handler)) = routes.get(x.what) else {
            check(false, "no such route, or it deletes nothing");
            continue;
        };
        check((access.as_str(), elevated.as_str()) == x.access, &format!("the guard is {access:?}, elevated {elevated:?}"));
        if NO_ENTRY.iter().any(|(r, _)| *r == x.what) {
            check(x.event.is_empty(), "has an event and is in NO_ENTRY");
        } else {
            check(
                !x.event.is_empty() && handler_body(handler).contains(&format!("\"{}\"", x.event)),
                "its handler does not write the event",
            );
            check(!x.named.is_empty(), "say how the entry names what went");
        }
    }
    assert!(wrong.is_empty(), "deletes without a correct line in DELETES:\n{}", wrong.join("\n"));
}

/// The deletes that need no hardware, done: the trail has the name, not a number, and
/// nothing that referred to the thing is left.
#[tokio::test]
async fn each_delete_names_what_went_and_leaves_no_reference() {
    let (app, _rx) = test_app();
    let a = elevated_admin(&app).await;
    let count = |sql: &str| app.db.query_one_string(sql).unwrap();
    let last = |action: &str| {
        let e =
            app.db.audit_list(0, None, action).unwrap().into_iter().find(|e| e.action == action).unwrap_or_else(|| panic!("no {action}"));
        assert_eq!(e.result, "ok", "{action}");
        (e.actor, e.target)
    };
    let admin = |target: &str| ("admin".to_string(), target.to_string());
    let gone = async |path: &str| {
        let r = a.req("DELETE", path, None).await;
        assert_eq!(r.status, S::OK, "{path}: {:?}", r.json);
    };

    // A group: refused while somebody is in it.
    let r = a.post("/api/groups", json!({ "name": "Night shift", "perms": ["stream.view"] })).await;
    let group = r.json["id"].as_i64().unwrap();
    let user = user_in(&app, &a, "sam", &[group]).await;
    let path = format!("/api/groups/{group}");
    assert_eq!(a.req("DELETE", &path, None).await.status, S::BAD_REQUEST);
    let r = a.post(&format!("/api/users/{user}"), json!({ "groups": [crate::perm::OPERATOR.id], "perms": ["logs.view"] })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    gone(&path).await;
    assert_eq!(last("group.delete"), admin("Night shift"));

    // Apps: revoked, then deleted.
    let app_of = |name: &str| {
        let d = app.db.upsert_device(user, name, "linux", "").unwrap();
        app.db.create_session(&format!("token of {name}"), user, Some(d.id), "device", "", db::unix_now() + 600).unwrap();
        d.id
    };
    let (tv, laptop) = (app_of("tv"), app_of("laptop"));
    assert_eq!(a.post(&format!("/api/devices/{tv}/revoke"), json!({})).await.status, S::OK);
    assert_eq!(last("device.revoke"), admin("tv of sam (0 live)"));
    assert_eq!(count(&format!("SELECT COUNT(*) || '' FROM sessions WHERE device_id={tv}")), "0");
    gone(&format!("/api/devices/{laptop}")).await;
    assert_eq!(last("device.delete"), admin("laptop of sam"));
    assert_eq!(count(&format!("SELECT COUNT(*) || '' FROM sessions WHERE device_id={laptop}")), "0");

    // A Home Assistant login and a macro.
    let ha = app.db.create_ha_login("Kitchen", "ha-kitchen", "x").unwrap();
    gone(&format!("/api/ha/logins/{ha}")).await;
    assert_eq!(last("ha.login.revoke"), admin("Kitchen (ha-kitchen)"));
    let c = crate::control::Ctl::KvmMacroSet { name: "Boot menu".into(), script: "F12".into() };
    crate::control::execute(&app.db, Some(&app), c).await.unwrap();
    gone("/api/kvm/macros/Boot%20menu").await;
    assert_eq!(last("kvm.macro_delete"), admin("Boot menu"));

    // A user, from the page and from the command line. No table keeps its number.
    for by_page in [true, false] {
        let id = app.db.user_by_name("sam").unwrap().map(|u| u.id);
        let id = match id {
            Some(id) => id,
            None => user_in(&app, &a, "sam", &[crate::perm::OPERATOR.id]).await,
        };
        app_of("phone");
        web(&app, "sam", "user-password-1").await;
        let alert = app.db.notice_alert("stream.view", "warn", "x", "x").unwrap();
        app.db.notices_mark(id, &[alert], true).unwrap();
        if by_page {
            gone(&format!("/api/users/{id}")).await;
            assert_eq!(last("user.delete"), admin("sam"));
        } else {
            crate::control::execute(&app.db, Some(&app), crate::control::Ctl::UserDel { name: "sam".into() }).await.unwrap();
            assert_eq!(last("user.delete").1, "sam");
        }
        // Each table with a column for a user, from the schema: a new one is found by itself.
        let tables = count(
            "SELECT group_concat(m.name) FROM sqlite_master m, pragma_table_info(m.name) c WHERE m.type='table' AND c.name='user_id'",
        );
        assert!(tables.split(',').count() >= 5, "{tables}");
        for t in tables.split(',') {
            assert_eq!(count(&format!("SELECT COUNT(*) || '' FROM {t} WHERE user_id={id}")), "0", "{t} still has the user");
        }
        assert!(app.sessions.list_web(None).iter().all(|w| w.user_id != id), "still signed in on the page");
    }
}
