//! Root-helper checks and fixes against a test machine (D142): system files
//! under a temporary root and every program answered by a script
//! (`netd_tools::host`), so nothing here touches the real system.
#![cfg(unix)]

use crate::netd_tools::host::script::{Script, get, machine, put};
use crate::netd_tools::host::with;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

/// Wait (up to 10 s) for a background task to reach `done`.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\npi:x:1000:1000::/home/pi:/bin/bash\ncarol:x:1002:1002::/home/carol:/bin/bash\nsvc:x:1001:1001::/:/usr/sbin/nologin\n";

/// A Debian-like system with sudo: accounts, groups, visudo and sudoers.d.
fn sudo_system(root: &Path) {
    put(root, "/etc/passwd", PASSWD);
    put(root, "/etc/group", "sudo:x:27:\nwheel:x:10:carol\n");
    put(root, "/usr/sbin/visudo", "");
    put(root, "/etc/sudoers", "root ALL=(ALL:ALL) ALL\n");
    std::fs::create_dir_all(root.join("etc/sudoers.d")).unwrap();
}

// ------------------------------------------------------------------ sudo (D111)

#[tokio::test]
async fn passwordless_sudo_is_turned_on_through_one_checked_file() {
    use crate::netd_compliance::set_sudo_nopasswd;
    let s = Script::new().on("usermod -aG sudo pi", Ok("")).on("visudo -cf", Ok("")).on("runuser -u pi", Ok(""));
    let (fk, s, root) = machine("cmp-sudo-on", s);
    sudo_system(&root);
    put(&root, "/etc/sudoers.d/tapkvm-sudo-pi", "old\n");
    let r = with(fk, set_sudo_nopasswd("pi", true)).await.unwrap();
    assert_eq!(r, json!({ "name": "pi", "nopasswd": true, "checked": "sudo" }));
    let own = root.join("etc/sudoers.d/zz-tapkvm-pi");
    assert!(get(&root, "/etc/sudoers.d/zz-tapkvm-pi").contains("pi ALL=(ALL:ALL) NOPASSWD: ALL"));
    assert_eq!(std::fs::metadata(&own).unwrap().permissions().mode() & 0o777, 0o440);
    assert!(!root.join("etc/sudoers.d/tapkvm-sudo-pi").exists(), "the old name is removed");
    assert!(!root.join("etc/sudoers.d/zz-tapkvm-pi.tmp").exists());
    assert!(s.ran("usermod -aG sudo pi"), "added to the admin group: {:?}", s.calls());
}

#[tokio::test]
async fn turning_it_off_comments_out_other_rules_and_keeps_sudo_with_a_password() {
    use crate::netd_compliance::set_sudo_nopasswd;
    let s = Script::new().on("visudo", Ok("")).on("runuser -u pi", Err("sudo: a password is required"));
    let (fk, _, root) = machine("cmp-sudo-off", s);
    sudo_system(&root);
    put(&root, "/etc/sudoers.d/zz-tapkvm-pi", &crate::netd_compliance::sudoers_text("pi", true));
    put(&root, "/etc/sudoers.d/010_pi-nopasswd", "pi ALL=(ALL) NOPASSWD: ALL\n");
    let r = with(fk, set_sudo_nopasswd("pi", false)).await.unwrap();
    assert_eq!(r["checked"], "sudo");
    assert!(!get(&root, "/etc/sudoers.d/zz-tapkvm-pi").contains("NOPASSWD"), "sudo stays, with a password");
    assert!(get(&root, "/etc/sudoers.d/010_pi-nopasswd").starts_with("# disabled by TapKVM"));
}

#[tokio::test]
async fn a_change_sudo_rejects_is_reverted() {
    use crate::netd_compliance::set_sudo_nopasswd;
    let s = Script::new().on("visudo -c", Err("parse error in 010_pi-nopasswd"));
    let (fk, _, root) = machine("cmp-sudo-revert", s);
    sudo_system(&root);
    put(&root, "/etc/sudoers.d/010_pi-nopasswd", "pi ALL=(ALL) NOPASSWD: ALL\n");
    let e = with(fk, set_sudo_nopasswd("pi", false)).await.unwrap_err().to_string();
    assert!(e.contains("sudo rejected the change (reverted)") && e.contains("parse error"), "{e}");
    assert_eq!(get(&root, "/etc/sudoers.d/010_pi-nopasswd"), "pi ALL=(ALL) NOPASSWD: ALL\n", "put back");
}

#[tokio::test]
async fn sudos_own_answer_decides_and_the_rules_are_the_fallback() {
    use crate::netd_compliance::set_sudo_nopasswd;
    // sudo still asks for a password after "on": another rule wins.
    let s = Script::new().on("usermod", Ok("")).on("visudo", Ok("")).on("runuser", Err("sudo: a password is required"));
    let (fk, _, root) = machine("cmp-sudo-wins", s);
    sudo_system(&root);
    let e = with(fk, set_sudo_nopasswd("pi", true)).await.unwrap_err().to_string();
    assert!(e.contains("passwordless sudo is still off for pi"), "{e}");
    // sudo can't be asked (no tty): the rules are read instead.
    let s = Script::new().on("usermod", Ok("")).on("visudo", Ok("")).on("runuser", Err("sudo: sorry, you must have a tty"));
    let (fk, _, root) = machine("cmp-sudo-rules", s);
    sudo_system(&root);
    assert_eq!(with(fk, set_sudo_nopasswd("pi", true)).await.unwrap()["checked"], "rules");
}

#[tokio::test]
async fn sudo_changes_are_refused_for_root_service_and_unknown_accounts() {
    use crate::netd_compliance::set_sudo_nopasswd;
    let (fk, s, root) = machine("cmp-sudo-refuse", Script::new());
    sudo_system(&root);
    with(fk.clone(), async {
        assert!(set_sudo_nopasswd("root", true).await.unwrap_err().to_string().contains("root doesn't use sudo"));
        assert!(set_sudo_nopasswd("svc", true).await.unwrap_err().to_string().contains("not a login account"));
        assert!(set_sudo_nopasswd("ghost", true).await.unwrap_err().to_string().contains("no such user 'ghost'"));
    })
    .await;
    assert!(s.calls().is_empty(), "nothing ran: {:?}", s.calls());
    // Without sudo installed nothing is granted.
    std::fs::remove_file(root.join("usr/sbin/visudo")).unwrap();
    let e = with(fk, crate::netd_compliance::grant_sudo("pi")).await.unwrap_err().to_string();
    assert!(e.contains("sudo isn't installed"), "{e}");
}

#[tokio::test]
async fn a_rule_visudo_rejects_is_never_installed() {
    let (fk, _, root) = machine("cmp-sudo-bad", Script::new().on("visudo -cf", Err("syntax error")));
    std::fs::create_dir_all(root.join("etc/sudoers.d")).unwrap();
    let p = root.join("etc/sudoers.d/zz-x");
    let e = with(fk, crate::netd_compliance::install_sudoers(&p, "x ALL=")).await.unwrap_err().to_string();
    assert!(e.contains("sudo rejected the rule: syntax error"), "{e}");
    assert!(!p.exists() && !p.with_extension("tmp").exists());
}

#[tokio::test]
async fn sudo_rights_and_rules_are_read_from_the_system() {
    use crate::netd_compliance as c;
    let s = Script::new()
        .on("sudo -n -l -U pi", Ok("User pi may run the following commands on box:\n"))
        .on("sudo -n -l -U carol", Err("User carol is not allowed to run sudo on box."))
        .on("runuser -u pi", Ok(""));
    let (fk, _, root) = machine("cmp-sudo-read", s);
    sudo_system(&root);
    put(&root, "/etc/sudoers", "root ALL=(ALL:ALL) ALL\n%wheel ALL=(ALL) NOPASSWD: ALL\n");
    put(&root, "/etc/sudoers.d/010_pi-nopasswd", "pi ALL=(ALL) NOPASSWD: ALL\n");
    put(&root, "/etc/sudoers.d/tapkvm-sudo-pi", "");
    with(fk, async {
        assert_eq!(c::sudo_group(), "sudo");
        assert_eq!(c::sudo_allowed("pi").await, Some(true));
        assert_eq!(c::sudo_allowed("carol").await, Some(false), "the answer is read from stderr too");
        assert_eq!(c::sudo_effective_nopasswd("pi").await, Some(true));
        let rules = c::all_nopasswd_rules();
        assert_eq!(rules.iter().map(|r| r.who.as_str()).collect::<Vec<_>>(), ["%wheel", "pi"]);
        assert_eq!(c::nopasswd_users(), ["pi", "carol"], "carol through %wheel, root left out");
        c::remove_own_sudoers("pi");
    })
    .await;
    assert!(!root.join("etc/sudoers.d/tapkvm-sudo-pi").exists());
    put(&root, "/etc/group", "wheel:x:10:\n");
    let (fk2, _, _) = machine("cmp-sudo-read2", Script::new());
    let fk2 = crate::netd_tools::host::Fake { root: root.clone(), ..fk2 };
    assert_eq!(with(fk2, async { c::sudo_group() }).await, "wheel", "Fedora, Arch, openSUSE");
}

#[tokio::test]
async fn turning_passwordless_sudo_off_for_everyone_keeps_accounts_without_a_password() {
    let s = Script::new().on("visudo", Ok("")).on("runuser", Err("sudo: a password is required"));
    let (fk, _, root) = machine("cmp-sudo-all-off", s);
    sudo_system(&root);
    put(&root, "/etc/sudoers.d/010_pi-nopasswd", "pi ALL=(ALL) NOPASSWD: ALL\ncarol ALL=(ALL) NOPASSWD: ALL\n");
    put(&root, "/etc/shadow", "pi:$6$s$h:19000::::::\ncarol:!:19000::::::\n");
    let m = with(fk.clone(), crate::netd_compliance::sudo_nopasswd_off()).await.unwrap()["message"].as_str().unwrap().to_string();
    assert!(m.contains("sudo now asks for the password: pi."), "{m}");
    assert!(m.contains("Left as it was: carol: it has no password"), "{m}");
    // Nothing left to change: an error that says why.
    put(&root, "/etc/sudoers.d/010_pi-nopasswd", "carol ALL=(ALL) NOPASSWD: ALL\n");
    let e = with(fk, crate::netd_compliance::sudo_nopasswd_off()).await.unwrap_err().to_string();
    assert!(e.starts_with("nothing changed: carol"), "{e}");
}

// ------------------------------------------------------------------ default passwords (D82, G18)

#[tokio::test]
async fn accounts_with_default_passwords_are_found_and_locked_only_when_safe() {
    use crate::netd_compliance as c;
    // The system's crypt is perl's: here it reports pi's password as well known.
    let s = Script::new()
        .on("sshd -T", Ok("usepam yes\n"))
        .on_fn("perl -e", |a| {
            assert!(a.last().unwrap().contains("H\tpi\t$6$s$h\n") && a.last().unwrap().contains("P\traspberry\n"), "{a:?}");
            Ok("pi\ndone\n".into())
        })
        .on("usermod -L", Ok(""));
    let (fk, s, root) = machine("cmp-default-pw", s);
    sudo_system(&root);
    put(&root, "/etc/shadow", "root:!:1::::::\npi:$6$s$h:19000::::::\nguest::19000::::::\n");
    put(&root, "/etc/passwd", &format!("{PASSWD}guest:x:1003:1003::/home/guest:/bin/bash\n"));
    let e = with(fk.clone(), c::lock_default_password_accounts()).await.unwrap_err().to_string();
    // Neither has an SSH key, so the password is their only way in.
    assert!(e.contains("nothing locked") && e.contains("pi: it has no SSH key") && e.contains("guest: it has no SSH key"), "{e}");
    assert!(!s.ran("usermod -L"));
    // The probe reports them (and the answer is cached until /etc/shadow changes).
    let p = with(fk.clone(), c::probe()).await.unwrap();
    assert_eq!(p["default_passwords"], json!({ "empty": ["guest"], "well_known": ["pi"] }));
    // sshd without PAM: a locked account couldn't use its key either.
    let s = Script::new().on("sshd -T", Ok("usepam no\n"));
    let (fk, _, root) = machine("cmp-default-pw-nopam", s);
    put(&root, "/etc/shadow", "guest::1::::::\n");
    let e = with(fk, c::lock_default_password_accounts()).await.unwrap_err().to_string();
    assert!(e.contains("doesn't use PAM"), "{e}");
    // No account with a default password.
    let (fk, _, root) = machine("cmp-default-pw-none", Script::new().on("perl", Ok("done\n")));
    put(&root, "/etc/shadow", "pi:$6$a$b:1::::::\n");
    let e = with(fk, c::lock_default_password_accounts()).await.unwrap_err().to_string();
    assert!(e.contains("no account has a default password now"), "{e}");
}

#[tokio::test]
async fn without_perl_only_empty_passwords_are_known() {
    let (fk, _, root) = machine("cmp-no-perl", Script::new().on("perl", Ok("pi\n")));
    put(&root, "/etc/shadow", "pi:$6$a$b:2::::::\nguest::2::::::\n");
    let p = with(fk, crate::netd_compliance::probe()).await.unwrap();
    assert_eq!(p["default_passwords"], json!({ "empty": ["guest"], "well_known": null }), "an unfinished check is no answer");
    let (fk, _, _) = machine("cmp-no-shadow", Script::new());
    assert_eq!(with(fk, crate::netd_compliance::probe()).await.unwrap()["default_passwords"], json!(null));
}

#[tokio::test]
async fn the_first_run_password_file_is_removed_once() {
    let (fk, _, root) = machine("cmp-first-run", Script::new());
    put(&root, crate::netd_compliance::FIRST_RUN_CREDENTIALS, "admin: x\n");
    with(fk, async {
        assert_eq!(crate::netd_compliance::remove_first_run_file().unwrap(), json!({ "removed": true }));
        assert_eq!(crate::netd_compliance::remove_first_run_file().unwrap(), json!({ "removed": false }));
    })
    .await;
}

// ------------------------------------------------------------------ packages and automatic updates (G19)

#[tokio::test]
async fn packages_are_asked_of_this_systems_package_manager() {
    use crate::netd_compliance as c;
    let s = Script::new()
        .on("dpkg-query -W -f=${Status} lynis", Ok("install ok installed"))
        .on("dpkg-query", Ok("deinstall ok config-files"))
        .on("rpm -q lynis", Ok("lynis-3.1"))
        .on("pacman -Q", Err("not found"))
        .on("apt-get", Ok(""))
        .on("pacman -R", Ok(""));
    let (mut fk, s, _) = machine("cmp-pkgs", s);
    with(fk.clone(), async {
        assert!(c::installed_pkg("lynis").await);
        assert!(!c::installed_pkg("fail2ban").await, "removed but configured is not installed");
        assert_eq!(c::install_packages(&["nftables", "fail2ban"]).await.unwrap(), json!({ "installed": ["nftables", "fail2ban"] }));
        assert_eq!(c::remove_packages(&["fail2ban"]).await.unwrap(), json!({ "removed": ["fail2ban"] }));
        assert!(c::remove_packages(&["-y"]).await.is_err());
    })
    .await;
    assert!(s.ran("apt-get -y -q -o DPkg::Lock::Timeout=300 install nftables fail2ban"));
    assert!(s.ran("apt-get -y -q -o DPkg::Lock::Timeout=300 purge fail2ban"));
    fk.pm = "dnf";
    assert!(with(fk.clone(), c::installed_pkg("lynis")).await);
    fk.pm = "pacman";
    with(fk.clone(), async {
        assert!(!c::installed_pkg("lynis").await);
        assert!(c::remove_packages(&["x"]).await.is_ok());
    })
    .await;
    fk.pm = "";
    with(fk, async {
        assert!(!c::installed_pkg("lynis").await);
        assert!(c::install_packages(&["x"]).await.unwrap_err().to_string().contains("no supported package manager"));
        assert!(c::remove_packages(&["x"]).await.unwrap_err().to_string().contains("no supported package manager"));
    })
    .await;
}

#[tokio::test]
async fn automatic_updates_are_switched_on_per_distribution() {
    use crate::netd_compliance::enable_unattended_upgrades as enable;
    // Debian: the package, apt's file and both timers (unmasked first).
    let s = Script::new().on("dpkg-query", Err("no packages found")).on("apt-get", Ok("")).on("systemctl", Ok(""));
    let (fk, s, root) = machine("cmp-auto-apt", s);
    std::fs::create_dir_all(root.join("etc/apt/apt.conf.d")).unwrap();
    assert_eq!(with(fk, enable()).await.unwrap(), json!({ "enabled": true }));
    assert!(get(&root, "/etc/apt/apt.conf.d/20auto-upgrades").contains("APT::Periodic::Unattended-Upgrade \"1\";"));
    for c in [
        "apt-get -y -q -o DPkg::Lock::Timeout=300 install unattended-upgrades",
        "systemctl unmask apt-daily.timer",
        "systemctl enable --now apt-daily-upgrade.timer",
    ] {
        assert!(s.ran(c), "{c}: {:?}", s.calls());
    }
    // A timer that can't be enabled is an error.
    let s = Script::new()
        .on("dpkg-query", Ok("install ok installed"))
        .on("systemctl enable --now apt-daily.timer", Err("masked"))
        .on("systemctl", Ok(""));
    let (fk, _, root) = machine("cmp-auto-apt-fail", s);
    std::fs::create_dir_all(root.join("etc/apt/apt.conf.d")).unwrap();
    assert!(with(fk, enable()).await.unwrap_err().to_string().contains("masked"));
    // Fedora: dnf 5's plugin, our own config for it, its timer.
    let s = Script::new().on("dnf", Ok("")).on("yum", Ok("")).on("systemctl", Ok(""));
    let (mut fk, s, root) = machine("cmp-auto-dnf5", s);
    fk.pm = "dnf";
    put(&root, "/usr/lib/systemd/system/dnf5-automatic.timer", "");
    with(fk, enable()).await.unwrap();
    assert!(get(&root, "/etc/dnf/dnf5-plugins/automatic.conf").contains("apply_updates = yes"));
    assert!(s.ran("systemctl enable --now dnf5-automatic.timer"));
    // dnf 4: the plugin's other name and timer.
    let s = Script::new().on_fn("dnf", |a| if a.contains(&"dnf5-plugin-automatic") { Err("no match".into()) } else { Ok(String::new()) });
    let s = s
        .on_fn("yum", |a| if a.contains(&"dnf5-plugin-automatic") { Err("no match".into()) } else { Ok(String::new()) })
        .on("systemctl", Ok(""));
    let (mut fk, s, _) = machine("cmp-auto-dnf4", s);
    fk.pm = "dnf";
    with(fk, enable()).await.unwrap();
    assert!(s.ran("systemctl enable --now dnf-automatic-install.timer"), "{:?}", s.calls());
    // openSUSE: only with os-update installed.
    let (mut fk, s, root) = machine("cmp-auto-zypper", Script::new().on("systemctl", Ok("")));
    fk.pm = "zypper";
    assert!(with(fk.clone(), enable()).await.unwrap_err().to_string().contains("install os-update"));
    put(&root, "/usr/lib/systemd/system/os-update.timer", "");
    with(fk, enable()).await.unwrap();
    assert!(s.ran("systemctl enable --now os-update.timer"));
    // Arch: no supported way.
    let (mut fk, _, _) = machine("cmp-auto-arch", Script::new());
    fk.pm = "pacman";
    assert!(with(fk, enable()).await.unwrap_err().to_string().contains("no supported automatic updates"));
}

// ------------------------------------------------------------------ the probe

#[tokio::test]
async fn the_probe_reports_updates_firewall_wifi_and_lynis() {
    let s = Script::new()
        .on("systemctl is-enabled apt-daily.timer", Ok("enabled\n"))
        .on("systemctl is-enabled apt-daily-upgrade.timer", Ok("masked\n"))
        .on("dpkg-query -W -f=${Status} unattended-upgrades", Ok("install ok installed"))
        .on("dpkg-query", Err("no"))
        .on("/usr/sbin/nft list tables", Ok(""))
        .on("/usr/sbin/nft list table inet tapkvm", Err("No such file"))
        .on("nft list ruleset", Ok("table inet filter {\n chain input { type filter hook input priority 0; }\n}\n"))
        .on("systemctl", Err("inactive"))
        .on("sshd", Err("no sshd"));
    let (fk, _, root) = machine("cmp-probe", s);
    put(&root, "/etc/apt/apt.conf.d/20auto-upgrades", "APT::Periodic::Unattended-Upgrade \"1\";\n");
    put(&root, "/usr/sbin/nft", "");
    put(&root, "/sys/class/rfkill/rfkill0/type", "wlan\n");
    put(&root, "/sys/class/rfkill/rfkill0/soft", "1\n");
    put(&root, "/sys/class/rfkill/rfkill0/hard", "0\n");
    put(&root, "/sys/class/rfkill/rfkill1/type", "bluetooth\n");
    put(&root, "/var/log/lynis-report.dat", "hardening_index=70\nsuggestion[]=X|y|-|-|\n");
    put(&root, "/run/tapkvm-netd/busy/hardening", "1");
    put(&root, "/run/tapkvm-netd/fix-results/listbugs", r#"{"ok":false,"error":"offline","at":1}"#);
    put(&root, "/run/tapkvm-netd/fix-results/broken", "not json");
    put(&root, crate::netd_compliance::FIRST_RUN_CREDENTIALS, "x");
    let p = with(fk, crate::netd_compliance::probe()).await.unwrap();
    assert_eq!(
        p["unattended_upgrades"],
        json!({ "installed": true, "enabled": false, "pm": "apt", "fixable": true, "timers_off": ["apt-daily-upgrade.timer"] })
    );
    assert_eq!(p["firewall"], json!({ "nft": true, "backend": "nftables", "tapkvm": false, "has_input_filter": true }));
    assert_eq!(p["wifi_blocked"], json!({ "soft": true, "hard": false }));
    assert_eq!(p["lynis"]["report"]["hardening_index"], 70);
    assert_eq!(p["lynis"]["installed"], false);
    assert_eq!(p["busy"], json!(["hardening"]));
    assert_eq!(p["fix_results"], json!({ "listbugs": { "ok": false, "error": "offline", "at": 1 } }), "unreadable results are skipped");
    assert_eq!(p["first_run_credentials"], true);
    assert_eq!(p["nopasswd_users"], json!([]));
}

#[tokio::test]
async fn the_probe_knows_each_package_managers_automatic_updates() {
    let s = Script::new()
        .on("systemctl is-enabled dnf-automatic.timer", Ok("enabled\n"))
        .on("systemctl is-enabled os-update.timer", Ok("static\n"));
    let (mut fk, _, root) = machine("cmp-probe-pm", s.on("systemctl", Err("disabled")));
    fk.pm = "dnf";
    let p = with(fk.clone(), crate::netd_compliance::probe()).await.unwrap();
    assert_eq!(p["unattended_upgrades"]["enabled"], true);
    assert_eq!(p["firewall"], json!({ "nft": false, "backend": null, "tapkvm": false, "has_input_filter": null }), "no firewall tool here");
    fk.pm = "zypper";
    let p = with(fk.clone(), crate::netd_compliance::probe()).await.unwrap();
    assert_eq!((p["unattended_upgrades"]["enabled"].clone(), p["unattended_upgrades"]["fixable"].clone()), (json!(true), json!(false)));
    put(&root, "/usr/lib/systemd/system/os-update.timer", "");
    assert_eq!(with(fk.clone(), crate::netd_compliance::probe()).await.unwrap()["unattended_upgrades"]["fixable"], true);
    fk.pm = "pacman";
    let p = with(fk, crate::netd_compliance::probe()).await.unwrap();
    assert_eq!(
        p["unattended_upgrades"],
        json!({ "installed": false, "enabled": false, "pm": "pacman", "fixable": false, "timers_off": [] })
    );
}

// ------------------------------------------------------------------ background fixes and Wi-Fi

#[tokio::test]
async fn slow_fixes_run_once_in_the_background_and_leave_their_outcome() {
    use crate::netd_compliance as c;
    let (fk, _, root) = machine("cmp-background", Script::new());
    with(fk.clone(), async {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        assert_eq!(
            c::in_background("demo", async move { rx.await.map(|_| json!({})).map_err(anyhow::Error::from) }).unwrap(),
            json!({ "started": true })
        );
        assert!(c::in_background("demo", async { Ok(json!({})) }).unwrap_err().to_string().contains("already running"));
        tx.send(()).unwrap();
        until("the first fix", || !root.join("run/tapkvm-netd/busy/demo").exists()).await;
        c::in_background("broken", async { anyhow::bail!("disk full") }).unwrap();
        until("the second fix", || {
            root.join("run/tapkvm-netd/fix-results/broken").exists() && !root.join("run/tapkvm-netd/busy/broken").exists()
        })
        .await;
    })
    .await;
    let ok: serde_json::Value = serde_json::from_str(&get(&root, "/run/tapkvm-netd/fix-results/demo")).unwrap();
    assert_eq!((ok["ok"].clone(), ok["error"].clone()), (json!(true), json!(null)));
    let bad: serde_json::Value = serde_json::from_str(&get(&root, "/run/tapkvm-netd/fix-results/broken")).unwrap();
    assert_eq!((bad["ok"].clone(), bad["error"].clone()), (json!(false), json!("disk full")));
    // At helper start a marker left by a killed fix is cleared.
    put(&root, "/run/tapkvm-netd/busy/stale", "1");
    put(&root, "/run/tapkvm-netd/lynis.running", "1");
    with(fk, async { c::clear_stale_markers() }).await;
    assert!(!root.join("run/tapkvm-netd/busy").exists() && !root.join("run/tapkvm-netd/lynis.running").exists());
}

#[tokio::test]
async fn wifi_is_unblocked_now_and_at_boot_unless_a_switch_holds_it() {
    let (fk, s, root) = machine("cmp-rfkill", Script::new().on("rfkill", Ok("")).on("nmcli", Ok("")));
    put(&root, "/var/lib/systemd/rfkill/platform-fe300000.mmc:wlan", "1\n");
    put(&root, "/var/lib/systemd/rfkill/platform-bt:bluetooth", "1\n");
    put(&root, "/sys/class/rfkill/rfkill0/type", "wlan\n");
    put(&root, "/sys/class/rfkill/rfkill0/soft", "0\n");
    assert_eq!(with(fk.clone(), crate::netd_compliance::unblock_wifi()).await.unwrap(), json!({ "unblocked": true }));
    assert_eq!(get(&root, "/var/lib/systemd/rfkill/platform-fe300000.mmc:wlan"), "0\n");
    assert_eq!(get(&root, "/var/lib/systemd/rfkill/platform-bt:bluetooth"), "1\n", "only Wi-Fi");
    assert!(s.ran("rfkill unblock wifi") && s.ran("nmcli radio wifi on"));
    put(&root, "/sys/class/rfkill/rfkill0/soft", "1\n");
    let e = with(fk, crate::netd_compliance::unblock_wifi()).await.unwrap_err().to_string();
    assert!(e.contains("Wi-Fi is still blocked (rfkill0)"), "{e}");
}

// ------------------------------------------------------------------ Lynis (D99, D101)

const SCAN_A: &str = "lynis_version=3.1.7\nhardening_index=60\nwarning[]=KRNL-5830|Reboot needed|-|-|\n";
const SCAN_B: &str = "lynis_version=3.1.7\nhardening_index=65\nsuggestion[]=SSH-7408|Harden SSH|-|-|\n";

#[tokio::test]
async fn the_lynis_page_shows_history_and_what_changed() {
    use crate::netd_compliance as c;
    let (fk, _, root) = machine("cmp-lynis-page", Script::new().on("dpkg-query", Ok("install ok installed")));
    put(&root, "/var/lib/tapkvm/lynis-reports/100.dat", SCAN_A);
    put(&root, "/var/lib/tapkvm/lynis-reports/200.dat", SCAN_B);
    put(&root, "/var/lib/tapkvm/lynis-reports/notes.txt", "ignored");
    with(fk.clone(), async {
        let r = c::lynis_report(None).await.unwrap();
        assert_eq!((r["installed"].clone(), r["official"].clone(), r["selected"].clone()), (json!(true), json!(null), json!(200)));
        assert_eq!(r["history"][0], json!({ "id": 200, "hardening": "65", "version": "3.1.7", "warnings": 0, "suggestions": 1 }));
        assert_eq!(r["history"][1]["warnings"], 1);
        assert_eq!(r["compare"]["new"][0]["id"], "SSH-7408");
        assert_eq!(r["compare"]["resolved"][0]["id"], "KRNL-5830");
        assert_eq!(r["raw"], SCAN_B);
        let first = c::lynis_report(Some(100)).await.unwrap();
        assert_eq!(first["compare"], json!(null), "nothing before the first scan");
        assert_eq!(c::lynis_delete(100).unwrap(), json!({ "deleted": 100 }));
        assert!(c::lynis_delete(100).unwrap_err().to_string().contains("no such report"));
    })
    .await;
    // Before the history existed: the system's last report.
    let (fk, _, root) = machine("cmp-lynis-old", Script::new().on("dpkg-query", Err("no")));
    put(&root, "/var/log/lynis-report.dat", SCAN_A);
    let r = with(fk, c::lynis_report(None)).await.unwrap();
    assert_eq!((r["selected"].clone(), r["installed"].clone()), (json!(null), json!(false)));
    assert_eq!(r["report"]["meta"]["hardening_index"], "60");
}

#[tokio::test]
async fn a_scan_runs_in_the_background_and_its_report_is_kept() {
    use crate::netd_compliance as c;
    let s = Script::new()
        .on("dpkg-query", Ok("install ok installed"))
        .on("nice -n 15 lynis audit system --quick --cronjob --no-colors", Ok(""));
    let (fk, s, root) = machine("cmp-lynis-scan", s);
    put(&root, "/var/log/lynis-report.dat", SCAN_B);
    put(&root, "/run/lynis.pid", "999999999\n"); // a scan killed long ago
    with(fk.clone(), async {
        assert_eq!(c::start_lynis().await.unwrap(), json!({ "started": true }));
        until("the scan", || !root.join("run/tapkvm-netd/lynis.running").exists()).await;
    })
    .await;
    assert!(s.ran("nice -n 15 lynis audit system"));
    assert!(!root.join("run/lynis.pid").exists(), "the stale lock was removed first");
    let kept = crate::netd_tools::host::with(fk.clone(), async { crate::netd_lynis::list_reports() }).await;
    assert_eq!(kept.len(), 1);
    // Already running, or not installed: refused.
    put(&root, "/run/tapkvm-netd/lynis.running", "1");
    assert!(with(fk, c::start_lynis()).await.unwrap_err().to_string().contains("already running"));
    let (fk, _, _) = machine("cmp-lynis-none", Script::new().on("dpkg-query", Err("no")));
    assert!(with(fk, c::start_lynis()).await.unwrap_err().to_string().contains("not installed"));
}

#[tokio::test]
async fn a_failed_scan_keeps_no_report_and_the_official_copy_runs_from_its_folder() {
    let s = Script::new().on("sh -c", Err("lynis: killed"));
    let (fk, s, root) = machine("cmp-lynis-official", s);
    std::fs::create_dir_all(root.join("opt/tapkvm/lynis/3.1.7/lynis")).unwrap();
    put(&root, "/opt/tapkvm/lynis/3.1.7/lynis/lynis", "#!/bin/sh\n");
    std::os::unix::fs::symlink("3.1.7", root.join("opt/tapkvm/lynis/current")).unwrap();
    with(fk.clone(), async {
        crate::netd_compliance::start_lynis().await.unwrap();
        until("the scan", || !root.join("run/tapkvm-netd/lynis.running").exists()).await;
        assert!(crate::netd_lynis::list_reports().is_empty());
    })
    .await;
    let c = s.calls();
    assert!(
        c[0].starts_with("sh -c cd '") && c[0].contains("opt/tapkvm/lynis/3.1.7/lynis' && exec nice -n 15 ./lynis audit system"),
        "{c:?}"
    );
}

#[test]
fn lynis_locks_held_by_a_live_scan_are_kept() {
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let (fk, _, root) = machine("cmp-lynis-lock", Script::new());
    put(&root, "/run/lynis.pid", "42\n");
    put(&root, "/proc/42/cmdline", "/bin/sh\0./lynis\0audit\0");
    put(&root, "/var/run/lynis.pid", "43\n");
    put(&root, "/proc/43/cmdline", "nginx\0");
    rt.block_on(with(fk, async { crate::netd_compliance::clear_stale_lynis_lock() }));
    assert!(root.join("run/lynis.pid").exists(), "Lynis still runs");
    assert!(!root.join("var/run/lynis.pid").exists(), "the number belongs to something else now");
}

#[tokio::test]
async fn installing_lynis_falls_back_to_the_distributions_package_offline() {
    let s = Script::new().on("curl", Err("could not resolve host")).on("dpkg-query", Err("no")).on("apt-get", Ok(""));
    let (fk, s, _) = machine("cmp-lynis-install", s);
    let r = with(fk, crate::netd_compliance::install_lynis()).await.unwrap();
    assert_eq!(r["installed"], true);
    assert!(r["message"].as_str().unwrap().contains("installed the distribution's Lynis (the official release failed"), "{r}");
    assert!(s.ran("apt-get -y -q -o DPkg::Lock::Timeout=300 install lynis"));
}
