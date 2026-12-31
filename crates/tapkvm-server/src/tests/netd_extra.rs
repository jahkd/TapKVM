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
        assert!(set_sudo_nopasswd("root", true).await.unwrap_err().to_string().contains("root does not use sudo"));
        assert!(set_sudo_nopasswd("svc", true).await.unwrap_err().to_string().contains("not a login account"));
        assert!(set_sudo_nopasswd("ghost", true).await.unwrap_err().to_string().contains("no such user 'ghost'"));
    })
    .await;
    assert!(s.calls().is_empty(), "nothing ran: {:?}", s.calls());
    // Without sudo installed nothing is granted.
    std::fs::remove_file(root.join("usr/sbin/visudo")).unwrap();
    let e = with(fk, crate::netd_compliance::grant_sudo("pi")).await.unwrap_err().to_string();
    assert!(e.contains("sudo is not installed"), "{e}");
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
    assert_eq!(with(fk2, async { c::sudo_group() }).await, "wheel", "Fedora, Arch");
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
    assert!(e.contains("does not use PAM"), "{e}");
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
    let p = with(fk.clone(), crate::netd_compliance::probe()).await.unwrap();
    assert_eq!(
        p["unattended_upgrades"],
        json!({ "installed": true, "enabled": false, "pm": "apt", "fixable": true, "timers_off": ["apt-daily-upgrade.timer"] })
    );
    assert_eq!(p["firewall"], json!({ "nft": true, "backend": "nftables", "tapkvm": false, "has_input_filter": true }));
    assert_eq!(p["wifi_blocked"], json!({ "soft": true, "hard": false, "chosen": false }));
    // The same radio, off because the owner installed with --no-wifi (D200). The last line counts.
    for (env, chosen) in [("WIFI=0\n", true), ("WIFI=0\nWIFI=1\n", false), ("# WIFI=0\n", false)] {
        put(&root, "/etc/tapkvm/install.env", env);
        let p = with(fk.clone(), crate::netd_compliance::probe()).await.unwrap();
        assert_eq!(p["wifi_blocked"]["chosen"], chosen, "{env:?}");
    }
    assert_eq!(p["lynis"]["report"]["hardening_index"], 70);
    assert_eq!(p["lynis"]["installed"], false);
    assert_eq!(p["busy"], json!(["hardening"]));
    assert_eq!(p["fix_results"], json!({ "listbugs": { "ok": false, "error": "offline", "at": 1 } }), "unreadable results are skipped");
    assert_eq!(p["first_run_credentials"], true);
    assert_eq!(p["nopasswd_users"], json!([]));
}

#[tokio::test]
async fn the_probe_knows_each_package_managers_automatic_updates() {
    let s = Script::new().on("systemctl is-enabled dnf-automatic.timer", Ok("enabled\n"));
    let (mut fk, _, _) = machine("cmp-probe-pm", s.on("systemctl", Err("disabled")));
    fk.pm = "dnf";
    let p = with(fk.clone(), crate::netd_compliance::probe()).await.unwrap();
    assert_eq!(p["unattended_upgrades"]["enabled"], true);
    assert_eq!(p["firewall"], json!({ "nft": false, "backend": null, "tapkvm": false, "has_input_filter": null }), "no firewall tool here");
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

#[tokio::test]
async fn the_official_lynis_is_installed_only_with_cisofys_signature() {
    use crate::netd_lynis::{CISOFY_FPR, installed_version, update};
    let fetch = |a: &[&str]| -> Result<String, String> {
        let i = a.iter().position(|x| *x == "-o").unwrap();
        let body = if a[i + 2].contains("/tags") { r#"[{"name":"3.1.8"},{"name":"3.1.7"}]"# } else { "bytes" };
        std::fs::write(a[i + 1], body).unwrap();
        Ok(String::new())
    };
    let unpack = |a: &[&str]| -> Result<String, String> {
        let stage = Path::new(a[3]).join("lynis");
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("lynis"), "#!/bin/sh\n").unwrap();
        Ok(String::new())
    };
    let good = format!("[GNUPG:] VALIDSIG 3E82FB7C68F57341349ED2C17A9A1D9D5B27C6D3 2025-10-22 1 0 4 0 1 10 00 {CISOFY_FPR}\n");
    let s = Script::new().on_fn("curl", fetch).on("gpgv", Ok(good.as_str())).on_fn("tar", unpack).on("chmod", Ok(""));
    let (fk, s, root) = machine("lynis-official", s);
    // An installed 3.1.7 stays as the previous version; anything older goes.
    put(&root, "/opt/tapkvm/lynis/3.1.7/lynis/lynis", "");
    put(&root, "/opt/tapkvm/lynis/3.1.6/lynis/lynis", "");
    std::os::unix::fs::symlink("3.1.7", root.join("opt/tapkvm/lynis/current")).unwrap();
    with(fk.clone(), async {
        assert_eq!(update(false).await.unwrap(), "updated Lynis 3.1.7 → 3.1.8 (signature checked)");
        assert_eq!(installed_version().as_deref(), Some("3.1.8"));
        assert_eq!(update(false).await.unwrap(), "Lynis 3.1.8 is the newest release");
    })
    .await;
    assert!(root.join("opt/tapkvm/lynis/3.1.7").is_dir() && !root.join("opt/tapkvm/lynis/3.1.6").exists());
    assert!(!root.join("opt/tapkvm/lynis/.work").exists(), "the work folder is removed");
    assert!(
        s.ran("curl -fsSL --proto =https --tlsv1.2")
            && s.calls().iter().any(|c| c.ends_with("https://downloads.cisofy.com/lynis/lynis-3.1.8.tar.gz.asc"))
    );
    // A signature by any other key: not installed.
    let s = Script::new().on_fn("curl", fetch).on("gpgv", Ok("[GNUPG:] BADSIG 7A9A1D9D5B27C6D3 CISOfy\n"));
    let (fk, _, root) = machine("lynis-forged", s);
    let e = with(fk, update(true)).await.unwrap_err().to_string();
    assert!(e.contains("is not signed by CISOfy"), "{e}");
    assert!(!root.join("opt/tapkvm/lynis/current").exists());
    // A signed archive with an unexpected layout.
    let s = Script::new().on_fn("curl", fetch).on("gpgv", Ok(good.as_str())).on("tar", Ok(""));
    let (fk, _, _) = machine("lynis-layout", s);
    assert!(with(fk, update(true)).await.unwrap_err().to_string().contains("unexpected layout"));
    // Not installed and not asked to: nothing is downloaded.
    let (fk, s, _) = machine("lynis-absent", Script::new().on("dpkg-query", Err("no")));
    assert_eq!(with(fk, update(false)).await.unwrap(), "Lynis is not installed: nothing to update");
    assert!(!s.ran("curl"));
}

#[tokio::test]
async fn only_the_newest_twenty_reports_are_kept() {
    let (fk, _, root) = machine("lynis-keep", Script::new());
    for i in 1..=21 {
        put(&root, &format!("/var/lib/tapkvm/lynis-reports/{i}.dat"), "x");
    }
    put(&root, "/var/log/lynis-report.dat", SCAN_A);
    let kept = with(fk, async {
        crate::netd_lynis::keep_report(&crate::netd_tools::host::path("/var/log/lynis-report.dat")).unwrap();
        crate::netd_lynis::list_reports()
    })
    .await;
    assert_eq!(kept.len(), 20);
    assert!(kept[0] > 1_700_000_000, "the new scan is the newest: {kept:?}");
    assert!(!kept.contains(&1) && !kept.contains(&2), "the two oldest went");
    let newest = root.join(format!("var/lib/tapkvm/lynis-reports/{}.dat", kept[0]));
    assert_eq!(std::fs::metadata(newest).unwrap().permissions().mode() & 0o777, 0o600);
}

// ------------------------------------------------------------------ firewall (D84, G9, G10)

fn plan(port: u16) -> crate::firewall::Plan {
    crate::firewall::Plan {
        auto: vec![crate::firewall::Rule { port, proto: "tcp".into(), from: String::new(), note: "web".into() }],
        ssh_port: 22,
        ..Default::default()
    }
}

/// One test for everything that changes the helper's firewall state (it is
/// one per process), in order.
#[tokio::test]
async fn the_firewall_is_applied_confirmed_undone_and_restored() {
    use crate::netd_firewall::*;
    let fed: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let f2 = fed.clone();
    let s = Script::new()
        .on("/usr/sbin/nft list tables", Ok(""))
        .on("/usr/sbin/nft list table inet tapkvm", Ok(""))
        .on_fn("/usr/sbin/nft -f -", move |a| {
            f2.lock().unwrap().push(a[2].to_string());
            Ok(String::new())
        })
        .on("systemctl is-active firewalld", Err("inactive"))
        .on("systemctl is-active ufw", Ok("active\n"));
    let (fk, _, root) = machine("fw-nft", s);
    put(&root, "/usr/sbin/nft", "");
    with(fk.clone(), async {
        // Nothing waiting: a confirmation is refused (the server then doesn't store the change).
        assert!(confirm().is_err());
        let st = status().await.unwrap();
        assert_eq!((st["backend"].clone(), st["active"].clone(), st["other"].clone()), (json!("nftables"), json!(true), json!(["ufw"])));

        // The server following its settings: kept at once, saved for the next boot.
        let r = apply(true, plan(443), plan(443), 0).await.unwrap();
        assert_eq!((r["applied"].clone(), r["confirm_secs"].clone()), (json!(true), json!(0)));
        assert!(fed.lock().unwrap()[0].contains("table inet tapkvm {"), "the ruleset goes to nft on standard input");
        assert_eq!(saved().unwrap().full, plan(443));
        assert_eq!(settled().unwrap().wanted, plan(443));

        // A person's change that nobody confirms is undone.
        apply(true, plan(8443), plan(8443), 1).await.unwrap();
        assert!(settled().is_none(), "waiting for a confirmation");
        assert_eq!(status().await.unwrap()["pending_secs"], 1);
        until("the undo", || settled().is_some()).await;
        assert_eq!(settled().unwrap().full, plan(443), "back to what was there");
        let n = fed.lock().unwrap().len();
        assert_eq!(n, 3, "applied, changed, put back");
        assert!(fed.lock().unwrap()[2].contains("443") && !fed.lock().unwrap()[2].contains("8443"));

        // Confirmed in time: kept and saved; turning it off removes our table.
        apply(false, plan(443), plan(443), 60).await.unwrap();
        assert_eq!(confirm().unwrap(), json!({ "confirmed": true }));
        assert!(!saved().unwrap().enabled);
        assert_eq!(fed.lock().unwrap().last().unwrap(), &crate::firewall::removal());
        assert!(needs_refresh(&Applied { enabled: true, wanted: plan(1), full: plan(1) }, &plan(2)));

        // At helper start: nothing restored when it was off, refreshed when on.
        restore(async |p| p).await;
        assert_eq!(fed.lock().unwrap().len(), 4);
        put(&root, SAVED, &serde_json::to_string(&Applied { enabled: true, wanted: plan(443), full: plan(443) }).unwrap());
        restore(async |mut p| {
            p.ssh_port = 2222;
            p
        })
        .await;
        assert_eq!(settled().unwrap().full.ssh_port, 2222, "sshd moved while the helper was down");
    })
    .await;

    // nft refusing the rules: an error, and nothing recorded as applied.
    let s = Script::new().on("/usr/sbin/nft list tables", Ok("")).on("/usr/sbin/nft -f -", Err("syntax error, line 3"));
    let (fk, _, root) = machine("fw-nft-refuses", s);
    put(&root, "/usr/sbin/nft", "");
    let e = with(fk, apply(true, plan(80), plan(80), 0)).await.unwrap_err().to_string();
    assert!(e.contains("refused the rules: syntax error, line 3"), "{e}");

    // iptables where the kernel has no nftables: chain first, then the jump.
    let s = Script::new()
        .on("/usr/sbin/iptables -w -S INPUT", Ok(""))
        .on("/usr/sbin/iptables-restore -w --noflush", Ok(""))
        .on("/usr/sbin/iptables -w -C INPUT -j TapKVM-INPUT", Err("no rule"))
        .on("/usr/sbin/iptables -w -I INPUT 1 -j TapKVM-INPUT", Ok(""))
        .on("/usr/sbin/ip6tables -w -S INPUT", Err("no IPv6"))
        .on("/usr/sbin/iptables -w", Ok(""));
    let (fk, s, root) = machine("fw-iptables", s);
    for t in ["iptables", "iptables-restore", "ip6tables", "ip6tables-restore"] {
        put(&root, &format!("/usr/sbin/{t}"), "");
    }
    with(fk, async {
        assert_eq!(backend().await, Some(Backend::Iptables));
        apply(true, plan(443), plan(443), 0).await.unwrap();
        assert!(!active().await, "the jump check is scripted to fail");
        apply(false, plan(443), plan(443), 0).await.unwrap();
    })
    .await;
    let c = s.calls();
    let pos = |p: &str| c.iter().position(|x| x.starts_with(p)).unwrap_or_else(|| panic!("{p}: {c:?}"));
    assert!(pos("/usr/sbin/iptables-restore") < pos("/usr/sbin/iptables -w -I INPUT 1"), "never a half-filled filter");
    assert!(c.iter().any(|x| x.contains("*filter")), "the script on standard input");
    for p in ["/usr/sbin/iptables -w -D INPUT", "/usr/sbin/iptables -w -F TapKVM-INPUT", "/usr/sbin/iptables -w -X TapKVM-INPUT"] {
        pos(p);
    }
    assert!(!c.iter().any(|x| x.starts_with("/usr/sbin/ip6tables-restore")), "no IPv6 here");

    // No firewall tool: turning it on is refused, off is fine.
    let (fk, _, _) = machine("fw-none", Script::new());
    with(fk, async {
        assert!(apply(true, plan(1), plan(1), 0).await.unwrap_err().to_string().contains("no firewall tool"));
        assert!(!active().await);
        apply(false, plan(1), plan(1), 0).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn other_firewall_managers_are_asked_and_opened() {
    use crate::netd_firewall::{others_blocking, others_open};
    let ports = vec![(443u16, "tcp".to_string()), (8443, "tcp".to_string())];
    let ufw = "Status: active\nDefault: deny (incoming)\n\nTo  Action  From\n443/tcp  ALLOW IN  Anywhere\n";
    let s = Script::new()
        .on("systemctl is-active firewalld", Err("inactive"))
        .on("systemctl is-active ufw", Ok("active"))
        .on("ufw status verbose", Ok(ufw))
        .on("ufw allow", Ok(""));
    let (fk, s, _) = machine("fw-ufw", s);
    with(fk, async {
        assert_eq!(others_blocking(&ports).await.unwrap(), json!({ "manager": "ufw", "blocked": [{ "port": 8443, "proto": "tcp" }] }));
        assert_eq!(others_open(&ports[1..]).await.unwrap()["message"], "opened in ufw: 8443/tcp");
        assert!(others_open(&[(0, "tcp".into())]).await.unwrap_err().to_string().contains("bad port"));
    })
    .await;
    assert!(s.ran("ufw allow 8443/tcp"));
    let s = Script::new()
        .on("systemctl is-active firewalld", Ok("active"))
        .on("systemctl is-active ufw", Err("inactive"))
        .on("firewall-cmd --query-port 443/tcp", Ok("no"))
        .on("firewall-cmd --query-service https", Ok("yes"))
        .on("firewall-cmd --query-port", Ok("no"))
        .on("firewall-cmd --permanent --add-port", Ok("success"))
        .on("firewall-cmd --reload", Ok("success"));
    let (fk, s, _) = machine("fw-firewalld", s);
    with(fk, async {
        assert_eq!(
            others_blocking(&ports).await.unwrap()["blocked"],
            json!([{ "port": 8443, "proto": "tcp" }]),
            "https is open as a service"
        );
        assert_eq!(others_open(&ports).await.unwrap()["message"], "opened in firewalld: 443/tcp, 8443/tcp");
    })
    .await;
    assert!(s.ran("firewall-cmd --permanent --add-port 8443/tcp") && s.ran("firewall-cmd --reload"));
    let (fk, _, _) = machine("fw-no-other", Script::new());
    with(fk, async {
        assert_eq!(others_blocking(&ports).await.unwrap(), json!({ "manager": null, "blocked": [] }));
        assert!(others_open(&ports).await.unwrap_err().to_string().contains("no other firewall manager"));
    })
    .await;
}

// ------------------------------------------------------------------ hardening (D102, D119)

const SSHD_HARD: &str = "x11forwarding no\nallowagentforwarding no\nallowtcpforwarding no\nmaxauthtries 3\nloglevel VERBOSE\nclientaliveinterval 300\nclientalivecountmax 2\ntcpkeepalive no\nport 22\n";

#[tokio::test]
async fn the_hardening_probe_reads_each_item_exactly() {
    use crate::netd_hardening::*;
    let s = Script::new()
        .on("sshd -T", Ok(SSHD_HARD))
        .on("systemctl is-active --quiet fail2ban", Ok(""))
        .on("systemctl is-active --quiet auditd", Err("inactive"))
        .on("dpkg-query -W -f=${Status} needrestart", Ok("install ok installed"))
        .on("dpkg-query", Err("no"))
        .on("nft --version", Ok("nftables v1.0.9"));
    let (fk, _, root) = machine("hard-probe", s);
    put(&root, "/proc/sys/kernel/kptr_restrict", "2\n");
    put(&root, "/proc/sys/kernel/dmesg_restrict", "1\n");
    put(&root, MODPROBE_FILE, &modprobe_text());
    put(&root, "/proc/modules", "sctp 409600 0 - Live 0x0\nbrcmfmac 1 0 - Live 0x0\n");
    put(&root, "/etc/issue", BANNER);
    put(&root, "/etc/issue.net", BANNER);
    put(&root, "/etc/login.defs", "UMASK 077\n");
    put(&root, FAIL2BAN_FILE, "x");
    put(&root, JAIL_LOCAL, "# x");
    put(&root, crate::netd_tools::NEEDRESTART_CONF, "x");
    put(&root, "/run/reboot-required", "");
    let p = with(fk.clone(), probe()).await;
    assert_eq!(p["ssh_harden"], true);
    assert_eq!(p["sysctl_harden"], true, "keys this kernel lacks don't count");
    assert_eq!((p["protocols_off"].clone(), p["protocols_loaded"].clone()), (json!(false), json!(["sctp"])), "loaded before the fix");
    assert_eq!((p["login_banner"].clone(), p["umask_strict"].clone()), (json!(true), json!(true)));
    assert_eq!((p["fail2ban_on"].clone(), p["auditd_on"].clone()), (json!(true), json!(false)));
    assert_eq!(
        (p["needrestart_on"].clone(), p["listbugs_on"].clone(), p["pam_tmpdir_on"].clone()),
        (json!(true), json!(false), json!(false))
    );
    assert_eq!((p["unsupported"].clone(), p["reboot_needed"].clone(), p["nft"].clone()), (json!([]), json!(true), json!(true)));
    assert!(with(fk.clone(), async { blocked_now("sctp") }).await);
    // A kernel whose modules are gone (upgraded underneath) needs a reboot too.
    std::fs::remove_file(root.join("run/reboot-required")).unwrap();
    put(&root, "/proc/sys/kernel/osrelease", "6.1.0\n");
    std::fs::create_dir_all(root.join("lib/modules/6.6.0")).unwrap();
    assert_eq!(with(fk.clone(), probe()).await["reboot_needed"], true);
    std::fs::create_dir_all(root.join("lib/modules/6.1.0")).unwrap();
    put(&root, "/proc/sys/kernel/kptr_restrict", "0\n");
    let p = with(fk, probe()).await;
    assert_eq!((p["reboot_needed"].clone(), p["sysctl_harden"].clone()), (json!(false), json!(false)));
    // On Fedora the Debian-only tools are null and listed as unsupported.
    let (mut fk, _, _) = machine("hard-probe-dnf", Script::new());
    fk.pm = "dnf";
    let p = with(fk, probe()).await;
    assert_eq!((p["listbugs_on"].clone(), p["pam_tmpdir_on"].clone(), p["ssh_harden"].clone()), (json!(null), json!(null), json!(null)));
    assert_eq!(p["unsupported"], json!(["listbugs_on", "pam_tmpdir_on"]));
}

#[tokio::test]
async fn ssh_hardening_is_undone_when_sshd_rejects_or_ignores_it() {
    use crate::netd_hardening::{SSH_FILE, apply};
    // sshd -t fails: the earlier file is put back.
    let (fk, _, root) = machine("hard-ssh-bad", Script::new().on("sshd -t", Err("Bad configuration option")));
    put(&root, SSH_FILE, "# mine\n");
    let e = with(fk.clone(), apply("ssh_harden")).await.unwrap_err().to_string();
    assert!(e.contains("sshd rejected the settings, nothing changed: Bad configuration option"), "{e}");
    assert_eq!(get(&root, SSH_FILE), "# mine\n");
    std::fs::remove_file(root.join(SSH_FILE.trim_start_matches('/'))).unwrap();
    assert!(with(fk, apply("ssh_harden")).await.is_err());
    assert!(!root.join(SSH_FILE.trim_start_matches('/')).exists(), "no file before, none after");
    // sshd doesn't read sshd_config.d: the file is removed again.
    let (fk, _, root) = machine("hard-ssh-ignored", Script::new().on("sshd -t", Ok("")).on("sshd -T", Ok("x11forwarding yes\n")));
    let e = with(fk, apply("ssh_harden")).await.unwrap_err().to_string();
    assert!(e.contains("does not read /etc/ssh/sshd_config.d"), "{e}");
    assert!(!root.join(SSH_FILE.trim_start_matches('/')).exists());
}

#[tokio::test]
async fn each_hardening_item_writes_its_own_file() {
    use crate::netd_hardening::*;
    let s = Script::new()
        .on("sysctl -e -q -p", Ok(""))
        .on("modprobe -r", Err("in use"))
        .on("dpkg-query", Err("no"))
        .on("apt-get", Ok(""))
        .on("nft --version", Ok("v1"))
        .on("systemctl", Ok(""))
        .on("augenrules", Ok(""));
    let (fk, s, root) = machine("hard-apply", s);
    put(&root, "/etc/issue", "Debian GNU/Linux 13\n");
    put(&root, "/etc/login.defs", "UMASK\t\t022\n");
    put(&root, crate::netd_tools::NEEDRESTART_CONF, &crate::netd_tools::needrestart_text("a"));
    with(fk.clone(), async {
        assert!(apply("sysctl_harden").await.unwrap().contains("kernel settings"));
        assert!(apply("protocols_off").await.unwrap().contains("blocked"), "a module in use doesn't fail the item");
        apply("login_banner").await.unwrap();
        apply("login_banner").await.unwrap();
        apply("umask_strict").await.unwrap();
        assert!(apply("fail2ban_on").await.unwrap().starts_with("fail2ban on"));
        assert!(apply("needrestart_on").await.unwrap().starts_with("needrestart on"));
        assert!(apply("listbugs_on").await.unwrap().starts_with("apt-listbugs on"));
        assert!(apply("nothing").await.unwrap_err().to_string().contains("unknown hardening item 'nothing'"));
    })
    .await;
    assert_eq!(get(&root, SYSCTL_FILE), sysctl_text());
    assert_eq!(get(&root, MODPROBE_FILE), modprobe_text());
    assert_eq!(get(&root, "/etc/issue"), BANNER);
    assert_eq!(get(&root, "/etc/issue.tapkvm-orig"), "Debian GNU/Linux 13\n", "the first original is kept, once");
    assert_eq!(get(&root, "/etc/issue.net"), BANNER);
    assert!(!root.join("etc/issue.net.tapkvm-orig").exists(), "nothing there to keep");
    assert_eq!(umask_of(&get(&root, "/etc/login.defs")).as_deref(), Some("027"));
    assert!(get(&root, FAIL2BAN_FILE).contains("banaction = nftables-multiport"));
    assert_eq!(crate::netd_tools::needrestart_mode_of(&get(&root, crate::netd_tools::NEEDRESTART_CONF)), "a", "the admin's mode is kept");
    assert_eq!(std::fs::metadata(root.join("etc/sysctl.d/90-tapkvm-hardening.conf")).unwrap().permissions().mode() & 0o777, 0o644);
    let c = s.calls();
    assert!(c.iter().any(|x| x.starts_with("sysctl -e -q -p ") && x.ends_with("etc/sysctl.d/90-tapkvm-hardening.conf")), "{c:?}");
    for want in [
        "modprobe -r tipc",
        "apt-get -y -q -o DPkg::Lock::Timeout=300 install fail2ban",
        "systemctl restart fail2ban",
        "apt-get -y -q -o DPkg::Lock::Timeout=300 install apt-listbugs",
    ] {
        assert!(s.ran(want), "{want}: {c:?}");
    }
    // auditd on Fedora is the "audit" package; login.defs must exist for the umask.
    let s = Script::new()
        .on("rpm", Err("not installed"))
        .on("dnf", Ok(""))
        .on("yum", Ok(""))
        .on("systemctl", Ok(""))
        .on("augenrules", Err("no"));
    let (mut fk, s, root) = machine("hard-audit", s);
    fk.pm = "dnf";
    with(fk.clone(), async {
        assert!(apply("auditd_on").await.unwrap().starts_with("auditd on"));
        assert!(apply("umask_strict").await.is_err(), "no login.defs");
        assert!(apply("listbugs_on").await.unwrap_err().to_string().contains("is not available for this system (dnf)"));
    })
    .await;
    assert!(s.calls().iter().any(|c| c.ends_with("install audit")), "{:?}", s.calls());
    assert!(get(&root, AUDIT_FILE).contains("-w /etc/sudoers -p wa -k tapkvm-sudo"));
}

#[tokio::test]
async fn pam_tmpdir_must_end_up_in_the_session_stack() {
    use crate::netd_hardening::apply;
    let (fk, _, root) = machine("hard-pam", Script::new());
    let r2 = root.clone();
    let s = Script::new().on("dpkg-query", Ok("install ok installed")).on_fn("pam-auth-update --enable tmpdir", move |_| {
        put(&r2, "/etc/pam.d/common-session", "# comment pam_tmpdir.so\nsession optional pam_tmpdir.so\n");
        Ok(String::new())
    });
    let fk = crate::netd_tools::host::Fake { runner: std::sync::Arc::new(s), ..fk };
    assert!(with(fk.clone(), apply("pam_tmpdir_on")).await.unwrap().starts_with("libpam-tmpdir on"));
    assert!(with(fk, async { crate::netd_tools::pam_tmpdir_active() }).await);
    // pam-auth-update ran but the module still isn't there.
    let (fk, _, _) = machine("hard-pam-missing", Script::new().on("dpkg-query", Ok("install ok installed")).on("pam-auth-update", Ok("")));
    let e = with(fk, apply("pam_tmpdir_on")).await.unwrap_err().to_string();
    assert!(e.contains("not in the PAM session stack"), "{e}");
}

#[tokio::test]
async fn only_items_that_drifted_are_applied_again() {
    use crate::netd_hardening::{BANNER, reapply_drifted};
    let s = Script::new().on("sshd", Err("no sshd")).on("systemctl", Err("inactive")).on("dpkg-query", Err("no")).on("nft", Err("no"));
    let (fk, _, root) = machine("hard-drift", s);
    put(&root, "/etc/login.defs", "UMASK 027\n");
    put(&root, "/etc/issue", "replaced by an upgrade\n");
    let applied = vec!["login_banner".to_string(), "umask_strict".into(), "bogus".into(), "sysctl_harden".into()];
    let r = with(fk, reapply_drifted(&applied)).await;
    let ids: Vec<&str> = r.as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["login_banner"], "umask is in place, unknown ids are skipped, sysctl is fine on this kernel: {r}");
    assert_eq!(r[0]["ok"], true);
    assert_eq!(get(&root, "/etc/issue"), BANNER);
}

// ------------------------------------------------------------------ tools (D119)

#[tokio::test]
async fn the_tools_page_shows_each_tool_and_its_facts() {
    let s = Script::new()
        .on("dpkg-query -W -f=${Status} fail2ban", Ok("install ok installed"))
        .on("dpkg-query -W -f=${Status} needrestart", Ok("install ok installed"))
        .on("dpkg-query -W -f=${Status} libpam-tmpdir", Ok("install ok installed"))
        .on("dpkg-query", Err("no"))
        .on("systemctl is-active fail2ban", Ok("active"));
    let (fk, _, root) = machine("tools-status", s);
    put(&root, crate::netd_hardening::FAIL2BAN_FILE, "x");
    put(&root, crate::netd_tools::NEEDRESTART_CONF, &crate::netd_tools::needrestart_text("a"));
    put(&root, "/etc/pam.d/common-session", "session optional pam_tmpdir.so\n");
    put(&root, "/proc/meminfo", "MemTotal:         512000 kB\nMemFree: 1 kB\n");
    put(&root, "/run/tapkvm-netd/busy/hardening", "1");
    let v = with(fk, crate::netd_tools::status()).await.unwrap();
    assert_eq!(
        v["tools"]["fail2ban"],
        json!({ "supported": true, "installed": true, "package": "fail2ban", "hardening": "fail2ban_on", "active": true, "managed": true })
    );
    assert_eq!((v["tools"]["needrestart"]["mode"].clone(), v["tools"]["needrestart"]["managed"].clone()), (json!("a"), json!(true)));
    assert_eq!(v["tools"]["libpam-tmpdir"]["active"], true);
    assert_eq!(v["tools"]["apt-listbugs"]["installed"], false);
    assert_eq!(
        (v["pm"].clone(), v["mem_mb"].clone(), v["busy"].clone(), v["needrestart_last"].clone()),
        (json!("apt"), json!(500), json!(true), json!(null))
    );
}

#[tokio::test]
async fn tools_are_removed_with_their_files_and_only_if_known_here() {
    use crate::netd_tools::remove;
    let s = Script::new()
        .on("dpkg-query -W -f=${Status} fail2ban", Ok("install ok installed"))
        .on("dpkg-query", Err("no"))
        .on("systemctl disable --now fail2ban", Ok(""))
        .on("apt-get", Ok(""));
    let (fk, s, root) = machine("tools-remove", s);
    put(&root, crate::netd_hardening::FAIL2BAN_FILE, "x");
    put(&root, crate::netd_tools::NEEDRESTART_CONF, "x");
    put(&root, "/run/tapkvm-netd/listbugs.json", "{}");
    with(fk.clone(), async {
        assert_eq!(remove("fail2ban").await.unwrap(), json!({ "removed": "fail2ban" }));
        remove("needrestart").await.unwrap();
        remove("apt-listbugs").await.unwrap();
        assert!(remove("nmap").await.unwrap_err().to_string().contains("unknown tool"));
    })
    .await;
    assert!(s.ran("systemctl disable --now fail2ban") && s.ran("apt-get -y -q -o DPkg::Lock::Timeout=300 purge fail2ban"));
    assert_eq!(s.calls().iter().filter(|c| c.starts_with("apt-get")).count(), 1, "only what is installed is purged");
    for f in [crate::netd_hardening::FAIL2BAN_FILE, crate::netd_tools::NEEDRESTART_CONF, "/run/tapkvm-netd/listbugs.json"] {
        assert!(!root.join(f.trim_start_matches('/')).exists(), "{f}");
    }
    let (mut fk, _, _) = machine("tools-remove-arch", Script::new());
    fk.pm = "pacman";
    assert!(with(fk, remove("needrestart")).await.unwrap_err().to_string().contains("is not available on this system"));
}

/// The last list of needrestart goes with it. The security checks do not
/// ask for service restarts that no page can show.
#[tokio::test]
async fn the_kept_needrestart_list_goes_with_the_tool() {
    use crate::netd_tools::*;
    let cache = "/run/tapkvm-netd/needrestart.json";
    let list = |age: i64| json!({ "installed": true, "checked": crate::db::unix_now() - age, "services": [{ "name": "cron.service" }] });
    let (fk, _, root) = machine("tools-nr-cache", Script::new().on("dpkg-query", Err("no")));
    with(fk, async {
        put(&root, cache, &list(60).to_string());
        assert!(!needrestart_cached().is_null());
        remove("needrestart").await.unwrap();
        assert_eq!(needrestart_cached(), json!(null), "removed here");
        // Removed in a terminal: the next look sees it.
        put(&root, cache, &list(86400).to_string());
        assert_eq!(needrestart_status().await.unwrap(), json!({ "installed": false }));
        assert_eq!(needrestart_cached(), json!(null), "removed by hand");
    })
    .await;
}

#[tokio::test]
async fn fail2ban_jails_bans_and_limits() {
    use crate::netd_tools::*;
    let list = "Status\n|- Number of jail:\t2\n`- Jail list:\tsshd, bad jail\n";
    let jail = "Status for the jail: sshd\n|- Filter\n|  |- Currently failed:\t1\n`- Actions\n   |- Currently banned:\t1\n   |- Total banned:\t3\n   `- Banned IP list:\t203.0.113.7\n";
    let s = Script::new()
        .on("dpkg-query", Ok("install ok installed"))
        .on("systemctl is-active fail2ban", Ok("active"))
        .on("fail2ban-client status sshd", Ok(jail))
        .on("fail2ban-client status", Ok(list))
        .on("fail2ban-client set sshd unbanip 203.0.113.7", Ok("1"))
        .on("nft --version", Err("no nft"))
        .on("fail2ban-client reload", Ok(""));
    let (fk, s, root) = machine("tools-f2b", s);
    with(fk, async {
        let st = fail2ban_status().await.unwrap();
        assert_eq!((st["installed"].clone(), st["active"].clone(), st["managed"].clone()), (json!(true), json!(true), json!(false)));
        assert_eq!(st["jails"].as_array().unwrap().len(), 1, "a jail name with a space is never asked about");
        assert_eq!(st["jails"][0]["banned"], json!(["203.0.113.7"]));
        assert_eq!(fail2ban_unban("sshd", "203.0.113.7").await.unwrap(), json!({ "unbanned": "203.0.113.7", "jail": "sshd" }));
        assert!(fail2ban_unban("ss hd", "1.2.3.4").await.is_err());
        assert!(fail2ban_unban("sshd", "evil").await.unwrap_err().to_string().contains("not an IP address"));
        let f = F2b { maxretry: 3, ..Default::default() };
        assert_eq!(fail2ban_settings(&f).await.unwrap()["limits"]["maxretry"], 3);
        assert!(fail2ban_settings(&F2b { maxretry: 1, ..Default::default() }).await.is_err());
    })
    .await;
    assert!(
        get(&root, crate::netd_hardening::FAIL2BAN_FILE).contains("maxretry = 3\n")
            && get(&root, crate::netd_hardening::FAIL2BAN_FILE).contains("iptables-multiport")
    );
    assert!(s.ran("fail2ban-client reload"));
    // Not installed, or installed but stopped.
    let (fk, _, root) = machine("tools-f2b-off", Script::new().on("dpkg-query", Err("no")));
    put(&root, crate::netd_hardening::FAIL2BAN_FILE, "[DEFAULT]\nmaxretry = 7\n");
    with(fk, async {
        let st = fail2ban_status().await.unwrap();
        assert_eq!((st["installed"].clone(), st["limits"]["maxretry"].clone()), (json!(false), json!(7)));
        assert!(fail2ban_settings(&F2b::default()).await.unwrap_err().to_string().contains("is not installed"));
    })
    .await;
    let (fk, _, _) =
        machine("tools-f2b-stopped", Script::new().on("dpkg-query", Ok("install ok installed")).on("systemctl", Err("inactive")));
    let st = with(fk, fail2ban_status()).await.unwrap();
    assert_eq!((st["active"].clone(), st["jails"].clone()), (json!(false), json!([])));
}

const NR: &str =
    "NEEDRESTART-KSTA: 1\nNEEDRESTART-SVC: cron.service\nNEEDRESTART-SVC: ssh.service\nNEEDRESTART-SVC: tapkvm-server.service\n";

#[tokio::test]
async fn needrestart_lists_restarts_and_never_touches_protected_services() {
    use crate::netd_tools::*;
    let s = Script::new()
        .on("dpkg-query", Ok("install ok installed"))
        .on("needrestart -b -r l", Ok(NR))
        .on("systemctl restart ssh.service", Err("Job failed"))
        .on("systemctl restart", Ok(""));
    let (fk, s, root) = machine("tools-nr", s);
    with(fk.clone(), async {
        let v = needrestart_status().await.unwrap();
        assert_eq!((v["installed"].clone(), v["mode"].clone()), (json!(true), json!("l")));
        assert_eq!(needrestart_cached()["services"].as_array().unwrap().len(), 3, "kept for the security checks");
        assert_eq!(needrestart_restart("cron.service").await.unwrap(), json!({ "restarted": "cron.service" }));
        assert!(needrestart_restart("tapkvm-server.service").await.unwrap_err().to_string().contains("is not restarted from here"));
        assert!(needrestart_restart("nginx.service").await.unwrap_err().to_string().contains("does not need a restart"));
        assert!(needrestart_restart("x;reboot").await.unwrap_err().to_string().contains("not a service name"));
        let e = restart_all_listed().await.unwrap_err().to_string();
        assert!(e.contains("restarted 1, failed: ssh.service: Job failed"), "{e}");
        assert_eq!(needrestart_mode("a").await.unwrap(), json!({ "mode": "a" }));
        assert!(needrestart_mode("x").await.is_err());
    })
    .await;
    assert!(!s.ran("systemctl restart tapkvm-server.service"), "{:?}", s.calls());
    assert_eq!(needrestart_mode_of(&get(&root, NEEDRESTART_CONF)), "a");
    // A check older than two days is not shown.
    let mut old: serde_json::Value = serde_json::from_str(&get(&root, "/run/tapkvm-netd/needrestart.json")).unwrap();
    old["checked"] = json!(crate::db::unix_now() - 3 * 86400);
    put(&root, "/run/tapkvm-netd/needrestart.json", &old.to_string());
    assert_eq!(with(fk, async { needrestart_cached() }).await, json!(null));
    // Everything restarted.
    let s = Script::new().on("dpkg-query", Ok("install ok installed")).on("needrestart", Ok(NR)).on("systemctl restart", Ok(""));
    let (fk, _, _) = machine("tools-nr-all", s);
    assert_eq!(with(fk, restart_all_listed()).await.unwrap()["message"], "restarted 2 service(s)");
    // Not installed.
    let (fk, _, _) = machine("tools-nr-none", Script::new().on("dpkg-query", Err("no")));
    with(fk, async {
        assert_eq!(needrestart_status().await.unwrap(), json!({ "installed": false }));
        assert!(needrestart_mode("l").await.unwrap_err().to_string().contains("is not installed"));
    })
    .await;
}

/// P-B13: needrestart runs once for callers that ask at the same time (the
/// dashboard, the page and the daily job): the second one gets the first one's
/// answer, and one asking within a minute gets the kept result. The kept file
/// is always whole JSON (written aside, then renamed).
#[tokio::test]
async fn needrestart_runs_once_for_callers_at_the_same_time() {
    use crate::netd_tools::*;
    let s = Script::new().on("dpkg-query", Ok("install ok installed")).on("needrestart -b -r l", Ok(NR)).on("systemctl restart", Ok(""));
    let (fk, s, root) = machine("tools-nr-once", s);
    let cache = "/run/tapkvm-netd/needrestart.json";
    with(fk, async {
        let (a, b) = tokio::join!(needrestart_status(), needrestart_status());
        assert_eq!(a.unwrap()["services"], b.unwrap()["services"]);
        assert_eq!(s.calls().iter().filter(|c| c.starts_with("needrestart -b")).count(), 1, "{:?}", s.calls());
        assert!(serde_json::from_str::<serde_json::Value>(&get(&root, cache)).is_ok_and(|v| v["installed"] == true));
        assert!(!root.join(cache.trim_start_matches('/')).with_extension("json.tmp").exists(), "no half-written file left");
        // Within a minute: the kept result, no new scan.
        needrestart_status().await.unwrap();
        assert_eq!(s.calls().iter().filter(|c| c.starts_with("needrestart -b")).count(), 1);
        // After a restart the kept list is out of date: the next caller scans again.
        needrestart_restart("cron.service").await.unwrap();
        let before = s.calls().iter().filter(|c| c.starts_with("needrestart -b")).count();
        needrestart_status().await.unwrap();
        assert_eq!(s.calls().iter().filter(|c| c.starts_with("needrestart -b")).count(), before + 1);
        assert!(serde_json::from_str::<serde_json::Value>(&get(&root, cache)).is_ok());
    })
    .await;
}

#[tokio::test]
async fn pending_updates_are_checked_against_debians_bug_tracker_in_the_background() {
    use crate::netd_tools::{listbugs_check, listbugs_result};
    let up = "Listing... Done\nopenssl/stable-security 3.0.15-1 armhf [upgradable from: 3.0.14-1]\n";
    let bugs = "critical bugs of openssl (3.0.14-1 → 3.0.15-1) <Outstanding>\n b1 - #1086000 - openssl: breaks TLS\n";
    let s = Script::new()
        .on("dpkg-query", Ok("install ok installed"))
        .on("apt list --upgradable", Ok(up))
        .on("apt-listbugs -s critical,grave,serious -q list openssl", Ok(bugs));
    let (fk, _, root) = machine("tools-listbugs", s);
    with(fk.clone(), async {
        assert_eq!(listbugs_check().unwrap(), json!({ "started": true }));
        until("the check", || root.join("run/tapkvm-netd/fix-results/listbugs").exists()).await;
        let r = listbugs_result().unwrap();
        assert_eq!((r["last"]["packages"].clone(), r["last"]["bugs"][0]["id"].clone()), (json!(1), json!(1086000)));
        assert_eq!((r["running"].clone(), r["outcome"]["ok"].clone()), (json!(false), json!(true)));
    })
    .await;
    // Not installed: the check fails and says why.
    let (fk, _, root) = machine("tools-listbugs-none", Script::new().on("dpkg-query", Err("no")));
    with(fk, async {
        listbugs_check().unwrap();
        until("the check", || root.join("run/tapkvm-netd/fix-results/listbugs").exists()).await;
        let r = listbugs_result().unwrap();
        assert_eq!((r["last"].clone(), r["outcome"]["error"].clone()), (json!(null), json!("apt-listbugs is not installed")));
    })
    .await;
}

// ------------------------------------------------------------------ USB drives (D97)

/// One USB stick (`sda`: a vfat partition and one without a filesystem), a
/// non-USB disk and an SD card.
fn usb_system(root: &Path, mounted_at: &str) {
    let dev = root.join("sys/devices/platform/soc/usb1/1-1/host0/block/sda");
    for p in ["sda1", "sda2"] {
        std::fs::create_dir_all(dev.join(p).join("partition")).unwrap();
        std::fs::write(dev.join(p).join("size"), "2048\n").unwrap();
    }
    put(root, "/sys/devices/platform/soc/usb1/1-1/host0/block/sda/device/vendor", "SanDisk \n");
    put(root, "/sys/devices/platform/soc/usb1/1-1/host0/block/sda/device/model", "Ultra\n");
    std::fs::create_dir_all(root.join("sys/block")).unwrap();
    std::os::unix::fs::symlink(&dev, root.join("sys/block/sda")).unwrap();
    std::fs::create_dir_all(root.join("sys/block/sdb")).unwrap(); // SATA, not USB
    std::fs::create_dir_all(root.join("sys/block/mmcblk0")).unwrap();
    std::fs::create_dir_all(root.join("etc/systemd/system")).unwrap();
    put(root, "/proc/self/mountinfo", &format!("36 25 8:1 / {mounted_at} rw - vfat /dev/sda1 rw\n"));
}

#[tokio::test]
async fn usb_drives_are_listed_added_and_removed() {
    use crate::netd_usb::{add, list, remove};
    let blkid = |fs: &'static str| {
        move |a: &[&str]| {
            if a[2] == "/dev/sda1" { Ok(format!("UUID=ABCD-1234\nTYPE={fs}\nLABEL=STICK\n")) } else { Err("nothing".to_string()) }
        }
    };
    let s = Script::new().on_fn("blkid", blkid("vfat")).on("systemctl", Ok(""));
    let (fk, s, root) = machine("usb-drives", s);
    usb_system(&root, "/mnt/tapkvmusb/abcd1234");
    // A drive added earlier that is unplugged now.
    put(
        &root,
        "/etc/systemd/system/mnt-tapkvmusb-11112222.mount",
        "[Unit]\nDescription=TapKVM USB drive OLD\n[Mount]\nWhat=/dev/disk/by-uuid/1111-2222\n",
    );
    put(&root, "/etc/systemd/system/mnt-tapkvmusb-NOTHEX.mount", "");
    with(fk.clone(), async {
        let v = list().await.unwrap()["volumes"].clone();
        assert_eq!(v.as_array().unwrap().len(), 2, "{v}");
        assert_eq!(
            (v[0]["dev"].clone(), v[0]["uuid"].clone(), v[0]["fs"].clone(), v[0]["label"].clone()),
            (json!("sda1"), json!("ABCD-1234"), json!("vfat"), json!("STICK"))
        );
        assert_eq!(
            (v[0]["model"].clone(), v[0]["size_bytes"].clone(), v[0]["added"].clone()),
            (json!("SanDisk Ultra"), json!(2048 * 512), json!(false))
        );
        assert_eq!(v[0]["mounted_at"], "/mnt/tapkvmusb/abcd1234");
        assert_eq!(
            (v[1]["dev"].clone(), v[1]["uuid"].clone(), v[1]["label"].clone(), v[1]["added"].clone()),
            (json!(""), json!("1111-2222"), json!("OLD"), json!(true))
        );

        let r = add("ABCD-1234").await.unwrap();
        assert_eq!(r, json!({ "id": "abcd1234", "mount_point": "/mnt/tapkvmusb/abcd1234", "mounted": true }));
        assert!(add("ffff-0000").await.unwrap_err().to_string().contains("no USB drive with that filesystem is plugged in"));
        assert!(add("not a uuid").await.is_err());
        assert_eq!(list().await.unwrap()["volumes"][0]["added"], true, "now it has a mount unit");
        put(&root, "/proc/self/mountinfo", ""); // systemd unmounted it
        assert_eq!(remove("abcd1234").await.unwrap(), json!({ "removed": "abcd1234", "label": "STICK", "uuid": "ABCD-1234" }));
        assert!(remove("../etc").await.unwrap_err().to_string().contains("invalid drive id"));
    })
    .await;
    assert!(!root.join("etc/systemd/system/mnt-tapkvmusb-abcd1234.mount").exists(), "forgotten");
    assert!(!root.join("mnt/tapkvmusb/abcd1234/tapkvm").exists(), "FAT has no owners: no folder of our own");
    for c in [
        "systemctl stop mnt-tapkvmusb-abcd1234.mount",
        "systemctl enable mnt-tapkvmusb-abcd1234.mount",
        "systemctl start mnt-tapkvmusb-abcd1234.mount",
        "systemctl disable --now mnt-tapkvmusb-abcd1234.mount",
    ] {
        assert!(s.ran(c), "{c}: {:?}", s.calls());
    }

    // ext4: TapKVM gets its own top folder; a mount that fails says why.
    let s = Script::new()
        .on_fn("blkid", blkid("ext4"))
        .on("systemctl start", Err("mount failed"))
        .on("journalctl", Ok("wrong fs type\n"))
        .on("systemctl", Ok(""));
    let (fk, _, root) = machine("usb-ext4", s);
    usb_system(&root, "/mnt/elsewhere-not-ours");
    put(&root, "/proc/self/mountinfo", "");
    let e = with(fk.clone(), add("ABCD-1234")).await.unwrap_err().to_string();
    assert!(e.contains("added, but mounting failed: mount failed wrong fs type"), "{e}");
    let s = Script::new().on_fn("blkid", blkid("ext4")).on("systemctl", Ok(""));
    let fk = crate::netd_tools::host::Fake { runner: std::sync::Arc::new(s), ..fk };
    with(fk, add("ABCD-1234")).await.unwrap();
    assert!(root.join("mnt/tapkvmusb/abcd1234/tapkvm").is_dir());
    // Mounted by the system somewhere else: refused.
    let (fk, _, root) = machine("usb-elsewhere", Script::new().on_fn("blkid", blkid("vfat")));
    usb_system(&root, "/media/pi/STICK");
    let e = with(fk, add("ABCD-1234")).await.unwrap_err().to_string();
    assert!(e.contains("already mounted at /media/pi/STICK"), "{e}");
}

/// "Stop using" says that the drive can be unplugged. So a drive that does
/// not unmount stays: the unit is kept and enabled again, and the answer is
/// an error. A drive that is not plugged in can always be removed.
#[tokio::test]
async fn a_usb_drive_that_does_not_unmount_is_kept() {
    use crate::netd_usb::remove;
    let unit = "/etc/systemd/system/mnt-tapkvmusb-abcd1234.mount";
    let text = "[Unit]\nDescription=TapKVM USB drive STICK\n[Mount]\nWhat=/dev/disk/by-uuid/ABCD-1234\n";
    // systemd refuses to stop it.
    let (fk, s, root) =
        machine("usb-busy", Script::new().on("systemctl disable", Err("Job failed: target is busy")).on("systemctl", Ok("")));
    put(&root, unit, text);
    let e = with(fk, remove("abcd1234")).await.unwrap_err().to_string();
    assert!(e.contains("could not be unmounted") && e.contains("busy"), "{e}");
    assert_eq!(get(&root, unit), text, "the unit is kept");
    assert!(s.ran("systemctl enable mnt-tapkvmusb-abcd1234.mount"), "mounted again at the next start: {:?}", s.calls());
    // systemd says stopped, but the drive is still mounted there.
    let (fk, s, root) = machine("usb-still", Script::new().on("systemctl", Ok("")));
    put(&root, unit, text);
    put(&root, "/proc/self/mountinfo", "50 25 8:1 / /mnt/tapkvmusb/abcd1234 rw - vfat /dev/sda1 rw\n");
    let e = with(fk, remove("abcd1234")).await.unwrap_err().to_string();
    assert!(e.contains("still mounted"), "{e}");
    assert_eq!(get(&root, unit), text, "the unit is kept");
    assert!(s.ran("systemctl enable mnt-tapkvmusb-abcd1234.mount"), "{:?}", s.calls());
    // Not plugged in, so not mounted: it goes, and the answer names it.
    let (fk, s, root) = machine("usb-gone", Script::new().on("systemctl", Ok("")));
    put(&root, unit, text);
    let r = with(fk, remove("abcd1234")).await.unwrap();
    assert_eq!((r["label"].as_str(), r["uuid"].as_str()), (Some("STICK"), Some("ABCD-1234")));
    assert!(get(&root, unit).is_empty() && !s.ran("systemctl enable"));
}

// ------------------------------------------------------------------ network shares (D55)

/// P-B6: the helper never makes a folder under an empty mount point (a share
/// or drive that isn't mounted): refused with the name, nothing created.
#[tokio::test]
async fn storage_folders_are_never_made_under_an_unmounted_share() {
    let (fk, _, root) = machine("storage-unmounted", Script::new());
    let base = root.join("mnt/tapkvm");
    std::fs::create_dir_all(base.join("nas")).unwrap();
    let data = root.join("var/lib/tapkvm");
    let want = base.join("nas/tapkvm/backups");
    let e = with(fk, crate::netd_usb::storage_dir_in(&want.to_string_lossy(), &data, &[base.as_path()])).await.unwrap_err().to_string();
    assert_eq!(e, "nas is not mounted");
    assert!(!base.join("nas/tapkvm").exists(), "nothing made on the system disk");
}

fn share(kind: &str) -> crate::shares::Share {
    serde_json::from_value(json!({ "name": "nas", "kind": kind, "server": "nas.lan", "path": if kind == "nfs" { "/export/tv" } else { "media" }, "username": if kind == "nfs" { "" } else { "u" } })).unwrap()
}

/// P-B7: removing a share whose unmount fails (busy, or systemd refused)
/// is an error, and the mount unit and password file stay, so the share
/// isn't left mounted with nothing describing it.
#[tokio::test]
async fn a_share_that_does_not_unmount_is_kept() {
    use crate::netd_shares::remove;
    let unit = "/etc/systemd/system/mnt-tapkvm-nas.mount";
    let cred = "/etc/tapkvm/shares/nas.cred";
    // systemd refuses to stop it.
    let (fk, s, root) =
        machine("share-busy", Script::new().on("systemctl disable", Err("Job failed: target is busy")).on("systemctl", Ok("")));
    put(&root, unit, "[Mount]\n");
    put(&root, cred, "username=u\npassword=p\n");
    let e = with(fk, remove("nas")).await.unwrap_err().to_string();
    assert!(e.contains("could not be unmounted") && e.contains("busy"), "{e}");
    assert!(!get(&root, unit).is_empty() && !get(&root, cred).is_empty(), "unit and password file kept");
    assert!(s.ran("systemctl enable mnt-tapkvm-nas.mount"), "mounted again at the next start: {:?}", s.calls());
    // systemd says stopped, but the share is still mounted there.
    let (fk, s, root) = machine("share-still", Script::new().on("systemctl", Ok("")));
    put(&root, unit, "[Mount]\n");
    put(&root, cred, "username=u\npassword=p\n");
    put(&root, "/proc/self/mountinfo", "50 25 0:50 / /mnt/tapkvm/nas rw - nfs4 nas.lan:/export rw\n");
    let e = with(fk, remove("nas")).await.unwrap_err().to_string();
    assert!(e.contains("still mounted"), "{e}");
    assert!(!get(&root, unit).is_empty() && !get(&root, cred).is_empty(), "unit and password file kept");
    assert!(s.ran("systemctl enable mnt-tapkvm-nas.mount"), "{:?}", s.calls());
    // Unmounted: both go.
    let (fk, _, root) = machine("share-gone", Script::new().on("systemctl", Ok("")));
    put(&root, unit, "[Mount]\n");
    put(&root, cred, "username=u\npassword=p\n");
    with(fk, remove("nas")).await.unwrap();
    assert!(get(&root, unit).is_empty() && get(&root, cred).is_empty());
}

#[tokio::test]
async fn shares_get_a_unit_and_a_private_password_file() {
    use crate::netd_shares::{keep_only, remove, save, status};
    let s = Script::new()
        .on("systemctl is-active mnt-tapkvm-nas.mount", Ok("active\n"))
        .on("systemctl is-active", Ok("inactive\n"))
        .on("systemctl", Ok(""));
    let (fk, s, root) = machine("shares", s);
    put(&root, "/usr/sbin/mount.cifs", "");
    std::fs::create_dir_all(root.join("etc/systemd/system")).unwrap();
    with(fk.clone(), async {
        assert_eq!(
            save(&share("smb"), Some("secret1")).await.unwrap(),
            json!({ "name": "nas", "mount_point": "/mnt/tapkvm/nas", "mounted": true })
        );
        // Editing other fields keeps the stored password.
        save(&share("smb"), None).await.unwrap();
        let st = status(&["nas".into(), "other".into()]).await.unwrap();
        assert_eq!((st["nas"]["mounted"].clone(), st["other"]["mounted"].clone()), (json!(true), json!(false)));
        assert!(save(&share("nfs"), None).await.unwrap_err().to_string().contains("nfs-common is not installed"));
    })
    .await;
    let cred = root.join("etc/tapkvm/shares/nas.cred");
    assert!(std::fs::read_to_string(&cred).unwrap().contains("password=secret1"), "kept");
    assert_eq!(std::fs::metadata(&cred).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(root.join("etc/tapkvm/shares")).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(get(&root, "/etc/systemd/system/mnt-tapkvm-nas.mount").contains("nas.lan"));
    assert!(root.join("mnt/tapkvm/nas").is_dir());
    assert!(s.ran("systemctl stop mnt-tapkvm-nas.mount") && s.ran("systemctl start mnt-tapkvm-nas.mount"));
    // Shares no longer in the settings are removed; the kept one stays.
    put(&root, "/etc/systemd/system/mnt-tapkvm-old.mount", "x");
    put(&root, "/etc/systemd/system/ssh.service", "x");
    let r = with(fk.clone(), keep_only(&["nas".into()])).await.unwrap();
    assert_eq!(r, json!({ "removed": ["old"] }));
    assert!(!root.join("etc/systemd/system/mnt-tapkvm-old.mount").exists() && root.join("etc/systemd/system/ssh.service").exists());
    with(fk, remove("nas")).await.unwrap();
    assert!(!cred.exists() && !root.join("mnt/tapkvm/nas").exists());
    // A mount that fails is saved (it mounts once the server is back) and says why.
    let s = Script::new().on("systemctl start", Err("mount error(113)")).on("journalctl", Ok("Host is down\n")).on("systemctl", Ok(""));
    let (fk, _, root) = machine("shares-down", s);
    put(&root, "/sbin/mount.nfs", "");
    std::fs::create_dir_all(root.join("etc/systemd/system")).unwrap();
    let e = with(fk, save(&share("nfs"), None)).await.unwrap_err().to_string();
    assert!(e.contains("saved, but mounting failed: mount error(113) Host is down"), "{e}");
    assert!(root.join("etc/systemd/system/mnt-tapkvm-nas.mount").exists());
}

// ------------------------------------------------------------------ time (D40)

#[tokio::test]
async fn ntp_servers_from_the_local_network_are_written_only_when_they_change() {
    use crate::netd_time::{TIMESYNCD_DROPIN, refresh_ntp};
    let s = Script::new()
        .on("nmcli -t -g DHCP4.OPTION device show wlan0", Ok(""))
        .on("nmcli -t -g DHCP4.OPTION device show", Ok("ntp_servers = 192.168.1.5\n"))
        .on("ip -4 route show default", Ok("default via 192.168.1.1 dev eth0\n"))
        .on("systemctl restart systemd-timesyncd", Ok(""));
    let (fk, s, root) = machine("time-ntp", s);
    with(fk.clone(), async {
        let r = refresh_ntp("wlan0", &["ntp.lan".into()], false).await.unwrap();
        assert_eq!(
            (r["dhcp"].clone(), r["gateway"].clone(), r["extra"].clone(), r["changed"].clone()),
            (json!(["192.168.1.5"]), json!("192.168.1.1"), json!(["ntp.lan"]), json!(true))
        );
        assert_eq!(
            r["servers"],
            json!(["ntp.lan", "0.debian.pool.ntp.org", "1.debian.pool.ntp.org", "time.cloudflare.com", "192.168.1.5", "192.168.1.1"])
        );
        assert_eq!(r["client"], "systemd-timesyncd");
        let again = refresh_ntp("wlan0", &["ntp.lan".into()], false).await.unwrap();
        assert_eq!(again["changed"], false, "no SD write when nothing changed");
    })
    .await;
    let conf = get(&root, TIMESYNCD_DROPIN);
    assert!(
        conf.ends_with("NTP=ntp.lan 0.debian.pool.ntp.org 1.debian.pool.ntp.org time.cloudflare.com 192.168.1.5 192.168.1.1\n"),
        "{conf}"
    );
    assert_eq!(s.calls().iter().filter(|c| c.starts_with("systemctl restart")).count(), 1, "restarted once, for the change");
}

/// Item 12: the router that is also the DHCP server, refreshed again and
/// again (and through a sync with the local fallback), leaves one file with
/// one NTP= line, no server twice, and no restart when nothing changed.
#[tokio::test]
async fn the_ntp_dropin_is_stable_and_has_no_repeats() {
    use crate::netd_time::{TIMESYNCD_DROPIN, refresh_ntp};
    let s = Script::new()
        .on("nmcli -t -g DHCP4.OPTION device show wlan0", Ok("ntp_servers = 192.168.1.1\n"))
        .on("ip -4 route show default", Ok("default via 192.168.1.1 dev wlan0\n"))
        .on("systemctl restart systemd-timesyncd", Ok(""));
    let (fk, s, root) = machine("time-ntp-stable", s);
    let mut seen = vec![];
    with(fk.clone(), async {
        for _ in 0..5 {
            refresh_ntp("wlan0", &["NTP.lan".into(), "ntp.lan".into()], false).await.unwrap();
            seen.push(get(&root, TIMESYNCD_DROPIN));
        }
    })
    .await;
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "the same file every time");
    let conf = &seen[0];
    assert_eq!(conf.lines().filter(|l| l.starts_with("NTP=")).count(), 1, "{conf}");
    let words: Vec<String> = conf.lines().find(|l| l.starts_with("NTP=")).unwrap()[4..].split(' ').map(str::to_ascii_lowercase).collect();
    let mut uniq = words.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), words.len(), "no server twice: {conf}");
    assert_eq!(s.calls().iter().filter(|c| c.starts_with("systemctl restart")).count(), 1, "restarted once, for the first write");
    assert!(
        std::fs::read_dir(root.join("etc/systemd/timesyncd.conf.d"))
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().contains("tmp")),
        "no temp file left"
    );
}

/// Item 12: on a system whose NTP client is chrony, the servers go to
/// chrony (same order, no repeats) and timesyncd is left alone; with no NTP
/// client at all, the answer says so instead of writing a file nobody reads.
#[tokio::test]
async fn the_servers_go_to_the_ntp_client_that_runs() {
    use crate::netd_time::{CHRONY_SOURCES, TIMESYNCD_DROPIN, refresh_ntp};
    let s = Script::new()
        .on("nmcli -t -g DHCP4.OPTION device show wlan0", Ok("ntp_servers = 192.168.1.1\n"))
        .on("ip -4 route show default", Ok("default via 192.168.1.1 dev wlan0\n"))
        .on("systemctl is-active chrony", Ok("active\n"))
        .on("chronyc reload sources", Ok("200 OK\n"));
    let (fk, s, root) = machine("time-chrony", s);
    std::fs::create_dir_all(root.join("etc/chrony/sources.d")).unwrap();
    let r = with(fk.clone(), refresh_ntp("wlan0", &["ntp.lan".into()], false)).await.unwrap();
    assert_eq!(r["client"], "chrony");
    let file = get(&root, CHRONY_SOURCES);
    let servers: Vec<&str> = file.lines().filter_map(|l| l.strip_prefix("server ")).map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(servers, ["ntp.lan", "0.debian.pool.ntp.org", "1.debian.pool.ntp.org", "time.cloudflare.com", "192.168.1.1"]);
    assert!(file.lines().filter(|l| l.starts_with("server ")).all(|l| l.ends_with(" iburst")));
    assert!(get(&root, TIMESYNCD_DROPIN).is_empty(), "timesyncd's file not written");
    assert!(!s.ran("systemctl restart systemd-timesyncd"), "timesyncd not started next to chrony");
    assert!(s.ran("chronyc reload sources"));
    let again = with(fk.clone(), refresh_ntp("wlan0", &["ntp.lan".into()], false)).await.unwrap();
    assert_eq!((again["changed"].clone(), get(&root, CHRONY_SOURCES)), (json!(false), file.clone()), "the same file, no reload");
    // No NTP client installed at all.
    let s = Script::new()
        .on("nmcli", Ok(""))
        .on("ip -4 route show default", Ok(""))
        .on("systemctl is-enabled systemd-timesyncd", Err("not-found"))
        .on("systemctl is-active", Ok("inactive\n"));
    let (fk, s, root) = machine("time-none", s);
    let r = with(fk, refresh_ntp("wlan0", &[], false)).await.unwrap();
    assert_eq!(r["client"], "none");
    assert!(r["note"].as_str().unwrap().contains("no NTP client"), "{r}");
    assert!(get(&root, TIMESYNCD_DROPIN).is_empty());
    assert!(!s.ran("systemctl restart"));
}

#[tokio::test]
async fn implausible_or_ntp_overriding_clock_changes_are_refused() {
    let e = crate::netd_time::set_clock(1_600_000_000_000, "test").await.unwrap_err().to_string();
    assert!(e.contains("implausible") || e.contains("NTP"), "{e}");
}

// ------------------------------------------------------------------ disk health (D103)

/// The read test opens the disk with the system on it, reads all of it, and says so when
/// there is no such disk.
#[tokio::test]
async fn the_read_test_reads_the_whole_system_disk() {
    let (fk, _, root) = machine("disk-read", Script::new());
    put(&root, "/proc/self/mountinfo", "26 1 179:2 / / rw,noatime shared:1 - ext4 /dev/mmcblk0p2 rw\n");
    std::fs::create_dir_all(root.join("dev")).unwrap();
    std::fs::write(root.join("dev/mmcblk0p2"), vec![7u8; 9_000_000]).unwrap();
    let r = with(fk, crate::netd_health::disk_read_test(0)).await.unwrap();
    assert_eq!(r, json!({ "disk": "/dev/mmcblk0p2", "size": 9_000_000, "good": 9_000_000, "bad": [], "next": 0 }));
    let (fk, _, root) = machine("disk-read-none", Script::new());
    put(&root, "/proc/self/mountinfo", "26 1 0:50 / / rw - overlay overlay rw\n");
    let e = with(fk, crate::netd_health::disk_read_test(0)).await.unwrap_err().to_string();
    assert!(e.contains("not on a disk"), "{e}");
}

#[tokio::test]
async fn the_health_probe_reads_every_disk_kind() {
    let smart = r#"{"smart_status":{"passed":true},"model_name":"Some SSD","temperature":{"current":40}}"#;
    let s = Script::new()
        .on("smartctl --version", Ok("smartctl 7.4"))
        .on("smartctl --json=c -H -A -i /dev/sda", Ok(smart))
        .on("smartctl", Err("no SMART"))
        .on("journalctl -k", Err("no journal"))
        .on("dmesg", Ok("blk_update_request: I/O error, dev mmcblk0, sector 1\n"));
    let (fk, _, root) = machine("health", s);
    let disk = |n: &str, files: &[(&str, &str)]| {
        for (f, v) in files {
            put(&root, &format!("/sys/block/{n}/{f}"), v);
        }
    };
    disk("mmcblk0", &[("size", "62333952\n"), ("device/type", "SD\n"), ("device/name", "SC64G\n"), ("removable", "0\n")]);
    disk(
        "mmcblk1",
        &[("size", "30535680\n"), ("device/type", "MMC\n"), ("device/life_time", "0x02 0x03\n"), ("device/pre_eol_info", "0x01\n")],
    );
    disk("sda", &[("size", "1000215216\n"), ("queue/rotational", "0\n"), ("device/model", "Some SSD\n")]);
    disk("sdb", &[("size", "1000\n"), ("queue/rotational", "1\n")]);
    disk("mmcblk2", &[("size", "0\n")]); // an empty card slot
    std::fs::create_dir_all(root.join("sys/block/loop0")).unwrap();
    put(&root, "/sys/fs/ext4/mmcblk0p2/errors_count", "3\n");
    put(&root, "/sys/fs/ext4/sda1/errors_count", "x\n");
    put(&root, "/proc/self/mountinfo", "26 1 179:2 / / ro,relatime - ext4 /dev/mmcblk0p2 ro\n");
    put(&root, "/proc/vmstat", "oom_kill 4\n");
    put(&root, "/proc/uptime", "3600.5 100.0\n");
    let p = with(fk, crate::netd_health::probe()).await;
    let d = p["disks"].as_array().unwrap();
    assert_eq!(d.iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), ["mmcblk0", "mmcblk1", "sda", "sdb"]);
    assert_eq!(
        (d[0]["kind"].clone(), d[0]["model"].clone(), d[0]["io_errors"].clone(), d[0].get("smart")),
        (json!("SD card"), json!("SC64G"), json!(1), None)
    );
    assert_eq!((d[1]["kind"].clone(), d[1]["wear_used"].clone(), d[1]["eol"].clone()), (json!("eMMC"), json!(20), json!("normal")));
    assert_eq!((d[2]["smart"]["passed"].clone(), d[2]["smart"]["temperature"].clone()), (json!(true), json!(40)));
    assert_eq!(
        (d[3]["kind"].clone(), d[3]["smart"].clone()),
        (json!("hard disk"), json!({ "available": false })),
        "SMART hidden by the bridge"
    );
    assert_eq!(
        (p["smartctl"].clone(), p["ext4_errors"].clone(), p["oom_kills"].clone(), p["uptime_s"].clone()),
        (json!(true), json!(3), json!(4), json!(3600))
    );
    assert_eq!(p["readonly_mounts"], json!(["/"]));
    // Without smartctl, the disks that would need it say null.
    let (fk, _, root) = machine("health-no-smartctl", Script::new());
    put(&root, "/sys/block/sda/size", "100\n");
    let p = with(fk, crate::netd_health::probe()).await;
    assert_eq!((p["disks"][0]["smart"].clone(), p["smartctl"].clone(), p["uptime_s"].clone()), (json!(null), json!(false), json!(null)));
}

// ------------------------------------------------------------------ USB gadget (D44)

#[tokio::test]
async fn the_gadget_is_built_bound_and_its_devices_handed_over() {
    use crate::netd_kvm::{UsbOpts, apply};
    let (fk, s, root) = machine("kvm-gadget", Script::new().on("modprobe libcomposite", Ok("")));
    std::fs::create_dir_all(root.join("sys/kernel/config/usb_gadget")).unwrap();
    put(&root, "/sys/class/udc/20980000.usb/state", "configured\n");
    put(&root, "/sys/class/udc/20980000.usb/current_speed", "high-speed\n");
    put(&root, "/proc/device-tree/serial-number", "00000000abcdef\0");
    put(&root, "/dev/hidg0", "");
    put(&root, "/dev/hidg1", "");
    let r = with(fk.clone(), apply(true, crate::kvm::MouseMode::Absolute, UsbOpts::default(), false)).await.unwrap();
    assert_eq!(
        (r["enabled"].clone(), r["udc"].clone(), r["devices"].clone()),
        (json!(true), json!("20980000.usb"), json!(["/dev/hidg0", "/dev/hidg1"]))
    );
    assert_eq!((r["usb_state"].clone(), r["usb_speed"].clone()), (json!("configured"), json!("high-speed")));
    let g = root.join("sys/kernel/config/usb_gadget/tapkvm");
    assert_eq!(std::fs::read_to_string(g.join("UDC")).unwrap(), "20980000.usb");
    assert_eq!(std::fs::read_to_string(g.join("strings/0x409/serialnumber")).unwrap().trim(), "00000000abcdef");
    assert!(s.ran("modprobe libcomposite"));
    // Turning it off tears the plain-directory copy down as far as it can.
    let off = with(fk, apply(false, crate::kvm::MouseMode::Absolute, UsbOpts::default(), false)).await.unwrap();
    assert_eq!(off["enabled"], false);
    // No configfs, or no controller: refused with what to do.
    let (fk, _, root) = machine("kvm-no-configfs", Script::new());
    let e = with(fk.clone(), apply(true, crate::kvm::MouseMode::Relative, UsbOpts::default(), false)).await.unwrap_err().to_string();
    assert!(e.contains("USB gadget support"), "{e}");
    std::fs::create_dir_all(root.join("sys/kernel/config/usb_gadget")).unwrap();
    let e = with(fk, apply(true, crate::kvm::MouseMode::Relative, UsbOpts::default(), false)).await.unwrap_err().to_string();
    assert!(e.contains("no USB device-mode (OTG) port is enabled"), "{e}");
}

#[test]
fn the_controller_and_the_virtual_drive_follow_the_board_and_the_tray() {
    use crate::netd_kvm::{media_set, udc_name};
    let d = crate::testtmp::dir("kvm-udc");
    let _ = std::fs::remove_dir_all(&d);
    for u in ["fe980000.usb", "1000480000.usb"] {
        std::fs::create_dir_all(d.join(u)).unwrap();
    }
    assert_eq!(udc_name(&d, "").as_deref(), Some("1000480000.usb"), "the first by name");
    assert_eq!(udc_name(&d, "fe980000.usb").as_deref(), Some("fe980000.usb"), "the board file's choice");
    assert_eq!(udc_name(&d, "missing.usb").as_deref(), Some("1000480000.usb"));
    assert_eq!(udc_name(&d.join("none"), ""), None);
    // The drive must exist; a locked tray is ejected by force.
    let g = d.join("gadget");
    assert!(media_set(&g, None, false, false).unwrap_err().to_string().contains("virtual media is not turned on"));
    let lun = g.join("functions").join(crate::kvm::media::FUNCTION).join("lun.0");
    // Folders where the files should be: writing fails like a locked tray.
    std::fs::create_dir_all(lun.join("file")).unwrap();
    std::fs::create_dir_all(lun.join("forced_eject")).unwrap();
    let e = media_set(&g, None, false, false).unwrap_err().to_string();
    assert!(e.contains("the source is using the medium"), "{e}");
    std::fs::remove_dir(lun.join("forced_eject")).unwrap();
    media_set(&g, None, false, false).unwrap();
    assert_eq!(std::fs::read_to_string(lun.join("forced_eject")).unwrap(), "1\n");
    let x = std::fs::File::open("/proc/self/exe").unwrap();
    let e = media_set(&g, Some((&x, "x.iso")), true, false).unwrap_err().to_string();
    assert!(e.contains("the kernel refused x.iso"), "{e}");
    assert_eq!(std::fs::read_to_string(lun.join("ro")).unwrap(), "1\n", "a CD-ROM is read-only");
    let _ = std::fs::remove_dir_all(&d);
}

// ------------------------------------------------------------------ GPIO (D75, D134)

#[tokio::test]
async fn gpio_chips_are_listed_by_number_and_unknown_labels_are_refused() {
    let (fk, _, root) = machine("gpio-chips", Script::new());
    for n in ["gpiochip10", "gpiochip2", "gpiochip0", "notachip", "gpiochip512"] {
        std::fs::create_dir_all(root.join("sys/bus/gpio/devices").join(n)).unwrap();
    }
    with(fk, async {
        assert_eq!(crate::netd_gpio::chips(), ["gpiochip0", "gpiochip2", "gpiochip10"]);
        // These chips exist only in the test root: none can be opened, so none is listed or matched.
        assert_eq!(crate::netd_gpio::list().unwrap(), json!({ "chips": [] }));
        assert!(crate::netd_gpio::resolve("pinctrl-bcm2835").unwrap_err().contains("no GPIO chip labelled pinctrl-bcm2835"));
        assert_eq!(crate::netd_gpio::resolve("gpiochip4").unwrap(), "gpiochip4");
        assert!(crate::netd_gpio::resolve("a b").unwrap_err().contains("not a GPIO chip name or label"));
        assert!(crate::netd_gpio::pulse("gpiochip99", 1, false, 100).is_err(), "no such device");
        assert!(crate::netd_gpio::read("gpiochip99", 1, true, "pull-up").is_err());
    })
    .await;
}

/// Lynis DEB-0880 wants /etc/fail2ban/jail.local: turning fail2ban on writes
/// a short one (comments only, so today's defaults are not frozen) and never
/// replaces one the admin wrote; the probe counts fail2ban as on only with
/// it, so the daily hardening job puts it back if it goes missing.
#[tokio::test]
async fn fail2ban_gets_a_jail_local_and_keeps_the_admins() {
    use crate::netd_hardening::*;
    let s = Script::new()
        .on("dpkg-query", Ok("install ok installed"))
        .on("nft --version", Ok("v1"))
        .on("systemctl is-active --quiet fail2ban", Ok(""))
        .on("systemctl", Ok(""));
    let (fk, _, root) = machine("f2b-local", s);
    with(fk.clone(), async { apply("fail2ban_on").await.unwrap() }).await;
    let local = get(&root, JAIL_LOCAL);
    assert!(local.contains("jail.d/tapkvm.local"), "{local}");
    assert!(local.lines().all(|l| l.trim().is_empty() || l.starts_with('#')), "comments only: {local}");
    // The admin's own file is kept as it is.
    put(&root, JAIL_LOCAL, "[DEFAULT]\nbantime = 2h\n");
    with(fk.clone(), async { apply("fail2ban_on").await.unwrap() }).await;
    assert_eq!(get(&root, JAIL_LOCAL), "[DEFAULT]\nbantime = 2h\n");
    // Missing again: the probe says off, so the daily job re-applies it.
    std::fs::remove_file(root.join(JAIL_LOCAL.trim_start_matches('/'))).unwrap();
    assert_eq!(with(fk.clone(), probe()).await["fail2ban_on"], false);
    with(fk.clone(), async { apply("fail2ban_on").await.unwrap() }).await;
    assert_eq!(with(fk.clone(), probe()).await["fail2ban_on"], true);
}

/// Re-audit: the helper's update status names the work that a restart would
/// cut off, for the scheduled restart: a Lynis scan and a running fix.
#[tokio::test]
async fn the_helper_names_the_work_a_restart_would_cut_off() {
    use crate::netd_compliance::{clear_stale_markers, work_now};
    let (fk, _, root) = machine("work-now", Script::new());
    with(fk, async {
        assert!(work_now().is_empty());
        put(&root, "/run/tapkvm-netd/lynis.running", "1");
        assert_eq!(work_now(), ["lynis_scan"]);
        clear_stale_markers();
        assert!(work_now().is_empty());
    })
    .await;
}
