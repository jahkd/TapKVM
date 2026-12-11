//! Root-side facts and fixes for the compliance page (DECISIONS.md D53).
//!
//! Runs inside `tapkvm-server netd` (root). Gathers what the unprivileged server
//! can't see (sudoers, sshd's effective settings, automatic updates, the
//! firewall, Wi-Fi blocking, the Lynis report) and applies the few fixes the
//! admin page offers. Every fix here is narrow, validated and reversible:
//!
//! * passwordless sudo: only TapKVM's own file per user, or commenting out that
//!   user's `NOPASSWD` lines in `/etc/sudoers.d/*` — always checked with
//!   `visudo -c` before it takes effect, rolled back otherwise;
//! * automatic security updates: the Debian `unattended-upgrades` package;
//! * Lynis (CISOfy's open-source security auditor, GPL-3): installed from the
//!   OS repository, run with `--quick --cronjob`, report read from
//!   `/var/log/lynis-report.dat`.

use crate::netd_admin::{Res, group_members, is_login_user, passwd, run, user};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SUDOERS_D: &str = "/etc/sudoers.d";
const LYNIS_REPORT: &str = "/var/log/lynis-report.dat";
const LYNIS_RUNNING: &str = "/run/tapkvm-netd/lynis.running";
const AUTO_UPGRADES: &str = "/etc/apt/apt.conf.d/20auto-upgrades";

/// TapKVM's own sudoers file for `user` (passwordless sudo turned on in the GUI).
fn own_sudoers_file(user: &str) -> PathBuf {
    Path::new(SUDOERS_D).join(format!("tapkvm-nopasswd-{user}"))
}

// ------------------------------------------------------------------ sudoers

/// One `NOPASSWD` rule found in a sudoers file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NopasswdRule {
    /// The user (or `%group`) the rule is for.
    pub who: String,
    pub file: String,
    pub line: String,
}

/// `NOPASSWD` rules in sudoers text (comments and `Defaults` lines ignored).
/// Line continuations aren't joined: a rule split over lines still shows up
/// by its first line, which is what we need to flag it.
pub fn nopasswd_rules(text: &str, file: &str) -> Vec<NopasswdRule> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("Defaults") && l.contains("NOPASSWD"))
        .filter_map(|l| {
            l.split_whitespace().next().map(|w| NopasswdRule { who: w.to_string(), file: file.to_string(), line: l.to_string() })
        })
        .collect()
}

/// Every `NOPASSWD` rule in `/etc/sudoers` and `/etc/sudoers.d/*`.
pub fn all_nopasswd_rules() -> Vec<NopasswdRule> {
    let mut files = vec![PathBuf::from("/etc/sudoers")];
    if let Ok(d) = std::fs::read_dir(SUDOERS_D) {
        let mut v: Vec<PathBuf> = d.flatten().map(|e| e.path()).collect();
        v.sort();
        files.extend(v);
    }
    files.iter().filter_map(|p| std::fs::read_to_string(p).ok().map(|t| nopasswd_rules(&t, &p.to_string_lossy()))).flatten().collect()
}

/// Does `user` get passwordless sudo, directly or through a group rule?
pub fn has_nopasswd(rules: &[NopasswdRule], user: &str, groups_of_user: &[String]) -> bool {
    rules.iter().any(|r| r.who == user || r.who == "ALL" || r.who.strip_prefix('%').is_some_and(|g| groups_of_user.iter().any(|x| x == g)))
}

/// Comment out `user`'s own `NOPASSWD` lines in sudoers.d text; returns the new
/// text and how many lines changed.
pub fn comment_out_user_nopasswd(text: &str, user: &str) -> (String, usize) {
    let mut n = 0;
    let mut out = String::with_capacity(text.len() + 64);
    for l in text.lines() {
        let t = l.trim();
        if !t.starts_with('#') && t.contains("NOPASSWD") && t.split_whitespace().next() == Some(user) {
            out.push_str("# disabled by TapKVM (passwordless sudo turned off): ");
            out.push_str(l);
            n += 1;
        } else {
            out.push_str(l);
        }
        out.push('\n');
    }
    (out, n)
}

fn groups_of(name: &str) -> Vec<String> {
    // `id -Gn` would need a subprocess; /etc/group is enough for local accounts.
    std::fs::read_to_string("/etc/group")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() >= 4 && f[3].split(',').any(|m| m == name)).then(|| f[0].to_string())
        })
        .collect()
}

/// Passwordless sudo on or off for one local account. Turning it on also adds
/// the account to the `sudo` group. Each change is validated with `visudo -c`
/// and rolled back if sudo would reject it, so sudo can never be broken.
pub async fn set_sudo_nopasswd(name: &str, on: bool) -> Res {
    let u = user(name)?;
    anyhow::ensure!(u.uid != 0, "root doesn't use sudo");
    anyhow::ensure!(is_login_user(&u), "'{name}' is not a login account");
    let own = own_sudoers_file(name);
    if on {
        if !group_members("sudo").contains(&u.name) {
            run("usermod", &["-aG", "sudo", name], 30).await?;
        }
        let tmp = own.with_extension("tmp");
        std::fs::write(
            &tmp,
            format!(
                "# Managed by TapKVM (Clients & users → Linux users). Passwordless sudo for {name}.\n{name} ALL=(ALL:ALL) NOPASSWD: ALL\n"
            ),
        )?;
        set_mode(&tmp, 0o440)?;
        if let Err(e) = run("visudo", &["-cf", tmp.to_str().unwrap()], 20).await {
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("sudo rejected the rule: {e}");
        }
        std::fs::rename(&tmp, &own)?;
    } else {
        let _ = std::fs::remove_file(&own);
        // Rules others wrote (e.g. Raspberry Pi Imager's 010_pi-nopasswd): comment
        // out this user's lines, keeping a copy, then validate the whole set.
        let mut changed: Vec<(PathBuf, String)> = vec![];
        if let Ok(d) = std::fs::read_dir(SUDOERS_D) {
            for p in d.flatten().map(|e| e.path()) {
                let Ok(text) = std::fs::read_to_string(&p) else { continue };
                let (new, n) = comment_out_user_nopasswd(&text, name);
                if n > 0 {
                    std::fs::write(&p, new)?;
                    changed.push((p, text));
                }
            }
        }
        if let Err(e) = run("visudo", &["-c"], 20).await {
            for (p, old) in &changed {
                let _ = std::fs::write(p, old);
            }
            anyhow::bail!("sudo rejected the change (reverted): {e}");
        }
    }
    let still = has_nopasswd(&all_nopasswd_rules(), name, &groups_of(name));
    anyhow::ensure!(
        still == on,
        "passwordless sudo is still {} for {name} (a rule in /etc/sudoers or a group rule; change it by hand)",
        if still { "on" } else { "off" }
    );
    Ok(json!({ "name": name, "nopasswd": on }))
}

fn set_mode(p: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
}

/// Login accounts with passwordless sudo, for the Linux users list.
pub fn nopasswd_users() -> Vec<String> {
    let rules = all_nopasswd_rules();
    passwd()
        .iter()
        .filter(|p| is_login_user(p) && p.uid != 0)
        .filter(|p| has_nopasswd(&rules, &p.name, &groups_of(&p.name)))
        .map(|p| p.name.clone())
        .collect()
}

// -------------------------------------------------------------------- probe

/// Lynis report (`key=value` lines; lists as `key[]=value`).
pub fn parse_lynis_report(text: &str) -> Value {
    let mut index = None;
    let mut ended = None;
    let mut warnings = vec![];
    let mut suggestions = 0usize;
    for l in text.lines() {
        if let Some(v) = l.strip_prefix("hardening_index=") {
            index = v.trim().parse::<u32>().ok();
        } else if let Some(v) = l.strip_prefix("report_datetime_end=") {
            ended = Some(v.trim().to_string());
        } else if let Some(v) = l.strip_prefix("warning[]=") {
            // TEST-ID|text|details|solution|
            let f: Vec<&str> = v.split('|').collect();
            warnings.push(json!({ "id": f.first().copied().unwrap_or(""), "text": f.get(1).copied().unwrap_or("") }));
        } else if l.starts_with("suggestion[]=") {
            suggestions += 1;
        }
    }
    json!({ "hardening_index": index, "finished": ended, "warnings": warnings, "suggestions": suggestions })
}

async fn installed(pkg: &str) -> bool {
    run("dpkg-query", &["-W", "-f=${Status}", pkg], 10).await.is_ok_and(|s| s.contains("install ok installed"))
}

/// Facts for the compliance checks. Each part is best effort: a failing probe
/// reports `null` (shown as "unknown") instead of failing the whole page.
pub async fn probe() -> Res {
    let sshd = crate::netd_admin::sshd_effective().await.ok();
    // Which package manager, and whether its automatic updates are on:
    // Debian/Ubuntu unattended-upgrades, Fedora's dnf-automatic timer; Arch has none.
    let pm = crate::modules::package_manager();
    let (unattended, auto_on) = match pm {
        "dnf" => {
            let timer =
                |t: &'static str| async move { run("systemctl", &["is-enabled", t], 10).await.is_ok_and(|s| s.trim() == "enabled") };
            let on =
                timer("dnf5-automatic.timer").await || timer("dnf-automatic.timer").await || timer("dnf-automatic-install.timer").await;
            (on, on)
        }
        "pacman" => (false, false),
        _ => (
            installed("unattended-upgrades").await,
            std::fs::read_to_string(AUTO_UPGRADES).map(|t| t.contains("Unattended-Upgrade \"1\"")).unwrap_or(false),
        ),
    };
    let firewall = match run("nft", &["list", "ruleset"], 10).await {
        Ok(r) => json!({ "nft": true, "has_input_filter": r.contains("hook input") }),
        Err(_) => json!({ "nft": false, "has_input_filter": Value::Null }),
    };
    let mut wifi_blocked = Value::Null;
    if let Ok(d) = std::fs::read_dir("/sys/class/rfkill") {
        for e in d.flatten() {
            let p = e.path();
            if std::fs::read_to_string(p.join("type")).map(|t| t.trim() == "wlan").unwrap_or(false) {
                let soft = std::fs::read_to_string(p.join("soft")).map(|t| t.trim() == "1").unwrap_or(false);
                let hard = std::fs::read_to_string(p.join("hard")).map(|t| t.trim() == "1").unwrap_or(false);
                wifi_blocked = json!({ "soft": soft, "hard": hard });
            }
        }
    }
    let lynis_installed = installed("lynis").await;
    let lynis = std::fs::read_to_string(LYNIS_REPORT).ok().map(|t| parse_lynis_report(&t));
    Ok(json!({
        "sshd": sshd,
        "nopasswd_users": nopasswd_users(),
        "unattended_upgrades": { "installed": unattended, "enabled": unattended && auto_on, "pm": pm },
        "firewall": firewall,
        "wifi_blocked": wifi_blocked,
        "busy": busy(),
        "lynis": { "installed": lynis_installed, "running": Path::new(LYNIS_RUNNING).exists(), "report": lynis },
    }))
}

// -------------------------------------------------------------------- fixes

const BUSY_DIR: &str = "/run/tapkvm-netd/busy";

/// Run a slow fix (package install) after replying; a marker file shows it as
/// busy on the page until it finishes. Refuses to start the same fix twice.
pub fn in_background<F>(id: &'static str, fut: F) -> Res
where
    F: std::future::Future<Output = Res> + Send + 'static,
{
    let marker = Path::new(BUSY_DIR).join(id);
    anyhow::ensure!(!marker.exists(), "already running");
    std::fs::create_dir_all(BUSY_DIR)?;
    std::fs::write(&marker, crate::db::unix_now().to_string())?;
    tokio::spawn(async move {
        if let Err(e) = fut.await {
            tracing::warn!("compliance fix {id} failed: {e}");
        }
        let _ = std::fs::remove_file(marker);
    });
    Ok(json!({ "started": true }))
}

fn busy() -> Vec<String> {
    std::fs::read_dir(BUSY_DIR).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

/// Install and turn on Debian's automatic security updates.
pub async fn enable_unattended_upgrades() -> Res {
    if !installed("unattended-upgrades").await {
        run("apt-get", &["-y", "-q", "install", "unattended-upgrades"], 900).await?;
    }
    std::fs::write(
        AUTO_UPGRADES,
        "// Managed by TapKVM (compliance page).\nAPT::Periodic::Update-Package-Lists \"1\";\nAPT::Periodic::Unattended-Upgrade \"1\";\n",
    )?;
    let _ = run("systemctl", &["enable", "--now", "unattended-upgrades"], 60).await;
    Ok(json!({ "enabled": true }))
}

/// Install Lynis from the OS repository.
pub async fn install_lynis() -> Res {
    if !installed("lynis").await {
        run("apt-get", &["-y", "-q", "install", "lynis"], 900).await?;
    }
    Ok(json!({ "installed": true }))
}

/// Start a Lynis scan in the background (several minutes on a Pi Zero). The
/// marker file shows "running" on the page; the report is read when it's done.
pub async fn start_lynis() -> Res {
    anyhow::ensure!(installed("lynis").await, "Lynis is not installed");
    anyhow::ensure!(!Path::new(LYNIS_RUNNING).exists(), "a scan is already running");
    std::fs::create_dir_all("/run/tapkvm-netd")?;
    std::fs::write(LYNIS_RUNNING, crate::db::unix_now().to_string())?;
    tokio::spawn(async {
        // --cronjob: non-interactive, no colours; nice: keep streaming smooth.
        let r = run("nice", &["-n", "15", "lynis", "audit", "system", "--quick", "--cronjob", "--no-colors"], 3600).await;
        if let Err(e) = r {
            tracing::warn!("Lynis scan failed: {e}");
        }
        let _ = std::fs::remove_file(LYNIS_RUNNING);
    });
    Ok(json!({ "started": true }))
}

/// Unblock Wi-Fi (rfkill) now and on every boot (systemd-rfkill restores the
/// saved state, so the saved state is cleared too).
pub async fn unblock_wifi() -> Res {
    let _ = run("rfkill", &["unblock", "wifi"], 10).await;
    let _ = run("nmcli", &["radio", "wifi", "on"], 10).await;
    if let Ok(d) = std::fs::read_dir("/var/lib/systemd/rfkill") {
        for e in d.flatten() {
            if e.file_name().to_string_lossy().ends_with(":wlan") {
                let _ = std::fs::write(e.path(), "0\n");
            }
        }
    }
    Ok(json!({ "unblocked": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PI: &str = "# created by Imager\nrpi ALL=(ALL) NOPASSWD: ALL\n";

    #[test]
    fn finds_nopasswd_rules_and_ignores_comments() {
        let r = nopasswd_rules(
            &format!("{PI}# bob ALL=(ALL) NOPASSWD: ALL\nDefaults !lecture\n%wheel ALL=(ALL) NOPASSWD: ALL\nalice ALL=(ALL) ALL\n"),
            "f",
        );
        assert_eq!(r.iter().map(|r| r.who.as_str()).collect::<Vec<_>>(), ["rpi", "%wheel"]);
        assert!(has_nopasswd(&r, "rpi", &[]));
        assert!(has_nopasswd(&r, "carol", &["wheel".into()]), "through a group");
        assert!(!has_nopasswd(&r, "alice", &["sudo".into()]));
    }

    #[test]
    fn turning_off_comments_out_only_that_users_lines() {
        let (t, n) = comment_out_user_nopasswd(&format!("{PI}rpi2 ALL=(ALL) NOPASSWD: ALL\n"), "rpi");
        assert_eq!(n, 1);
        assert!(t.contains("# disabled by TapKVM (passwordless sudo turned off): rpi ALL=(ALL) NOPASSWD: ALL"));
        assert!(t.lines().any(|l| l == "rpi2 ALL=(ALL) NOPASSWD: ALL"), "other users untouched");
        assert!(nopasswd_rules(&t, "f").iter().all(|r| r.who != "rpi"));
    }

    #[test]
    fn lynis_report_summary() {
        let r = parse_lynis_report(
            "report_datetime_end=2026-12-10 20:00:00\nhardening_index=63\nwarning[]=SSH-7408|Insecure SSH setting|-|-|\nsuggestion[]=BOOT-5122|x|-|-|\nsuggestion[]=AUTH-9230|y|-|-|\n",
        );
        assert_eq!(r["hardening_index"], 63);
        assert_eq!(r["warnings"][0]["id"], "SSH-7408");
        assert_eq!(r["suggestions"], 2);
    }
}
