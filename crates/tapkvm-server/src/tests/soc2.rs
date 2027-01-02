//! docs/SOC2-EVIDENCE.md, generated from the source (D135): each SOC 2
//! criterion TapKVM addresses, where it is implemented, the tests that pin
//! it, the security checks that watch it (compliance.rs) and the audit events
//! it leaves; plus the access matrix in numbers (docs/ACCESS.md).
//!
//! Fails when the file is stale, when an audit event belongs to no
//! criterion, or when a test named here no longer exists. Regenerate:
//!   `TAPKVM_REGEN_SOC2=1 cargo test -p tapkvm-server soc2_evidence`

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const SOC2_MD: &str = include_str!("../../../../docs/SOC2-EVIDENCE.md");
const ACCESS_MD: &str = include_str!("../../../../docs/ACCESS.md");

struct Control {
    id: &'static str,
    title: &'static str,
    /// What TapKVM does, in a sentence.
    how: &'static str,
    /// Where: source files (relative to crates/tapkvm-server/src) and docs.
    code: &'static [&'static str],
    /// Test functions that pin it (checked to exist).
    tests: &'static [&'static str],
    /// Audit event prefixes (the part before the first dot) it owns.
    events: &'static [&'static str],
}

const CONTROLS: &[Control] = &[
    Control {
        id: "CC6.1",
        title: "Logical access: authentication, MFA, sessions, secrets at rest",
        how: "Passwords use Argon2id, a minimum length and a list of refused passwords. Rate limits apply per address and per user. TOTP has replay protection and recovery codes. If `auth.require_totp` is on, accounts that can make serious changes must use TOTP. Serious actions need elevation, and sessions have idle and absolute limits. A device key encrypts the authenticator secrets, and the TPM seals this key if the device has a TPM",
        code: &["auth.rs", "api/public.rs", "api/sessions.rs", "api/mod.rs", "sessions_cfg.rs", "secretbox.rs", "hwtrust/", "totp.rs"],
        tests: &[
            "login_errors_and_rate_limit",
            "totp_enrol_login_replay_and_disable",
            "totp_recovery_codes_are_single_use_and_can_be_regenerated",
            "required_authenticator_blocks_serious_changes_until_set_up",
            "password_rules_apply_to_new_and_changed_passwords",
            "password_rules",
            "secrets_round_trip_and_are_bound_to_their_account",
            "a_tpm_binds_then_removed_swapped_or_failing_fails_closed",
        ],
        events: &[
            "login",
            "login_code",
            "logout",
            "elevate",
            "admin_page",
            "totp",
            "password",
            "auth",
            "session",
            "sessions",
            "pair",
            "pairing",
            "device",
            "security",
        ],
    },
    Control {
        id: "CC6.2, CC6.3",
        title: "Provisioning, role changes, least privilege, access review",
        how: "There are eight built-in permission groups, and admins can add custom groups. Nobody can grant a permission they do not hold or act on an account with more permissions. If an admin disables or demotes an account, its sessions end. An access review page supports periodic reviews. SSH keys, Linux accounts and the web terminal each have their own permission",
        code: &["perm.rs", "api/users.rs", "api/access_review.rs", "netd_admin/users.rs", "netd_admin/ssh.rs", "terminal.rs"],
        tests: &[
            "last_admin_and_self_protection",
            "access_matrix",
            "every_command_that_changes_the_box_is_roots_and_audited",
            "group_changes_from_the_command_line_keep_a_user_manager",
        ],
        events: &["user", "group", "access", "ssh", "sshd", "linux", "terminal", "init", "cli"],
    },
    Control {
        id: "CC6.6",
        title: "Boundary protection: network exposure",
        how: "A firewall change needs a confirmation, or the firewall rolls it back. Every optional way in is off by default (RTSP, MQTT, metrics, plain LAN video, shares, USB, remote access through a Cloudflare tunnel). In the admin page, only an elevated admin with the matching permission can turn one on. Security checks flag the unencrypted links. All other connections use TLS",
        code: &["firewall.rs", "netd_firewall.rs", "tls.rs", "tls_server.rs", "rtsp.rs", "plain.rs", "tunnel.rs", "netd_tunnel.rs"],
        tests: &[
            "access_matrix",
            "the_tunnel_serves_the_apps_api_end_to_end",
            "the_admin_page_is_closed_through_the_tunnel_until_it_is_turned_on",
            "the_lock_on_the_box_beats_every_administrator",
        ],
        events: &["firewall", "tls", "stream", "ha", "metrics", "share", "usb", "wifi", "hotspot", "tunnel", "fail2ban"],
    },
    Control {
        id: "CC6.7",
        title: "Data in transit and data leaving the device",
        how: "File downloads, diagnostics bundles, logs and recordings each need their permission. Each download is audited. The plain-text transports are accepted risks with compensating controls (docs/SECURITY.md)",
        code: &["netd_admin/files.rs", "diagnose.rs", "recording.rs", "api/logs.rs"],
        tests: &["access_matrix"],
        events: &["file", "diagnostics", "logs", "recording"],
    },
    Control {
        id: "CC7.1",
        title: "Configuration and vulnerability management",
        how: "The Security checks page shows the checks and has one-click fixes. TapKVM applies the system hardening again when it drifts. Other controls are Lynis scans, one schema for all settings, scheduled jobs and clock trust. A risky action (a weak password, recordings on a disk that wears, a downgrade) starts only after an admin accepts the stated risk. The acceptance is audited, and an admin can reset it. A new network address, hostname or board gets an audit entry",
        code: &[
            "compliance.rs",
            "netd_compliance.rs",
            "netd_hardening.rs",
            "config_schema.rs",
            "jobs.rs",
            "clock.rs",
            "risk.rs",
            "addrwatch.rs",
            "boxid.rs",
        ],
        tests: &[
            "offered_fixes_and_accepted_fixes_are_the_same_list",
            "device_key_and_hardware_clock_checks",
            "acknowledgements_are_kept_only_for_saved_codes_and_their_target",
            "a_new_hostname_is_used_without_a_restart",
        ],
        events: &[
            "compliance",
            "settings",
            "automation",
            "schedule",
            "job",
            "storage",
            "db",
            "clock",
            "system",
            "risk",
            "hardening",
            "needrestart",
            "listbugs",
        ],
    },
    Control {
        id: "CC7.2",
        title: "Monitoring and anomaly detection",
        how: "The audit trail is hash-chained, with verification and forwarding. Alerts tell admins about problems. An hourly health check includes the TPM and the hardware clock. Control of the source (keyboard, power, console, input) is audited, and so are server stops and board restarts. When the card runs in another board, the power pins stay off until an admin confirms them, and both events are audited",
        code: &["db/logs.rs", "audit_forward.rs", "alerts.rs", "health.rs", "monitor.rs", "kvm/", "power.rs", "console.rs"],
        tests: &[
            "every_change_is_audited",
            "reads_clocks_from_sysfs_boot_clock_first",
            "a_new_board_is_noticed_once_and_says_what_to_check",
            "power_pins_wait_for_a_confirmation_on_another_board",
            "the_page_shows_the_list_and_only_a_settings_manager_tests_again",
            "the_details_of_a_viewer_need_elevation_and_leave_an_audit_entry",
            "details_and_reports_come_through_the_tunnel",
            "false_and_fast_reports_do_not_count",
        ],
        events: &["alerts", "audit", "hardware", "client", "viewer", "hdmi", "power", "console", "input", "kvm", "server"],
    },
    Control {
        id: "CC8.1",
        title: "Change management: software updates",
        how: "Update packages are signed. TapKVM checks the version, CPU and signature before it replaces anything. After the update, a health check runs, and if it fails, the update rolls back automatically, with an audit entry and an alert. Signed releases install by themselves at night, unless an admin turned that off. After an update of a .deb or .rpm install, the package manager gets the signed package of the same version (`update.package_record`). Update checks, the installation of the security tools, the versions that viewers report, viewer downloads and the viewer builds that the box gets are audited",
        code: &["update.rs", "update_github.rs", "auto_update.rs", "api/update.rs", "viewer_builds.rs", "netd_tools.rs", "netd_lynis.rs"],
        tests: &[
            "failed_releases_are_remembered_once",
            "a_bad_release_tag_is_an_error_not_a_panic",
            "it_installs_only_at_night_when_nothing_would_be_interrupted",
            "it_never_installs_when_off_on_hold_or_after_a_failure",
            "viewer_updates_leave_an_audit_trail",
            "an_update_that_went_back_or_failed_is_audited_and_alerts",
            "a_killed_update_job_gets_an_end_and_the_next_update_starts",
            "the_last_release_can_use_the_database_of_this_version",
            "an_older_database_gets_the_tables_of_a_new_one",
            "a_step_that_fails_leaves_the_database_as_it_was",
            "each_format_of_the_database_has_its_own_number",
        ],
        events: &["update", "tools", "lynis", "version"],
    },
    Control {
        id: "A1.2",
        title: "Backup and recovery",
        how: "Backups use AES-256-GCM encryption with the device key and the recovery passphrase, and carry the TPM-sealed device key. Backups run on a schedule with rotation. A restore is staged: it checks first, keeps the device identity and rolls back on failure. The database is saved with a checksum and keeps the save before it. An hourly check writes a damaged save again. At the start, TapKVM uses the older save or a new certificate if a file is damaged, and tells the administrators",
        code: &[
            "db/mod.rs",
            "db/migrate.rs",
            "db/persistence.rs",
            "tls.rs",
            "backup_crypt.rs",
            "netd_admin/backup.rs",
            "netd_admin/restore.rs",
            "restore_sync.rs",
        ],
        tests: &[
            "a_restore_on_hardware_without_a_tpm_unbinds_openly",
            "a_backup_is_checked_and_described_before_anything_changes",
            "a_backup_that_is_wrong_in_any_way_is_refused_and_nothing_stays_staged",
            "a_restore_whose_service_does_not_come_back_is_rolled_back",
            "a_restore_never_opens_the_admin_page_to_the_internet",
            "accounts_kept_in_a_restore_keep_their_own_groups",
            "damaged_database_files_fall_back_and_are_kept",
            "random_power_cuts_never_lose_more_than_the_interrupted_save",
            "a_start_with_an_older_save_or_with_none_is_audited",
            "a_save_that_changes_on_the_disk_is_found_and_written_again",
            "the_read_test_shows_on_the_health_page",
            "a_damaged_certificate_or_key_is_replaced_at_the_start",
            "errors_of_the_start_reach_the_bell",
        ],
        events: &["backup", "restore", "db", "tls"],
    },
];

fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// `s[at..at + n]`, cut back to a character boundary.
fn window(s: &str, at: usize, n: usize) -> &str {
    let mut e = (at + n).min(s.len());
    while !s.is_char_boundary(e) {
        e -= 1;
    }
    &s[at..e]
}

/// Code outside test modules (`#[cfg(test)] mod tests { … }`; a
/// `#[cfg(test)] mod tests;` declaration, as in lib.rs, is not the end).
fn non_test(s: &str) -> &str {
    s.find("#[cfg(test)]\nmod tests {").map(|i| &s[..i]).unwrap_or(s)
}

/// The top-level arguments of a call whose `(` is just before `s`, or None
/// when the closing `)` isn't found. Strings and nesting
/// are respected: a `,` or `)` inside a literal doesn't end an argument.
fn call_args(s: &str) -> Option<Vec<&str>> {
    let (mut depth, mut in_str, mut esc, mut from) = (0usize, false, false, 0);
    let mut args = vec![];
    for (j, ch) in s.char_indices() {
        if in_str {
            match ch {
                _ if esc => esc = false,
                '\\' => esc = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                args.push(s[from..j].trim());
                args.retain(|a| !a.is_empty());
                return Some(args);
            }
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                args.push(s[from..j].trim());
                from = j + 1;
            }
            _ => {}
        }
    }
    None
}

/// Every audit event the code can write and the hardware-trust events, and
/// the `audit(` calls the scanner can't read (which must stay empty). The
/// action is the third argument from the end: `audit(app, user, ip, action,
/// target, detail)` and `db.audit(user, ip, action, target, detail)`, or the
/// first of the admin CLI's two. Every
/// literal in it counts (`if … { "a" } else { "b" }`); an action built with
/// `format!` or passed in a variable is written by a caller that is scanned.
pub(super) fn audit_events() -> (BTreeSet<String>, Vec<String>) {
    let mut files = vec![];
    rs_files(&src_dir(), &mut files);
    let action = |l: &str| {
        !l.is_empty()
            && l != "system"
            && l != "ok"
            && l != "failed"
            && l.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && l.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c == '.')
    };
    let mut out = BTreeSet::new();
    let mut unread = vec![];
    for f in files.iter().filter(|f| !f.to_string_lossy().contains("/tests/")) {
        let all = std::fs::read_to_string(f).unwrap();
        let s = non_test(&all);
        let name = f.strip_prefix(src_dir()).unwrap_or(f).display().to_string();
        // Hardware-trust events: `ev("security.tpm_bound", …)`.
        for (i, _) in s.match_indices("ev(\"") {
            if let Some(a) = s[i + 4..].split('"').next()
                && action(a)
            {
                out.insert(a.to_string());
            }
        }
        for (i, _) in s.match_indices("audit(") {
            if s[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') || s[..i].ends_with("fn ") {
                continue;
            }
            let line = s[..i].lines().count().max(1);
            let Some(args) = call_args(window(s, i + 6, 800)) else {
                unread.push(format!("{name}:{line}: no closing parenthesis"));
                continue;
            };
            let act = match args.len() {
                // The admin CLI's `audit(action, target)` closure (control.rs).
                2 => args[0],
                n if n >= 5 => args[n - 3],
                // `CREATE INDEX … ON audit(ts)` in the schema.
                1 if args[0].chars().all(|c| c.is_ascii_lowercase()) => continue,
                n => {
                    unread.push(format!("{name}:{line}: {n} arguments"));
                    continue;
                }
            };
            let lits: Vec<&str> = act.split('"').skip(1).step_by(2).collect();
            let found: Vec<&str> = lits.iter().copied().filter(|l| action(l)).collect();
            if found.is_empty() && !lits.is_empty() && !act.contains("format!") {
                unread.push(format!("{name}:{line}: action {act}"));
            }
            out.extend(found.into_iter().map(str::to_string));
        }
    }
    (out, unread)
}

/// Functions that take an audit action from their caller.
const CARRIERS: &[&str] =
    &["netd_audited(", "saved_then(", "saved_or_accepted(", ".audited(", "ev(", "refused(", "note(", "AuditNote {", "api::audit("];

/// Audit actions the code picks before the call (`let action = …`) or builds.
const HELD: &[&str] = &[
    "admin_page.remote_off",
    "admin_page.remote_on",
    "backup.recovery_removed",
    "backup.recovery_set",
    "ha.powerpress",
    "ha.powerwake",
    "ha.recordingoff",
    "ha.recordingon",
    "ha.rescan",
    "hardware.added",
    "hardware.forgotten",
    "hardware.removed",
    "kvm.firmware_bootsel",
    "kvm.firmware_update",
    "power.force_off",
    "power.press",
    "power.reset",
    "power.wake",
    "security.tpm_bound",
    "security.tpm_rebound",
    "system.board",
    "system.boot_config",
    "system.writable_paths",
    "terminal.policy",
    "tunnel.update",
    "wifi.forget",
];

/// Names that look like an audit action and are none: files, stored values and risk codes.
const NOT_EVENTS: &[&str] = &[
    "lynis.timer",
    "audit.anchor",
    "audit.anchor_ts",
    "backup.last",
    "backup.last_audited_error",
    "backup.last_download",
    "backup.last_error",
    "backup.last_scheduled",
    "clock.last_good",
    "compliance.fix_results_seen",
    "device.key",
    "ha.node_id",
    "hardening.applied",
    "hardware.json",
    "hardware.txt",
    "init.admin_user",
    "init.password_mark",
    "job.hardening.last",
    "job.hardware.data",
    "job.disk_read.data",
    "job.health.data",
    "job.packages.data",
    "lynis.accepted",
    "metrics.token_hash",
    "power.pins_board",
    "storage.journal",
    "tools.offered",
    "update.check_reported",
    "update.github_failed",
    "update.packages",
    "update.github_last",
    "update.reported",
    "version.history",
    "version.running",
];

/// The rest of the audit actions: those that go through a helper. The second list has
/// names with an audit prefix that nothing here can place.
fn carried_events(direct: &BTreeSet<String>) -> (BTreeSet<String>, BTreeSet<String>) {
    carried_in(direct, &CONTROLS.iter().flat_map(|c| c.events.iter().copied()).collect())
}

fn carried_in(direct: &BTreeSet<String>, owned: &BTreeSet<&str>) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut known: BTreeSet<String> = NOT_EVENTS.iter().map(|s| s.to_string()).collect();
    known.extend(crate::perm::Perm::ALL.iter().map(|p| p.key().to_string()));
    known.extend(crate::config_schema::SCHEMA.iter().map(|k| k.key.to_string()));
    let mut files = vec![];
    rs_files(&src_dir(), &mut files);
    let (mut out, mut lost) = (BTreeSet::new(), BTreeSet::new());
    for f in files.iter().filter(|f| !["/tests/", "_tests.rs", "config_schema.rs"].iter().any(|x| f.to_string_lossy().contains(x))) {
        let all = std::fs::read_to_string(f).unwrap();
        let s = non_test(&all);
        let consts: BTreeSet<&str> = s.lines().filter(|l| l.contains("const ")).flat_map(|l| l.split('"').skip(1).step_by(2)).collect();
        for (i, _) in s.match_indices('"') {
            let Some(l) = s[i + 1..].split('"').next() else { continue };
            let word = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !l.contains('.') || !l.split('.').all(word) {
                continue;
            }
            let owned = owned.contains(l.split('.').next().unwrap());
            if direct.contains(l) || known.contains(l) || consts.contains(l) {
                continue;
            }
            // The call this literal is in: the last one that opens before it.
            let mut from = i.saturating_sub(240);
            while !s.is_char_boundary(from) {
                from += 1;
            }
            let before = s[from..i].rsplit(';').next().unwrap();
            if HELD.contains(&l) || CARRIERS.iter().any(|c| before.contains(c)) {
                // Also with a prefix that no criterion owns: the orphan check names it.
                out.insert(l.to_string());
            } else if owned {
                lost.insert(format!("{l} ({})", f.file_name().unwrap().to_string_lossy()));
            }
        }
    }
    // A name in HELD that the code no longer has would be false evidence.
    let code: String = files.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
    for h in HELD {
        let built = ["ha.", "power."].iter().any(|p| h.starts_with(p));
        assert!(built || code.matches(&format!("\"{h}\"")).count() > 1, "{h}: only in HELD");
        out.insert(h.to_string());
    }
    (out, lost)
}

/// `init` writes its entries itself: each one is in the line of `init`.
#[test]
fn the_line_of_init_names_each_of_its_entries() {
    let lib = std::fs::read_to_string(src_dir().join("lib.rs")).unwrap();
    let body = lib.split("\nasync fn init(").nth(1).unwrap().split("\n}\n").next().unwrap();
    let mut found: Vec<&str> = body.split(".audit(").skip(1).map(|c| c.split('"').nth(1).unwrap()).collect();
    found.sort_unstable();
    let mut listed = CLI_CHANGES.iter().find(|(c, _)| *c == "init").unwrap().1.to_vec();
    listed.sort_unstable();
    assert_eq!(found, listed);
}

/// Each command of the command line that changes something: how it is called, and what it
/// leaves in the audit trail. A command that is not here must be in `CLI_READS`.
pub(super) const CLI_CHANGES: &[(&str, &[&str])] = &[
    ("init", &["init.create_admin", "init.reset_admin", "user.role"]),
    ("system-updates-run", &["system.updates_run"]),
    ("factory-reset --yes", &["system.factory_reset"]),
    ("hardware forget rtc", &["hardware.forgotten"]),
    ("board set auto", &["system.board"]),
    ("board boot-config --apply", &["system.boot_config"]),
    ("writable-paths --install", &["system.writable_paths"]),
    ("admin user add x", &["user.create"]),
    ("admin user del x", &["user.delete"]),
    ("admin user passwd x", &["user.password_reset", "user.enable"]),
    ("admin user role x viewer", &["user.role"]),
    ("admin user groups x Viewers", &["user.access"]),
    ("admin user disable x", &["user.disable"]),
    ("admin user enable x", &["user.enable"]),
    ("admin user logout x", &["sessions.revoke"]),
    ("admin totp reset x", &["totp.reset"]),
    ("admin device revoke 1", &["device.revoke"]),
    ("admin pair x", &["pairing.create"]),
    ("admin login-code", &["login_code.create"]),
    ("admin tunnel off", &["tunnel.off"]),
    ("admin radio bluetooth off", &["wifi.radio"]),
    ("admin radio wifi off", &["wifi.radio"]),
    ("admin tunnel page-off", &["admin_page.locked"]),
    ("admin tunnel page-on", &["admin_page.unlocked"]),
    ("admin firewall on", &["firewall.change", "firewall.confirm"]),
    ("admin firewall off", &["firewall.change", "firewall.confirm"]),
    ("admin firewall allow 8080", &["firewall.change", "firewall.confirm"]),
    ("admin firewall deny 8080", &["firewall.change", "firewall.confirm"]),
    ("admin power wake", &["power.wake"]),
    ("admin power press", &["power.press"]),
    ("admin power force-off", &["power.force_off"]),
    ("admin power reset", &["power.reset"]),
    ("admin power confirm-pins", &["power.pins_confirmed"]),
    ("admin kvm macro-set x /dev/null", &["kvm.macro_save"]),
    ("admin kvm macro-rm x", &["kvm.macro_delete"]),
    ("admin kvm firmware --update", &["kvm.firmware_update"]),
    ("admin kvm firmware --github", &["kvm.firmware_update"]),
    ("admin kvm firmware --bootsel", &["kvm.firmware_bootsel"]),
    ("admin kvm media-insert x.iso", &["kvm.media_insert"]),
    ("admin kvm media-eject", &["kvm.media_eject"]),
    ("admin flush", &["db.flush"]),
    ("admin settings set quality.auto 0", &["settings.change"]),
    ("admin config commit", &["settings.change"]),
    ("admin tools enable", &["tools.enable"]),
    ("admin terminal allow", &["terminal.policy"]),
    ("admin terminal deny", &["terminal.policy"]),
    ("admin updates schedule monthly", &["job.schedule"]),
    ("admin updates run", &["job.run", "system.updates_start", "system.updates_end"]),
    ("admin updates restart", &["system.reboot"]),
    ("admin updates postpone", &["system.restart_postponed"]),
    ("admin update apply x", &["update.apply"]),
    ("admin update rollback", &["update.rollback"]),
    ("admin update sync-package", &["update.package_record"]),
];

/// Commands that change nothing on the box. `config set`, `delete`, `revert` and `import`
/// only prepare a change in root's folder: `config commit` makes it. `kvm test` asks the
/// adapter to answer.
const CLI_READS: &[&str] = &[
    "serve",
    "netd",
    "edid",
    "pipeline",
    "fingerprint",
    "tunnel-guard",
    "name",
    "remote-access",
    "os",
    "hardware",
    "board",
    "writable-paths",
    "admin status",
    "admin device reports",
    "admin user list",
    "admin totp status",
    "admin device list",
    "admin radio status",
    "admin tunnel status",
    "admin firewall status",
    "admin power status",
    "admin kvm status",
    "admin kvm test",
    "admin kvm macros",
    "admin kvm media",
    "admin audit verify",
    "admin audit list",
    "admin logs",
    "admin settings list",
    "admin config show",
    "admin config get",
    "admin config set",
    "admin config delete",
    "admin config changes",
    "admin config revert",
    "admin config export",
    "admin config import",
    "admin tools status",
    "admin terminal status",
    "admin update status",
    "admin updates status",
    "admin updates log",
    "admin update keys",
];

/// Every command without subcommands, as it is typed.
pub(super) fn cli_commands() -> BTreeSet<String> {
    fn walk(c: &clap::Command, at: &str, out: &mut BTreeSet<String>) {
        let mut any = false;
        for s in c.get_subcommands().filter(|s| s.get_name() != "help") {
            any = true;
            walk(s, format!("{at} {}", s.get_name()).trim_start(), out);
        }
        if !any {
            out.insert(at.to_string());
        }
    }
    let mut out = BTreeSet::new();
    walk(&<crate::Cli as clap::CommandFactory>::command(), "", &mut out);
    out
}

/// The command line in the evidence: every command is known, a command that changes the
/// box is root's, and it leaves an audit entry.
#[test]
fn every_command_that_changes_the_box_is_roots_and_audited() {
    use clap::Parser;
    let all = cli_commands();
    let (direct, _) = audit_events();
    let (carried, _) = carried_events(&direct);
    let of = |call: &str| all.iter().filter(|c| call == c.as_str() || call.starts_with(&format!("{c} "))).max_by_key(|c| c.len()).cloned();
    let parse = |call: &str| {
        crate::Cli::try_parse_from(std::iter::once("tapkvm-server").chain(call.split(' '))).unwrap_or_else(|e| panic!("{call}: {e}")).cmd
    };
    let mut seen: BTreeSet<String> = CLI_READS.iter().map(|s| s.to_string()).collect();
    for r in CLI_READS {
        assert!(all.contains(*r), "no such command: {r}");
    }
    for (call, events) in CLI_CHANGES {
        seen.insert(of(call).unwrap_or_else(|| panic!("no such command: {call}")));
        assert!(crate::root_command(parse(call)), "{call}: not root only");
        for e in *events {
            assert!(direct.contains(*e) || carried.contains(*e), "{call}: nothing writes {e}");
        }
    }
    let new: Vec<&String> = all.iter().filter(|c| !seen.contains(*c)).collect();
    assert!(new.is_empty(), "commands in neither CLI_CHANGES nor CLI_READS: {new:?}");
}

/// (id, title, criteria) of every security check with a literal id.
fn checks() -> Vec<(String, String, String)> {
    let s = std::fs::read_to_string(src_dir().join("compliance.rs")).unwrap();
    let s = s.split("#[cfg(test)]").next().unwrap().to_string();
    let mut out = BTreeMap::new();
    let mut at = 0;
    while let Some(i) = s[at..].find("c(") {
        at += i + 2;
        if s[..at - 2].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let lits: Vec<String> = window(&s, at, 400).split('"').skip(1).step_by(2).take(3).map(String::from).collect();
        let first = s[at..].trim_start();
        if !first.starts_with('"') || lits.len() < 3 {
            continue;
        }
        // The title may be built with format!(): then the second literal is the criteria.
        let (title, crit) = if lits[2].starts_with(['C', 'A', 'P'])
            && lits[2].chars().nth(1).is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            (lits[1].clone(), lits[2].clone())
        } else {
            // The title can be a constant: `c("health", HT, "A1.2", …)`.
            let name = first.split(',').nth(1).map(str::trim).unwrap_or("");
            let def = format!("const {name}: &str = \"");
            let Some((_, t)) = s.split_once(&def) else { continue };
            (t.split('"').next().unwrap().to_string(), lits[1].clone())
        };
        if lits[0].chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            out.entry(lits[0].clone()).or_insert((title, crit));
        }
    }
    out.into_iter().map(|(id, (t, c))| (id, t, c)).collect()
}

pub(super) fn test_names() -> BTreeSet<String> {
    let mut files = vec![];
    rs_files(&src_dir(), &mut files);
    let mut out = BTreeSet::new();
    for f in files {
        let s = std::fs::read_to_string(&f).unwrap();
        let mut lines = s.lines().peekable();
        while let Some(l) = lines.next() {
            if l.trim_start().starts_with("#[test]") || l.trim_start().starts_with("#[tokio::test") {
                for n in lines.by_ref() {
                    if let Some(rest) = n.trim_start().strip_prefix("fn ").or_else(|| n.trim_start().strip_prefix("async fn ")) {
                        out.insert(rest.split('(').next().unwrap().to_string());
                        break;
                    }
                }
            }
        }
    }
    out
}

fn render(events: &BTreeSet<String>, checks: &[(String, String, String)]) -> String {
    let mut o = String::from(
        "# SOC 2 evidence map\n\n\
         Generated from the source by `src/tests/soc2.rs` (DECISIONS.md D135). Do not edit it by hand.\n\
         Regenerate: `TAPKVM_REGEN_SOC2=1 cargo test -p tapkvm-server soc2_evidence`.\n\n\
         For each Trust Services criterion that TapKVM addresses, this map shows what TapKVM does and\n\
         where (files under `crates/tapkvm-server/src/`). It also shows the tests that pin it and the\n\
         audit events it leaves (Logs & audit → Audit trail, hash-chained). The security checks that\n\
         watch it on a running device are on Security checks → Checks (`compliance.rs`). This map\n\
         connects controls to evidence. It is not an attestation, and a SOC 2 report covers an\n\
         organisation, not a product.\n\n",
    );
    for c in CONTROLS {
        o += &format!("## {} — {}\n\n{}.\n\n", c.id, c.title, c.how);
        o += &format!("- **Code:** {}\n", c.code.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", "));
        o += &format!("- **Tests:** {}\n", c.tests.iter().map(|t| format!("`{t}`")).collect::<Vec<_>>().join(", "));
        let ids: Vec<&(String, String, String)> =
            checks.iter().filter(|(_, _, crit)| c.id.split(", ").any(|x| crit.split(", ").any(|y| y == x))).collect();
        // One line for each check, and one line for each event prefix: a
        // sentence has a maximum of 25 words (D165).
        if ids.is_empty() {
            o += "- **Security checks:** none\n";
        } else {
            o += "- **Security checks:**\n";
            for (id, t, _) in &ids {
                o += &format!("  - `{id}`: {t}\n");
            }
        }
        o += "- **Audit events:**\n";
        let mut prefixes = c.events.to_vec();
        prefixes.sort_unstable();
        for prefix in prefixes {
            let ev: Vec<String> = events.iter().filter(|e| e.split('.').next() == Some(prefix)).map(|e| format!("`{e}`")).collect();
            if !ev.is_empty() {
                o += &format!("  - {}\n", ev.join(", "));
            }
        }
        o += "\n";
    }
    // The access matrix in numbers.
    let rows: Vec<Vec<&str>> = ACCESS_MD
        .lines()
        .filter(|l| l.starts_with("| GET") || l.starts_with("| POST") || l.starts_with("| DELETE") || l.starts_with("| PUT"))
        .map(|l| l.split('|').map(str::trim).collect())
        .collect();
    let elevated = rows.iter().filter(|r| r.get(4).is_some_and(|e| !e.is_empty())).count();
    o += &format!(
        "## Access matrix (CC6.1, CC6.3)\n\n[ACCESS.md](ACCESS.md) lists {} routes, each with the permission that guards it. {elevated} of them need an elevated session for all changes or for some changes. Tests fail on a route without a permission check, a changing route without an audit entry, or a stale ACCESS.md (`access_matrix`, `every_change_is_audited`).\n\n",
        rows.len()
    );
    o += "## Command line (CC6.1, CC6.3, CC7.2)\n\nEach command that changes the box needs root and leaves an audit entry. The actor of the entry is `cli(root)`, with the name of the person when they used `sudo`. The control socket refuses such a command from any other account, also from the account of the server, and records the refusal (`cli.refused`). Tests fail on a new command that is not in this table and does not only read (`every_command_that_changes_the_box_is_roots_and_audited`).\n\n| Command | Audit events |\n|---|---|\n";
    for (call, ev) in CLI_CHANGES {
        o += &format!("| `{call}` | {} |\n", ev.iter().map(|e| format!("`{e}`")).collect::<Vec<_>>().join(", "));
    }
    o += "\n";
    o += "## Hardware trust lifecycle (CC6.1, C1.1)\n\nTPM sealing of the device key, fail-closed removal, anti-cloning and the factory reset, and the hardware clock's binding: docs/SECURITY.md \"Hardware trust\". Events: `security.tpm_bound`, `security.tpm_rebound`, `security.tpm_unbound`, `security.tpm_mismatch` (failed), `hardware.rtc_bound`, `hardware.rtc_problem`, and `system.factory_reset`, written, exported and forwarded before a reset deletes the database (D140).\n";
    o
}

#[test]
fn soc2_evidence() {
    let (mut events, unread) = audit_events();
    let (carried, lost) = carried_events(&events);
    assert!(lost.is_empty(), "names that look like audit events: add them to CARRIERS, HELD or NOT_EVENTS: {lost:#?}");
    events.extend(carried);
    assert!(unread.is_empty(), "audit calls whose action the scanner can't read (so SOC2-EVIDENCE.md misses them): {unread:#?}");
    assert!(events.len() > 80, "found only {} audit events: the scanner broke", events.len());
    let owned: BTreeSet<&str> = CONTROLS.iter().flat_map(|c| c.events.iter().copied()).collect();
    let orphans: Vec<&String> = events.iter().filter(|e| !owned.contains(e.split('.').next().unwrap())).collect();
    assert!(orphans.is_empty(), "audit events that belong to no SOC 2 criterion in tests/soc2.rs: {orphans:?}");
    let names = test_names();
    let missing: Vec<&str> = CONTROLS.iter().flat_map(|c| c.tests.iter().copied()).filter(|t| !names.contains(*t)).collect();
    assert!(missing.is_empty(), "tests named in tests/soc2.rs that don't exist: {missing:?}");
    let src = src_dir();
    for c in CONTROLS {
        for f in c.code {
            assert!(src.join(f).exists(), "{}: no {f}", c.id);
        }
    }
    let checks = checks();
    assert!(checks.len() > 30, "found only {} security checks", checks.len());
    let text = render(&events, &checks);
    if std::env::var_os("TAPKVM_REGEN_SOC2").is_some() {
        std::fs::write(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/SOC2-EVIDENCE.md"), &text).unwrap();
        return;
    }
    assert!(SOC2_MD == text, "docs/SOC2-EVIDENCE.md is out of date: run TAPKVM_REGEN_SOC2=1 cargo test -p tapkvm-server soc2_evidence");
}

/// An action that goes through a helper counts like a direct one, also when
/// no criterion owns its prefix: then the orphan check must fail for it.
#[test]
fn actions_through_a_helper_need_a_criterion_too() {
    let (direct, _) = audit_events();
    let (carried, _) = carried_in(&direct, &BTreeSet::new());
    for a in ["linux.user.delete", "sshd.settings", "hotspot.stop", "fail2ban.unban"] {
        assert!(carried.contains(a) || direct.contains(a), "{a} is not seen");
    }
}
