//! System hardening from Lynis findings (DECISIONS.md D102), root side.
//!
//! Each item is one file TapKVM owns (or one service), so applying it is
//! idempotent, checking it is exact, and undoing it means turning the daily job
//! (below) off and deleting that file:
//!
//! | id | Lynis | what |
//! |---|---|---|
//! | `ssh_harden` | SSH-7408 | `sshd_config.d/11-tapkvm-hardening.conf`: no X11/agent/TCP forwarding, 3 auth tries, verbose log, idle clients dropped |
//! | `sysctl_harden` | KRNL-6000 | `sysctl.d/90-tapkvm-hardening.conf`: kernel pointers/dmesg hidden, no redirects or source routes, syncookies |
//! | `protocols_off` | NETW-3200, STRG-1846 | `modprobe.d/tapkvm-hardening.conf`: dccp, sctp, rds, tipc, FireWire storage never load |
//! | `login_banner` | BANN-7126/7130 | `/etc/issue`, `/etc/issue.net`: "authorized use only" |
//! | `umask_strict` | AUTH-9328 | `UMASK 027` in `/etc/login.defs` |
//! | `fail2ban_on` | DEB-0880 | fail2ban with an SSH jail (`jail.d/tapkvm.local`) and a comment-only `jail.local` if there is none |
//! | `auditd_on` | ACCT-9628 | auditd watching accounts, sudo, SSH and TapKVM's config (`rules.d/tapkvm.rules`) |
//! | `needrestart_on` | DEB-0831 | needrestart, list-only, never restarting TapKVM or the network (D119) |
//! | `listbugs_on` | DEB-0810 | apt-listbugs: critical bugs shown before an upgrade (Debian family, D119) |
//! | `pam_tmpdir_on` | DEB-0280 | libpam-tmpdir: a private `$TMPDIR` per login session (Debian family, D119) |
//!
//! The last three, and fail2ban's limits, are managed in `netd_tools`.
//!
//! Deliberately not done: USB storage stays loadable (USB drives, D97); IP
//! forwarding is left alone (the setup hotspot); no password ageing (NIST
//! 800-63B advises against forced periodic changes; TapKVM has MFA and key-only
//! SSH instead); `MaxSessions 2` would break SSH multiplexing (VS Code etc.).
//!
//! The server remembers which items an admin applied; the daily "Keep
//! hardening applied" job asks [`drifted`] and re-applies those that changed
//! back (a package upgrade replacing `/etc/issue`, say), each one audited.

use crate::netd_tools::host;
use serde_json::{Value, json};
use std::path::Path;

pub const SSH_FILE: &str = "/etc/ssh/sshd_config.d/11-tapkvm-hardening.conf";
pub const SYSCTL_FILE: &str = "/etc/sysctl.d/90-tapkvm-hardening.conf";
pub const MODPROBE_FILE: &str = "/etc/modprobe.d/tapkvm-hardening.conf";
pub const FAIL2BAN_FILE: &str = "/etc/fail2ban/jail.d/tapkvm.local";
/// What Lynis DEB-0880 looks for; TapKVM writes a comment-only one if missing.
pub const JAIL_LOCAL: &str = "/etc/fail2ban/jail.local";
const JAIL_LOCAL_TEXT: &str = concat!(
    "# Written by TapKVM because Lynis (DEB-0880) looks for this file.\n",
    "# TapKVM's SSH jail is in /etc/fail2ban/jail.d/tapkvm.local (read after this file).\n",
    "# Put your own overrides here. Package updates never change jail.local.\n",
    "# It is not a copy of jail.conf on purpose: a copy would freeze today's defaults.\n",
);
pub const AUDIT_FILE: &str = "/etc/audit/rules.d/tapkvm.rules";
const LOGIN_DEFS: &str = "/etc/login.defs";

pub const IDS: &[&str] = crate::compliance::HARDENING;

const HEAD: &str = "# Managed by TapKVM (Security checks, DECISIONS.md D102).\n";
/// How to undo a file that the daily job keeps in place.
pub const UNDO: &str = "\
# To undo: set the job \"Keep hardening applied\" (System > Jobs) to off, then delete this file.
# While that job is on, it writes this file again.
";

pub const SSH_OPTS: &[(&str, &str)] = &[
    ("X11Forwarding", "no"),
    ("AllowAgentForwarding", "no"),
    ("AllowTcpForwarding", "no"),
    ("MaxAuthTries", "3"),
    ("LogLevel", "VERBOSE"),
    ("ClientAliveInterval", "300"),
    ("ClientAliveCountMax", "2"),
    ("TCPKeepAlive", "no"),
];

pub const SYSCTLS: &[(&str, &str)] = &[
    ("kernel.kptr_restrict", "2"),
    ("kernel.dmesg_restrict", "1"),
    ("kernel.sysrq", "0"),
    ("dev.tty.ldisc_autoload", "0"),
    ("fs.protected_fifos", "2"),
    ("fs.protected_regular", "2"),
    ("fs.suid_dumpable", "0"),
    ("net.ipv4.conf.all.accept_redirects", "0"),
    ("net.ipv4.conf.default.accept_redirects", "0"),
    ("net.ipv4.conf.all.secure_redirects", "0"),
    ("net.ipv4.conf.all.send_redirects", "0"),
    ("net.ipv4.conf.default.send_redirects", "0"),
    ("net.ipv4.conf.all.accept_source_route", "0"),
    ("net.ipv4.conf.all.log_martians", "1"),
    ("net.ipv4.conf.default.log_martians", "1"),
    ("net.ipv4.tcp_syncookies", "1"),
    ("net.ipv6.conf.all.accept_redirects", "0"),
    ("net.ipv6.conf.default.accept_redirects", "0"),
];

pub const BLOCKED_MODULES: &[&str] = &["dccp", "sctp", "rds", "tipc", "firewire-core", "firewire-ohci", "firewire-sbp2"];

pub const BANNER: &str = "Authorized use only. Activity on this device is logged and may be reviewed.\n";

pub fn ssh_text() -> String {
    HEAD.to_string() + UNDO + &SSH_OPTS.iter().map(|(k, v)| format!("{k} {v}\n")).collect::<String>()
}
pub fn sysctl_text() -> String {
    HEAD.to_string() + UNDO + &SYSCTLS.iter().map(|(k, v)| format!("{k} = {v}\n")).collect::<String>()
}
/// Is module `name` blocked right now by the applied `protocols_off` fix? The
/// Modules page refuses to load it instead of failing silently (external
/// audit OS-3). Reads the world-readable modprobe file, so the server can ask.
pub fn blocked_now(name: &str) -> bool {
    blocked_in(&read(MODPROBE_FILE), name)
}

fn blocked_in(modprobe: &str, name: &str) -> bool {
    let n = name.replace('_', "-");
    BLOCKED_MODULES.contains(&n.as_str()) && modprobe.lines().any(|l| l.split_whitespace().nth(1) == Some(n.as_str()))
}

pub fn modprobe_text() -> String {
    HEAD.to_string() + UNDO + &BLOCKED_MODULES.iter().map(|m| format!("install {m} /bin/false\n")).collect::<String>()
}
/// fail2ban: SSH jail, read from the journal; nftables when available.
/// The admin's limits (`netd_tools::F2b`) are kept when the file is rewritten.
pub fn fail2ban_text(nft: bool) -> String {
    crate::netd_tools::fail2ban_text(nft, &crate::netd_tools::F2b::parse(&read(FAIL2BAN_FILE)))
}
pub fn audit_text() -> String {
    let w = |p: &str, k: &str| format!("-w {p} -p wa -k {k}\n");
    let mut t = format!("{HEAD}{UNDO}").replace('#', "##");
    for (p, k) in [
        ("/etc/passwd", "tapkvm-accounts"),
        ("/etc/shadow", "tapkvm-accounts"),
        ("/etc/group", "tapkvm-accounts"),
        ("/etc/sudoers", "tapkvm-sudo"),
        ("/etc/sudoers.d", "tapkvm-sudo"),
        ("/etc/ssh/sshd_config", "tapkvm-ssh"),
        ("/etc/ssh/sshd_config.d", "tapkvm-ssh"),
        ("/etc/tapkvm", "tapkvm-config"),
    ] {
        t += &w(p, k);
    }
    t
}

/// `UMASK` value set in a login.defs text, if any.
pub fn umask_of(defs: &str) -> Option<String> {
    defs.lines().map(str::trim).find_map(|l| l.strip_prefix("UMASK").map(|v| v.trim().to_string())).filter(|v| !v.is_empty())
}
/// login.defs with `UMASK 027` (replacing an existing line, or appended).
pub fn with_umask(defs: &str) -> String {
    let mut done = false;
    let mut out: Vec<String> = defs
        .lines()
        .map(|l| {
            if !done && l.trim_start().starts_with("UMASK") && !l.trim_start().starts_with("UMASK_") {
                done = true;
                "UMASK\t\t027".to_string()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !done {
        out.push("# TapKVM: private new files (D102)".into());
        out.push("UMASK\t\t027".into());
    }
    out.join("\n") + "\n"
}

/// Values of `sshd -T` for the options we set (lower-case keys).
fn sshd_has(effective: &str) -> bool {
    SSH_OPTS.iter().all(|(k, v)| {
        let k = k.to_ascii_lowercase();
        effective.lines().any(|l| l.split_once(' ').is_some_and(|(a, b)| a == k && b.eq_ignore_ascii_case(v)))
    })
}

/// The lines that count: a changed comment (an older header) is no change.
fn rules(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

fn read(p: &str) -> String {
    std::fs::read_to_string(host::path(p)).unwrap_or_default()
}

async fn active(unit: &str) -> bool {
    host::run("systemctl", &["is-active", "--quiet", unit], 10).await.is_ok()
}

fn loaded_modules() -> Vec<String> {
    read("/proc/modules").lines().filter_map(|l| l.split_whitespace().next().map(|s| s.replace('_', "-"))).collect()
}

/// Is a reboot needed? Debian's marker, or the running kernel's modules gone
/// (a kernel upgrade removed them).
fn reboot_needed() -> bool {
    if host::path("/run/reboot-required").exists() || host::path("/var/run/reboot-required").exists() {
        return true;
    }
    let rel = read("/proc/sys/kernel/osrelease");
    let rel = rel.trim();
    let modules = host::path("/lib/modules");
    !rel.is_empty() && modules.is_dir() && !modules.join(rel).exists()
}

/// Does the newest installed kernel run? Only the version counts: a Raspberry Pi has the
/// same one installed several times, for each kind of processor.
pub fn newest_kernel_runs() -> bool {
    fn version(release: &str) -> Vec<u32> {
        let end = release.find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-').unwrap_or(release.len());
        release[..end].split(['.', '-']).filter_map(|n| n.parse().ok()).collect()
    }
    let running = version(read("/proc/sys/kernel/osrelease").trim());
    if running.is_empty() || reboot_needed() {
        return false;
    }
    let installed = std::fs::read_dir(host::path("/lib/modules")).into_iter().flatten().flatten();
    installed.map(|e| version(&e.file_name().to_string_lossy())).all(|v| v <= running)
}

/// Installed state of a tool, or None where it isn't available (D119).
async fn tool_state(tool: &str) -> Option<bool> {
    if !crate::netd_tools::supported_here(tool) {
        return None;
    }
    Some(crate::netd_compliance::installed_pkg(crate::netd_tools::package(tool)).await)
}

/// Current state of every item, for the security checks.
pub async fn probe() -> Value {
    let sshd = host::run("sshd", &["-T"], 10).await.ok();
    let sys_ok = SYSCTLS.iter().all(|(k, v)| {
        let p = format!("/proc/sys/{}", k.replace('.', "/"));
        // A key this kernel doesn't have (no IPv6, say) doesn't count against it.
        !host::path(&p).exists() || read(&p).trim() == *v
    });
    let loaded = loaded_modules();
    let protocols_loaded: Vec<&str> = ["dccp", "sctp", "rds", "tipc"].into_iter().filter(|m| loaded.iter().any(|l| l == m)).collect();
    json!({
        "ssh_harden": sshd.as_deref().map(sshd_has),
        "sysctl_harden": sys_ok,
        "protocols_off": rules(&read(MODPROBE_FILE)) == rules(&modprobe_text()) && protocols_loaded.is_empty(),
        "protocols_loaded": protocols_loaded,
        "login_banner": read("/etc/issue").contains("Authorized use only") && read("/etc/issue.net").contains("Authorized use only"),
        "umask_strict": umask_of(&read(LOGIN_DEFS)).is_some_and(|u| u == "027" || u == "077"),
        "fail2ban_on": active("fail2ban").await && host::path(FAIL2BAN_FILE).exists() && host::path(JAIL_LOCAL).exists(),
        "auditd_on": active("auditd").await && host::path(AUDIT_FILE).exists(),
        // D119: null where the tool doesn't exist for this system's packages.
        "needrestart_on": tool_state("needrestart").await.map(|i| i && host::path(crate::netd_tools::NEEDRESTART_CONF).exists()),
        "listbugs_on": tool_state("apt-listbugs").await,
        "pam_tmpdir_on": tool_state("libpam-tmpdir").await.map(|i| i && crate::netd_tools::pam_tmpdir_active()),
        "unsupported": crate::netd_tools::TOOLS.iter().filter(|t| !crate::netd_tools::supported_here(t)).filter_map(|t| crate::netd_tools::hardening_id(t)).collect::<Vec<_>>(),
        "reboot_needed": reboot_needed(),
        "nft": host::run("nft", &["--version"], 5).await.is_ok(),
    })
}

/// [`put`] for files TapKVM owns outright (no original to keep).
pub fn put_file(path: &str, text: &str) -> anyhow::Result<()> {
    put(path, text, false)
}

/// Write `text` to `path` (0644, via a temporary file), keeping the first
/// original as `<path>.tapkvm-orig` when we replace a file we don't own.
fn put(path: &str, text: &str, keep_original: bool) -> anyhow::Result<()> {
    let path = &host::path_str(path);
    if let Some(d) = Path::new(path).parent() {
        std::fs::create_dir_all(d)?;
    }
    let orig = format!("{path}.tapkvm-orig");
    // Only a file someone else wrote is an original: re-applying over our own
    // text must not keep that as the "original".
    if keep_original
        && Path::new(path).exists()
        && !Path::new(&orig).exists()
        && std::fs::read_to_string(path).ok().as_deref() != Some(text)
    {
        std::fs::copy(path, &orig)?;
    }
    let tmp = format!("{path}.tapkvm-new");
    std::fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Package name of a service for this system's package manager.
fn package(item: &str, pm: &str) -> &'static str {
    match (item, pm) {
        ("auditd_on", "apt") => "auditd",
        ("auditd_on", _) => "audit",
        _ => "fail2ban",
    }
}

/// Apply one item. Returns what was done.
pub async fn apply(id: &str) -> anyhow::Result<String> {
    use host::run;
    match id {
        "ssh_harden" => {
            let before = std::fs::read_to_string(host::path(SSH_FILE)).ok();
            put(SSH_FILE, &ssh_text(), false)?;
            // Never leave sshd with a config it rejects; undo if it does.
            if let Err(e) = run("sshd", &["-t"], 10).await {
                match before {
                    Some(b) => put(SSH_FILE, &b, false)?,
                    None => std::fs::remove_file(host::path(SSH_FILE))?,
                }
                anyhow::bail!("sshd rejected the settings, nothing changed: {e}");
            }
            let eff = run("sshd", &["-T"], 10).await.unwrap_or_default();
            if !sshd_has(&eff) {
                let _ = std::fs::remove_file(host::path(SSH_FILE));
                anyhow::bail!(
                    "this system's sshd does not read /etc/ssh/sshd_config.d (no Include line), or another file overrides it: nothing changed"
                );
            }
            crate::netd_admin::reload_sshd().await?;
            Ok("SSH: forwarding off, 3 tries, verbose log, idle clients dropped".into())
        }
        "sysctl_harden" => {
            put(SYSCTL_FILE, &sysctl_text(), false)?;
            // -e: keys this kernel lacks (no IPv6) are skipped, not an error.
            run("sysctl", &["-e", "-q", "-p", &host::path_str(SYSCTL_FILE)], 20).await?;
            Ok("kernel settings applied (now and at every boot)".into())
        }
        "protocols_off" => {
            put(MODPROBE_FILE, &modprobe_text(), false)?;
            for m in ["dccp", "sctp", "rds", "tipc"] {
                let _ = run("modprobe", &["-r", m], 10).await;
            }
            Ok("unused network protocols and FireWire storage blocked".into())
        }
        "login_banner" => {
            put("/etc/issue", BANNER, true)?;
            put("/etc/issue.net", BANNER, true)?;
            Ok("login banner set".into())
        }
        "umask_strict" => {
            let defs = std::fs::read_to_string(host::path(LOGIN_DEFS))?;
            put(LOGIN_DEFS, &with_umask(&defs), true)?;
            Ok("default permissions 027 for new files of new sessions".into())
        }
        "needrestart_on" | "listbugs_on" | "pam_tmpdir_on" => {
            let tool = match id {
                "needrestart_on" => "needrestart",
                "listbugs_on" => "apt-listbugs",
                _ => "libpam-tmpdir",
            };
            let pm = host::package_manager();
            anyhow::ensure!(crate::netd_tools::supported_here(tool), "{tool} is not available for this system ({pm})");
            let pkg = crate::netd_tools::package(tool);
            if !crate::netd_compliance::installed_pkg(pkg).await {
                crate::netd_compliance::install_packages(&[pkg]).await?;
            }
            match id {
                "needrestart_on" => {
                    // Keep the admin's mode; the protections are always written.
                    let mode = crate::netd_tools::needrestart_mode_of(&read(crate::netd_tools::NEEDRESTART_CONF));
                    put(crate::netd_tools::NEEDRESTART_CONF, &crate::netd_tools::needrestart_text(mode), false)?;
                    Ok("needrestart on: lists services that still use old libraries (never restarts TapKVM or the network)".into())
                }
                "listbugs_on" => Ok("apt-listbugs on: critical bugs are shown before an upgrade in the web terminal".into()),
                _ => {
                    if !crate::netd_tools::pam_tmpdir_active() {
                        run("pam-auth-update", &["--enable", "tmpdir"], 30).await?;
                    }
                    anyhow::ensure!(crate::netd_tools::pam_tmpdir_active(), "libpam-tmpdir is installed but not in the PAM session stack");
                    Ok("libpam-tmpdir on: each new login session gets its own private temporary folder".into())
                }
            }
        }
        "fail2ban_on" | "auditd_on" => {
            let pm = host::package_manager();
            let pkg = package(id, pm);
            if !crate::netd_compliance::installed_pkg(pkg).await {
                crate::netd_compliance::install_packages(&[pkg]).await?;
            }
            if id == "fail2ban_on" {
                let nft = run("nft", &["--version"], 5).await.is_ok();
                put(FAIL2BAN_FILE, &fail2ban_text(nft), false)?;
                // Lynis DEB-0880 asks for a jail.local: a comment-only one,
                // so today's defaults aren't frozen; an admin's own is kept.
                if !host::path(JAIL_LOCAL).exists() {
                    put(JAIL_LOCAL, JAIL_LOCAL_TEXT, false)?;
                }
                // Slow boards: fail2ban takes over a minute to stop and start on a Pi Zero.
                run("systemctl", &["enable", "fail2ban"], 60).await?;
                run("systemctl", &["restart", "fail2ban"], 300).await?;
                Ok("fail2ban on: 5 failed SSH logins in 10 min → banned for 1 h".into())
            } else {
                put(AUDIT_FILE, &audit_text(), false)?;
                run("systemctl", &["enable", "--now", "auditd"], 60).await?;
                let _ = run("augenrules", &["--load"], 30).await;
                Ok("auditd on: accounts, sudo, SSH and TapKVM's config are watched".into())
            }
        }
        other => anyhow::bail!("unknown hardening item '{other}'"),
    }
}

/// Of the `applied` items, re-apply those no longer in place. Returns
/// `[{id, ok, result}]` for those it touched.
pub async fn reapply_drifted(applied: &[String]) -> Value {
    let now = probe().await;
    let mut out = vec![];
    for id in applied.iter().filter(|i| IDS.contains(&i.as_str())) {
        if now[id.as_str()] == json!(true) {
            continue;
        }
        let r = apply(id).await;
        out.push(json!({ "id": id, "ok": r.is_ok(), "result": r.unwrap_or_else(|e| format!("{e:#}")) }));
    }
    Value::Array(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn umask_is_replaced_or_added_once() {
        let d = "# comment\nUMASK\t\t022\nUSERGROUPS_ENAB yes\n";
        let w = with_umask(d);
        assert_eq!(umask_of(&w).as_deref(), Some("027"));
        assert_eq!(w.matches("UMASK").count(), 1);
        assert!(w.contains("USERGROUPS_ENAB yes"), "other lines kept");
        let added = with_umask("USERGROUPS_ENAB yes\n");
        assert_eq!(umask_of(&added).as_deref(), Some("027"));
        assert_eq!(with_umask(&w), w, "idempotent");
    }

    #[test]
    fn the_effective_ssh_check_needs_every_option() {
        let all = "x11forwarding no\nallowagentforwarding no\nallowtcpforwarding no\nmaxauthtries 3\nloglevel VERBOSE\nclientaliveinterval 300\nclientalivecountmax 2\ntcpkeepalive no\n";
        assert!(sshd_has(all));
        assert!(!sshd_has(&all.replace("x11forwarding no", "x11forwarding yes")));
    }

    #[test]
    fn files_say_who_manages_them_and_never_touch_forwarding_or_usb() {
        for t in [ssh_text(), sysctl_text(), modprobe_text(), crate::netd_tools::fail2ban_text(true, &Default::default())] {
            assert!(t.starts_with("# Managed by TapKVM"), "{t}");
        }
        assert!(!sysctl_text().contains("ip_forward"), "the setup hotspot needs forwarding");
        assert!(!modprobe_text().contains("usb"), "USB drives (D97) need usb-storage");
        // OS-3: the Modules page sees the fix (either spelling of a name).
        assert!(blocked_in(&modprobe_text(), "sctp") && blocked_in(&modprobe_text(), "firewire_core"));
        assert!(!blocked_in("", "sctp"), "fix not applied: loading is allowed");
        assert!(!blocked_in(&modprobe_text(), "i2c-dev"), "only the blocked list");
        for t in [
            ssh_text(),
            sysctl_text(),
            modprobe_text(),
            audit_text(),
            crate::netd_tools::needrestart_text("l"),
            crate::netd_tools::fail2ban_text(true, &Default::default()),
        ] {
            assert!(t.contains("Keep hardening applied") && !t.contains("Delete this file to undo"), "the job puts the file back: {t}");
        }
        assert!(audit_text().lines().all(|l| l.starts_with("##") || l.starts_with("-w ")), "auditd rules only");
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, machine, put};

    /// A file with the header of an earlier version has the same rules, so it
    /// is not reported as changed.
    #[tokio::test]
    async fn an_older_header_is_not_a_change() {
        let (fk, _, root) = machine("hard-header", Script::new());
        let rules: String = modprobe_text().lines().filter(|l| !l.starts_with('#')).map(|l| format!("{l}\n")).collect();
        put(&root, MODPROBE_FILE, &format!("# Managed by TapKVM. Delete this file to undo.\n{rules}"));
        assert_eq!(host::with(fk.clone(), probe()).await["protocols_off"], true);
        put(&root, MODPROBE_FILE, &modprobe_text().replace("install sctp", "# install sctp"));
        assert_eq!(host::with(fk, probe()).await["protocols_off"], false, "a rule is missing");
    }
}

#[cfg(test)]
mod kernel_tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, machine, put};

    #[tokio::test]
    async fn the_newest_kernel_is_told_from_its_other_builds() {
        let run = async |name: &str, running: &str, installed: &[&str], marker: bool| {
            let (fk, _, root) = machine(name, Script::new());
            put(&root, "/proc/sys/kernel/osrelease", &format!("{running}\n"));
            for i in installed {
                std::fs::create_dir_all(root.join("lib/modules").join(i)).unwrap();
            }
            if marker {
                put(&root, "/run/reboot-required", "");
            }
            host::with(fk, async { newest_kernel_runs() }).await
        };
        let pi = ["6.12.47+rpt-rpi-v6", "6.12.47+rpt-rpi-v7", "6.12.47+rpt-rpi-v8"];
        assert!(run("kn-pi", pi[0], &pi, false).await, "the same version for other boards is not newer");
        assert!(!run("kn-new", pi[0], &[pi[0], "6.12.57+rpt-rpi-v6"], false).await);
        assert!(!run("kn-abi", "6.1.0-9-amd64", &["6.1.0-9-amd64", "6.1.0-30-amd64"], false).await);
        assert!(!run("kn-mark", pi[0], &pi, true).await);
        assert!(!run("kn-gone", pi[0], &[pi[1]], false).await, "its modules were removed");
        assert!(!run("kn-none", "", &[], false).await, "unknown is not the newest");
    }

    #[test]
    fn the_kernel_settings_answer_lynis() {
        for k in ["dev.tty.ldisc_autoload", "kernel.sysrq", "net.ipv4.conf.default.log_martians"] {
            assert!(SYSCTLS.iter().any(|(x, _)| *x == k), "{k}");
        }
    }
}
