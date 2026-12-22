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
        tests: &["last_admin_and_self_protection", "access_matrix"],
        events: &["user", "group", "access", "ssh", "terminal", "init"],
    },
    Control {
        id: "CC6.6",
        title: "Boundary protection: network exposure",
        how: "A firewall change needs a confirmation, or the firewall rolls it back. Every optional way in is off by default (Remote Desktop, VNC, RTSP, MQTT, metrics, plain LAN video, shares, USB, remote access through a Cloudflare tunnel). Only an elevated security manager can turn one on, and a security check flags it. All other connections use TLS",
        code: &[
            "firewall.rs",
            "netd_firewall.rs",
            "tls.rs",
            "tls_server.rs",
            "rdp.rs",
            "vnc.rs",
            "rtsp.rs",
            "plain.rs",
            "tunnel.rs",
            "netd_tunnel.rs",
        ],
        tests: &["access_matrix", "the_tunnel_serves_the_apps_api_end_to_end"],
        events: &["firewall", "tls", "stream", "rdp", "vnc", "ha", "metrics", "share", "usb", "wifi", "tunnel"],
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
        how: "The Security checks page shows the checks and has one-click fixes. TapKVM applies the system hardening again when it drifts. Other controls are Lynis scans, one schema for all settings, scheduled jobs and clock trust. A risky action (a weak password, recordings on a disk that wears, a downgrade) starts only after an admin accepts the stated risk. The acceptance is audited, and an admin can reset it",
        code: &["compliance.rs", "netd_compliance.rs", "netd_hardening.rs", "config_schema.rs", "jobs.rs", "clock.rs", "risk.rs"],
        tests: &[
            "offered_fixes_and_accepted_fixes_are_the_same_list",
            "device_key_and_hardware_clock_checks",
            "acknowledgements_are_kept_only_for_saved_codes_and_their_target",
        ],
        events: &["compliance", "settings", "automation", "schedule", "job", "storage", "db", "clock", "system", "risk", "hardening"],
    },
    Control {
        id: "CC7.2",
        title: "Monitoring and anomaly detection",
        how: "The audit trail is hash-chained, with verification and forwarding. Alerts tell admins about problems. An hourly health check includes the TPM and the hardware clock. Control of the source (keyboard, power, console, input) is audited, and so are server stops and board restarts",
        code: &["db/logs.rs", "audit_forward.rs", "alerts.rs", "health.rs", "monitor.rs", "kvm/", "power.rs", "console.rs"],
        tests: &["every_change_is_audited", "reads_clocks_from_sysfs_boot_clock_first"],
        events: &["alerts", "audit", "hardware", "client", "viewer", "hdmi", "power", "console", "input", "kvm", "server"],
    },
    Control {
        id: "CC8.1",
        title: "Change management: software updates",
        how: "Update packages are signed. TapKVM checks the version, CPU and signature before it replaces anything. After the update, a health check runs, and if it fails, the update rolls back automatically. Package-managed installs are left to their package manager. Admins install and update the security tools from the admin page. Update checks, the versions that viewers report, viewer downloads and the viewer builds that the box gets are audited",
        code: &["update.rs", "update_github.rs", "api/update.rs", "viewer_builds.rs", "netd_tools.rs", "netd_lynis.rs"],
        tests: &["failed_releases_are_remembered_once", "a_bad_release_tag_is_an_error_not_a_panic", "viewer_updates_leave_an_audit_trail"],
        events: &["update", "tools", "lynis", "version"],
    },
    Control {
        id: "A1.2",
        title: "Backup and recovery",
        how: "Backups use AES-256-GCM encryption with the device key and the recovery passphrase. Backups run on a schedule with rotation. A restore is staged: it checks first, keeps the device identity and rolls back on failure. The TPM-sealed device key travels inside the encrypted backup",
        code: &["backup_crypt.rs", "netd_admin/backup.rs", "netd_admin/restore.rs", "restore_sync.rs"],
        tests: &["a_restore_on_hardware_without_a_tpm_unbinds_openly"],
        events: &["backup", "restore"],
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
fn audit_events() -> (BTreeSet<String>, Vec<String>) {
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
            continue;
        };
        if lits[0].chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            out.entry(lits[0].clone()).or_insert((title, crit));
        }
    }
    out.into_iter().map(|(id, (t, c))| (id, t, c)).collect()
}

fn test_names() -> BTreeSet<String> {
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
    o += "## Hardware trust lifecycle (CC6.1, C1.1)\n\nTPM sealing of the device key, fail-closed removal, anti-cloning and the factory reset, and the hardware clock's binding: docs/SECURITY.md \"Hardware trust\". Events: `security.tpm_bound`, `security.tpm_rebound`, `security.tpm_unbound`, `security.tpm_mismatch` (failed), `hardware.rtc_bound`, `hardware.rtc_problem`, and `system.factory_reset`, written, exported and forwarded before a reset deletes the database (D140).\n";
    o
}

#[test]
fn soc2_evidence() {
    let (events, unread) = audit_events();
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
