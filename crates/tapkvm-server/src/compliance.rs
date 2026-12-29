//! Security checks for the compliance page (DECISIONS.md D53).
//!
//! A checklist of the controls an auditor asks about (sign-in, access, logging,
//! updates, backups, encryption), mapped to the SOC 2 Trust Services Criteria
//! they support. It reports facts and offers fixes; it does **not** certify
//! anything. SOC 2 is an audit of the organisation's controls, and TapKVM's state
//! is one piece of evidence for it.
//!
//! Each check is a pure function of [`Facts`] (gathered from the database and
//! the root helper), so the rules are unit-tested without a Pi.

use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Warn,
    Fail,
    /// Couldn't be checked (e.g. no root helper on a development PC).
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub id: String,
    pub title: String,
    /// SOC 2 Trust Services Criteria this control supports (for the auditor).
    pub criteria: &'static str,
    pub status: Status,
    pub detail: String,
    /// What to do about it, in words.
    pub advice: String,
    /// A one-click fix the page can offer (`POST /api/compliance/fix {id}`).
    pub fix: Option<&'static str>,
    /// Admin page tab where it's changed by hand, when there is no one-click fix.
    pub link: Option<&'static str>,
}

/// Everything the checks look at.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// (username, can use the admin page, has an authenticator)
    pub web_users: Vec<(String, bool, bool)>,
    pub audit_ok: Option<bool>,
    pub clock_synced: Option<bool>,
    pub custom_tls: bool,
    pub dev_build: bool,
    pub rtsp_enabled: bool,
    pub rtsp_public: bool,
    /// Unencrypted LAN video is on (D62).
    pub plain_lan: bool,
    /// TapKVM installs its own updates (D199), and it has a repository to get them from.
    pub self_update: Option<(bool, bool)>,
    pub backup_schedule: Option<String>,
    pub alert_channels: usize,
    pub journal_on_sd: bool,
    pub hotspot_default_password: Option<bool>,
    /// Is there a Wi-Fi interface at all? (`None` = helper not reachable.)
    pub wifi_present: Option<bool>,
    /// Why the setup hotspot can't work on this hardware, if it can't.
    pub hotspot_unavailable: Option<String>,
    /// Virtual media is on (D74), and the image in the drive, if any.
    pub media_enabled: bool,
    pub media_inserted: Option<String>,
    /// The serial console of the source is on (D76).
    pub console_enabled: bool,
    /// The Linux account of the web terminal while it is on (D66).
    pub terminal_user: Option<String>,
    /// MQTT (Home Assistant status) is on: not encrypted.
    pub mqtt_enabled: bool,
    /// G26: Home Assistant may control TapKVM over MQTT; the broker's host.
    pub mqtt_control_host: Option<String>,
    /// This system's OS profile (distros/): id, supported, what is missing.
    /// `None` in tests that don't concern it.
    pub os: Option<(String, bool, String)>,
    /// Remote access through the tunnel is on (D159).
    pub remote_access: bool,
    /// The admin page opens over the internet too (D185).
    pub remote_page: bool,
    /// The accounts that may open it there.
    pub remote_admins: Vec<String>,
    /// The log is forwarded to a syslog server: UDP, not encrypted.
    pub syslog_remote: bool,
    /// Another firewall manager (firewalld, ufw) and the TapKVM ports it blocks (G10).
    pub other_firewall: Option<(String, Vec<String>)>,
    /// Network shares whose data crosses the network unencrypted (G8).
    pub plain_shares: Vec<String>,
    /// Session length (hours), idle limit and elevation time (minutes), D56.
    pub session: Option<(u32, u32, u32)>,
    /// Days a desktop/TV app stays signed in (G25).
    pub app_token_days: Option<u32>,
    /// Days since the last scheduled backup that worked, and the schedule's period in days.
    pub backup_age_days: Option<u64>,
    pub backup_period_days: Option<u64>,
    pub backup_error: Option<String>,
    /// Is a backup recovery passphrase set (D107)? `None`: unknown.
    pub backup_recovery: Option<bool>,
    /// The last write of the database to the SD card failed with this.
    pub flush_error: Option<String>,
    /// Worst status of the last health check (D103): ok, unknown, warn, fail.
    pub health_worst: Option<String>,
    /// Seconds since that check. `None`: unknown.
    pub health_age_secs: Option<i64>,
    /// Enabled accounts that can change security settings or manage users,
    /// or hold a permission that is as good as root on the device (system,
    /// terminal, file writing, SSH keys).
    pub security_admins: Vec<String>,
    /// Enabled accounts that may control the source (keyboard/mouse) but can't open the admin page, without an authenticator.
    pub control_no_mfa: Vec<String>,
    /// Remote control is on.
    pub control_on: bool,
    /// The account `init` created and whether it still has the generated
    /// password. `None`: nothing recorded.
    pub init_password: Option<(String, bool)>,
    /// From the root helper (`None` = helper not available).
    pub root: Option<Value>,
    /// `auth.require_totp` (D135).
    pub require_totp: bool,
    /// Accounts of the admin page that this rule keeps out until they have an
    /// authenticator: they can make serious changes and have none.
    pub mfa_blocked: Vec<String>,
    /// `auth.password_min_length` (D135); 0 = not known (tests).
    pub password_min: usize,
    /// TPM, hardware clock and crypto instructions ([`crate::hwtrust::json`]); `None` in tests.
    pub hardware: Option<Value>,
    /// Lynis findings accepted as known risks (Security checks → Lynis): not counted as open.
    pub lynis_accepted: Vec<String>,
}

fn c(id: &str, title: &str, criteria: &'static str, status: Status, detail: impl Into<String>, advice: impl Into<String>) -> Check {
    Check { id: id.into(), title: title.into(), criteria, status, detail: detail.into(), advice: advice.into(), fix: None, link: None }
}

impl Check {
    fn fix(mut self, f: &'static str) -> Self {
        if self.status != Status::Pass {
            self.fix = Some(f);
        }
        self
    }
    fn link(mut self, l: &'static str) -> Self {
        self.link = Some(l);
        self
    }
}

pub fn evaluate(f: &Facts) -> Vec<Check> {
    use Status::*;
    let mut v = vec![];
    let busy: Vec<&str> =
        f.root.as_ref().and_then(|r| r["busy"].as_array()).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();

    // ---- CC6: logical access
    let admins: Vec<&(String, bool, bool)> = f.web_users.iter().filter(|u| u.1).collect();
    let no_mfa: Vec<&str> = admins.iter().filter(|u| !u.2).map(|u| u.0.as_str()).collect();
    v.push(
        c(
            "mfa",
            "Authenticator (2FA) for everyone who can use the admin page",
            "CC6.1",
            if no_mfa.is_empty() { Pass } else { Fail },
            if no_mfa.is_empty() {
                format!("{} account(s), all with an authenticator", admins.len())
            } else {
                format!("without an authenticator: {}", no_mfa.join(", "))
            },
            "Each person sets it up under Settings → Security (their own account). Nobody can turn it on for another person.",
        )
        .link("settings"),
    );
    // D135: the rule, not only today's accounts (CC6.1: MFA is enforced).
    v.push(
        c(
            "mfa_required",
            "Authenticator required for accounts that can make serious changes",
            "CC6.1",
            if f.require_totp { Pass } else { Warn },
            if f.require_totp {
                "on: such accounts cannot elevate without one or turn theirs off".to_string()
            } else {
                "off: an administrator can work with the password alone".to_string()
            },
            "Turn on the authenticator rule for serious changes (Settings → Security → Sign-in rules). People without an authenticator can still sign in and set it up.",
        )
        .fix("require_totp_on")
        .link("settings"),
    );
    if f.password_min > 0 {
        v.push(
            c(
                "password_length",
                "Passwords of 12 characters or more",
                "CC6.1",
                if f.password_min >= 12 { Pass } else { Warn },
                format!("shortest allowed: {} characters (a common or board-default password needs an accepted risk)", f.password_min),
                "Raise the shortest password to 12 (Settings → Security → Sign-in rules). Existing passwords keep working until they are changed.",
            )
            .fix("password_min_raise")
            .link("settings"),
        );
    }
    // D135: the device key (TPM) and the hardware clock.
    if let Some(h) = &f.hardware {
        let k = &h["key"];
        let (status, detail, advice) = match k["mode"].as_str() {
            Some("mismatch") => (Fail, k["problem"].as_str().unwrap_or("TPM hardware mismatch").to_string(), crate::hwtrust::RECOVERY.to_string()),
            Some("tpm") => (
                Pass,
                format!("sealed by the TPM ({}), and the secrets open only in this device", k["marker"]["manufacturer"].as_str().unwrap_or("")),
                String::new(),
            ),
            Some(_) if !k["tpm"].is_null() => (
                Warn,
                k["note"].as_str().unwrap_or("a TPM is present but not used").to_string(),
                "Add the tapkvm account to the group that owns the TPM device (usually tss: sudo usermod -aG tss tapkvm). Then restart TapKVM, and the TPM seals the key.".to_string(),
            ),
            Some(_) => (Pass, "no TPM: the key is a file that only TapKVM can read, and backups are encrypted".to_string(), String::new()),
            None => (Unknown, "not loaded".to_string(), String::new()),
        };
        v.push(c("device_key", "Device key for secrets at rest", "CC6.1", status, detail, advice));
        // D136: what the running system lacks.
        if let Some(p) = h["system_problems"].as_array().filter(|a| !a.is_empty()) {
            let list: Vec<&str> = p.iter().filter_map(Value::as_str).collect();
            v.push(c(
                "os_runtime",
                "The system provides what TapKVM uses",
                "CC7.1",
                Warn,
                list.join(", "),
                "Install what is named, or use a supported system (docs/SETUP.md).",
            ));
        }
        if let Some(p) = h["rtc"]["reason"].as_str().filter(|_| h["rtc"]["state"] == "problem") {
            v.push(c(
                "rtc",
                "Hardware clock",
                "CC7.2",
                Fail,
                p,
                "Reconnect or replace the clock (or its battery). Removed on purpose: sudo tapkvm-server hardware forget rtc.",
            ));
        } else if h["rtc"]["state"] == "ok" {
            v.push(c(
                "rtc",
                "Hardware clock",
                "CC7.2",
                Pass,
                format!("{} keeps the time while offline", h["rtc"]["rtc"]["device"].as_str().unwrap_or("")),
                "",
            ));
        }
    }
    // Gap G4: control without the admin page (App operator group, app
    // sign-ins that may control) isn't covered by the check above.
    if f.control_on {
        let n = &f.control_no_mfa;
        v.push(
            c(
                "mfa_control",
                "Authenticator for everyone who can control the source",
                "CC6.1",
                if n.is_empty() { Pass } else { Warn },
                if n.is_empty() {
                    "every account that may control the source has one".to_string()
                } else {
                    format!("control without an authenticator: {}", n.join(", "))
                },
                "The apps then ask for the code after the password. These accounts cannot open the admin page. Give one account the Operator group for a moment, let the person set up the authenticator (Settings → Security), then remove the group. Or remove control from accounts that do not need it.",
            )
            .link("clients"),
        );
    }
    let root = f.root.as_ref();
    let sshd = root.and_then(|r| r.get("sshd")).filter(|s| !s.is_null());
    match sshd.and_then(|s| s["password_auth"].as_bool()) {
        Some(on) => v.push(
            c(
                "ssh_password",
                "SSH accepts keys only (no passwords)",
                "CC6.1",
                if on { Warn } else { Pass },
                if on { "password login is on" } else { "password login is off" },
                "Passwords can be guessed, but keys cannot. TapKVM refuses to turn passwords off until someone has a key.",
            )
            .fix("ssh_password_off"),
        ),
        None => v.push(c("ssh_password", "SSH accepts keys only (no passwords)", "CC6.1", Unknown, "root helper not available", "")),
    }
    if let Some(r) = sshd.and_then(|s| s["root_login"].as_str()) {
        v.push(
            c(
                "ssh_root",
                "root cannot sign in over SSH with a password",
                "CC6.1",
                if r == "yes" { Fail } else { Pass },
                format!("PermitRootLogin {r}"),
                "Use your own account and sudo. If root must sign in, let it use a key only.",
            )
            .fix("ssh_root_keys_only"),
        );
    }
    match root.and_then(|r| r["nopasswd_users"].as_array()) {
        Some(list) => {
            let names: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
            v.push(
                c(
                    "sudo_nopasswd",
                    "sudo asks for a password",
                    "CC6.1, CC6.3",
                    if names.is_empty() { Pass } else { Warn },
                    if names.is_empty() { "no account has passwordless sudo".to_string() } else { format!("passwordless sudo: {}", names.join(", ")) },
                    "Anyone who gets that account's SSH key gets root without a second step. Fix turns it off for every account that has a password (keep it while you still need it for scripts), or per account under System → Linux users & SSH.",
                )
                .link("system/access")
                .fix("sudo_nopasswd_off"),
            );
        }
        None => v.push(c("sudo_nopasswd", "sudo asks for a password", "CC6.1, CC6.3", Unknown, "root helper not available", "")),
    }
    v.push(c(
        "dev_build",
        "Production build (no test switches)",
        "CC6.1, CC8.1",
        if f.dev_build { Fail } else { Pass },
        if f.dev_build { "a development build: it can answer over plain HTTP and simulate faults" } else { "a production build" },
        "Install a release, or deploy without --dev.",
    ));
    v.push(
        c(
            "stream_encrypted",
            "Video is encrypted in transit",
            "CC6.7",
            if f.plain_lan { Fail } else { Pass },
            if f.plain_lan {
                "unencrypted video for the local network is ON: anyone on the network can watch the picture (sign-in and remote control stay encrypted)"
            } else {
                "all video uses TLS"
            },
            "Turn off Settings → Security → Unencrypted video on the local network, unless this board cannot keep up with encryption (try the ChaCha20 cipher setting first).",
        )
        .fix("plain_off"),
    );
    if f.rtsp_enabled {
        v.push(
            c(
                "rtsp_public",
                "Home Assistant camera only on the home network",
                "CC6.6",
                if f.rtsp_public { Warn } else { Pass },
                if f.rtsp_public { "the camera stream accepts any address" } else { "home network and VPN addresses only" },
                "The camera stream is unencrypted. Keep it inside your network.",
            )
            .fix("rtsp_local_only"),
        );
    }
    // The setup hotspot is the way back in when the network details change.
    // It needs Wi-Fi that can act as an access point: probed, not assumed.
    const HS: &str = "Setup hotspot (way back in without a network)";
    match (f.wifi_present, &f.hotspot_unavailable) {
        (Some(false), _) => v.push(c(
            "setup_hotspot",
            HS,
            "A1.2",
            Pass,
            "this device has no Wi-Fi: it is reached over Ethernet only, and there is no setup hotspot",
            "If the network changes, connect a screen and keyboard or use SSH over Ethernet. A USB Wi-Fi adapter that supports access-point mode adds the hotspot.",
        )),
        (Some(true), Some(why)) => v.push(c(
            "setup_hotspot",
            HS,
            "A1.2",
            Warn,
            why.clone(),
            "If the Wi-Fi password changes, nobody can connect to this device to fix it. Keep Ethernet available, or use a Wi-Fi adapter that supports access-point mode.",
        )),
        (Some(true), None) => v.push(c("setup_hotspot", HS, "A1.2", Pass, "available: starts by itself when Wi-Fi is down", "")),
        (None, _) => {}
    }
    if let Some(d) = f.hotspot_default_password.filter(|_| f.hotspot_unavailable.is_none()) {
        v.push(
            c(
                "hotspot_password",
                "Setup hotspot has its own password",
                "CC6.1",
                if d { Fail } else { Pass },
                if d { "still the default password" } else { "changed from the default" },
                "Anyone nearby who knows the default can join the hotspot while it is on. Fix sets a random password and shows it once. Or choose one under Settings → Network → Setup hotspot.",
            )
            .link("settings")
            .fix("hotspot_password_new"),
        );
    }
    // Default passwords (the hotspot's is the check above).
    const DP: &str = "No Linux account has a default password";
    match root.and_then(|r| r.get("default_passwords")).filter(|d| d.is_object()) {
        Some(d) => {
            let names = |k: &str| d[k].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>());
            let empty = names("empty").unwrap_or_default();
            let known = names("well_known");
            let mut found: Vec<String> = empty.iter().map(|n| format!("{n} (no password at all)")).collect();
            found.extend(known.clone().unwrap_or_default().into_iter().map(|n| format!("{n} (a well-known password)")));
            let (status, detail) = if !found.is_empty() {
                (Fail, found.join(", "))
            } else if known.is_none() {
                (Unknown, "no account is without a password, but this system cannot try the well-known passwords (needs perl)".to_string())
            } else {
                (Pass, "no account without a password, none with a well-known one".to_string())
            };
            v.push(
                c("default_passwords", DP, "CC6.1", status, detail, "Passwords that images ship with (raspberry, orangepi, 1234, the account's own name …) are the first ones tried. Set a new one under System → Linux users & SSH, or Fix locks password sign-in for accounts that can still get in with an SSH key.")
                    .link("system/access")
                    .fix("default_passwords_lock"),
            );
        }
        None => v.push(c("default_passwords", DP, "CC6.1", Unknown, "root helper not available", "")),
    }
    if let Some(present) = root.and_then(|r| r["first_run_credentials"].as_bool()) {
        // Removing the file is offered once the password in it is no longer the one in use.
        let changed = matches!(f.init_password, Some((_, false)));
        let ch = c(
            "first_run_file",
            "First admin password is no longer stored on the device",
            "CC6.1",
            if present { Warn } else { Pass },
            if present { "/root/tapkvm-admin-credentials.txt is still there" } else { "the first-run file is gone" },
            "The installer writes the first admin password to that file so you can sign in. Change the password (top bar → Password), then remove the file (Fix does it once the password was changed): sudo rm /root/tapkvm-admin-credentials.txt",
        );
        v.push(if changed { ch.fix("first_run_file_remove") } else { ch });
    }
    let fw = root.and_then(|r| r.get("firewall"));
    // D102: hardening from Lynis findings. Each one is a file TapKVM owns; Fix
    // applies it, and the daily "Keep hardening applied" job puts back any
    // that changed back.
    let hd = root.and_then(|r| r.get("hardening"));
    const KEEP: &str = " Once fixed, the daily job \"Keep hardening applied\" puts it back if it changes.";
    for (id, title, crit, pass, fail, advice) in [
        (
            "ssh_harden",
            "SSH server hardened",
            "CC6.1, CC6.6",
            "no forwarding, 3 login tries, verbose log, idle clients dropped",
            "X11/agent/TCP forwarding allowed, or more than 3 login tries",
            "Lynis SSH-7408. Fix adds sshd_config.d/11-tapkvm-hardening.conf. sshd checks it first, and if sshd refuses it, nothing changes.",
        ),
        (
            "sysctl_harden",
            "Kernel network and memory protections",
            "CC6.8",
            "kernel pointers and log hidden, no redirects or source routing, syncookies on",
            "some kernel protections are off",
            "Lynis KRNL-6000. Fix adds sysctl.d/90-tapkvm-hardening.conf (IP forwarding is left alone for the setup hotspot).",
        ),
        (
            "protocols_off",
            "Unused network protocols blocked",
            "CC6.6",
            "dccp, sctp, rds, tipc and FireWire storage cannot load",
            "rarely used protocols (dccp, sctp, rds, tipc) or FireWire storage can load",
            "Lynis NETW-3200, STRG-1846. USB storage stays available for USB drives.",
        ),
        (
            "login_banner",
            "Login banner",
            "CC6.1",
            "\"authorized use only\" shown before login",
            "no legal notice before login",
            "Lynis BANN-7126/7130. Fix sets /etc/issue and /etc/issue.net (the originals are kept as .tapkvm-orig).",
        ),
        (
            "umask_strict",
            "New files private by default",
            "CC6.1",
            "UMASK 027",
            "default UMASK lets everyone read new files",
            "Lynis AUTH-9328. Fix sets UMASK 027 in /etc/login.defs.",
        ),
        (
            "fail2ban_on",
            "SSH brute-force protection",
            "CC6.6, CC7.2",
            "fail2ban bans an address after 5 failed SSH logins",
            "repeated SSH password guesses are not blocked",
            "Lynis DEB-0880. Fix installs fail2ban (about 30 MB of memory) with an SSH jail.",
        ),
        (
            "auditd_on",
            "Security audit log (auditd)",
            "CC7.2",
            "changes to accounts, sudo, SSH and TapKVM's config are logged by the kernel",
            "no kernel audit log of account and configuration changes",
            "Lynis ACCT-9628. Fix installs auditd with TapKVM's watch rules.",
        ),
        (
            "needrestart_on",
            "Services restarted after updates",
            "CC7.1, CC8.1",
            "needrestart lists services still using old libraries after an update",
            "after an update, services may keep running old, vulnerable libraries unnoticed",
            "Lynis DEB-0831. Fix installs needrestart in list-only mode. It never restarts TapKVM or the network. Manage it under System → Restarts.",
        ),
        (
            "listbugs_on",
            "Critical bugs shown before upgrading",
            "CC8.1",
            "apt-listbugs shows critical Debian bugs of an update before it is installed",
            "upgrades install without warning about known critical bugs",
            "Lynis DEB-0810. Fix installs apt-listbugs. System → Terminal & packages then checks pending updates against Debian's bug tracker. TapKVM's own unattended installs never stop for it.",
        ),
        (
            "pam_tmpdir_on",
            "Private temporary folder per login",
            "CC6.1",
            "each login session gets its own $TMPDIR",
            "login sessions share /tmp, where other users can see or pre-create files",
            "Lynis DEB-0280. Fix installs libpam-tmpdir for terminal and SSH sessions (TapKVM's services are not affected).",
        ),
    ] {
        // D119: tools this system's package manager doesn't have aren't checked.
        if hd.and_then(|h| h["unsupported"].as_array()).is_some_and(|u| u.iter().any(|x| x == id)) {
            continue;
        }
        let st = hd.and_then(|h| h.get(id)).and_then(|v| v.as_bool());
        let advice = format!("{advice}{KEEP}");
        v.push(match st {
            Some(true) => c(id, title, crit, Pass, pass, ""),
            Some(false) => c(id, title, crit, Warn, fail, &advice).fix(id),
            None => c(id, title, crit, Unknown, "root helper not available", ""),
        });
    }
    // D119: services still running old libraries (needrestart's last check).
    if let Some(nr) = root.and_then(|r| r.get("needrestart")).filter(|v| v.is_object()) {
        let names: Vec<&str> = nr["services"].as_array().map(|a| a.iter().filter_map(|s| s["name"].as_str()).collect()).unwrap_or_default();
        let only_protected = nr["services"].as_array().is_some_and(|a| a.iter().all(|s| s["protected"] == json!(true)));
        v.push(if names.is_empty() {
            c("services_current", "Services use current libraries", "CC7.1", Pass, "no service runs an outdated library", "")
        } else {
            let ch = c(
                "services_current",
                "Services use current libraries",
                "CC7.1",
                Warn,
                format!("{} service(s) still run old libraries: {}", names.len(), names.join(", ")),
                "Lynis DEB-0831. An update replaced a library these services still have loaded, so the fix in that library is not in effect yet. Fix restarts them (TapKVM itself and the network are left for a device restart).",
            )
            .link("system/restarts");
            if only_protected { ch } else { ch.fix("needrestart_restart") }
        });
    }
    if hd.and_then(|h| h["reboot_needed"].as_bool()) == Some(true) {
        v.push(
            c(
                "reboot_needed",
                "Running the newest kernel",
                "CC7.1",
                Warn,
                "an update needs a restart to take effect",
                "Lynis KRNL-5830. Restart when convenient: System → Maintenance → Reboot device.",
            )
            .link("system"),
        );
    }

    // G10: firewalld or ufw running next to TapKVM's own rules: their rules apply too.
    if let Some((mgr, blocked)) = &f.other_firewall {
        v.push(if blocked.is_empty() {
            c(
                "firewall_other",
                "Other firewall lets TapKVM's ports in",
                "CC6.6",
                Pass,
                format!("{mgr} is running and allows every port TapKVM serves"),
                "",
            )
        } else {
            c(
                "firewall_other",
                "Other firewall lets TapKVM's ports in",
                "CC6.6",
                Warn,
                format!("{mgr} blocks {} although the feature is switched on", blocked.join(", ")),
                format!("Fix opens exactly these ports in {mgr}. Or switch the feature off."),
            )
            .fix("other_firewall_open")
            .link("settings")
        });
    }

    // D103: storage and system health from the hourly health job.
    const HT: &str = "Storage and system health";
    v.push(match &f.health_worst {
        None => c("health", HT, "A1.2", Unknown, "no health check has run yet", "System → Health → Check now.").link("system"),
        Some(w) if w == "fail" => c(
            "health",
            HT,
            "A1.2",
            Fail,
            "a disk or file system is failing",
            "See System → Health. Back up now and replace the failing storage.",
        )
        .link("system"),
        Some(w) if w == "warn" => {
            c("health", HT, "A1.2", Warn, "warning signs on a disk or the system", "See System → Health for what and why.").link("system")
        }
        // The check runs each hour or each day: an older good result proves nothing.
        Some(_) if !f.health_age_secs.is_some_and(|a| (0..2 * 86_400).contains(&a)) => {
            let when = match f.health_age_secs {
                Some(a) if a >= 0 => format!("the last health check was {} days ago", a / 86_400),
                _ => "the date of the last health check is not known".to_string(),
            };
            let fix = "System → Health → Check now. Turn the job Check system health on (System → Jobs).";
            c("health", HT, "A1.2", Unknown, &when, fix).link("system")
        }
        Some(_) => c("health", HT, "A1.2", Pass, "disks and file systems healthy at the last check", ""),
    });

    // D84: TapKVM's own firewall, or another input filter the owner runs.
    const FW: &str = "Firewall filters incoming connections";
    const FW_ADVICE: &str = "TapKVM's firewall opens only what is switched on (the admin page, SSH, and the camera stream or unencrypted video while they are enabled) plus your own rules. Settings → Network → Firewall.";
    let ours = fw.and_then(|f| f["tapkvm"].as_bool()).unwrap_or(false);
    let nft = fw.and_then(|f| f["nft"].as_bool());
    match (ours, fw.and_then(|f| f["has_input_filter"].as_bool()), nft) {
        (true, _, _) => {
            v.push(c("firewall", FW, "CC6.6", Pass, "TapKVM's firewall is on: only the ports in use are reachable", "").link("settings"))
        }
        (false, Some(true), _) => {
            v.push(c("firewall", FW, "CC6.6", Pass, "another nftables input filter is active (not TapKVM's)", FW_ADVICE).link("settings"))
        }
        (false, Some(false), _) => v.push(
            c("firewall", FW, "CC6.6", Fail, "off: every listening port on this device is reachable on the network", FW_ADVICE)
                .fix("firewall_on")
                .link("settings"),
        ),
        (false, None, Some(false)) => v.push(
            c(
                "firewall",
                FW,
                "CC6.6",
                Fail,
                "nftables is not installed, so there is no firewall",
                "Fix installs nftables from the system's repositories; then turn the firewall on (Fix again, or Settings → Network).",
            )
            .fix("firewall_install")
            .link("settings"),
        ),
        (false, None, _) => v.push(c("firewall", FW, "CC6.6", Unknown, "root helper not available", "")),
    }
    v.push(
        c(
            "tls",
            "Encrypted connections with a trusted certificate",
            "CC6.7",
            if f.custom_tls { Pass } else { Warn },
            if f.custom_tls {
                "your own certificate is installed"
            } else {
                "self-signed certificate (encrypted, apps pin its fingerprint, browsers warn)"
            },
            "Install a certificate from your own CA or `tailscale cert` under System → Maintenance → TLS certificate.",
        )
        .link("system"),
    );

    // ---- CC7: monitoring and logging
    v.push(
        c(
            "audit_chain",
            "Audit trail intact",
            "CC7.2",
            match f.audit_ok {
                Some(true) => Pass,
                Some(false) => Fail,
                None => Unknown,
            },
            match f.audit_ok {
                Some(true) => "hash chain verified",
                Some(false) => "the hash chain is broken: rows were changed or removed",
                None => "not checked",
            },
            "A broken chain means the database was edited outside TapKVM. Keep the downloaded audit exports.",
        )
        .link("logs"),
    );
    v.push(
        c(
            "alerts",
            "Alerts reach someone",
            "CC7.3",
            if f.alert_channels > 0 { Pass } else { Warn },
            if f.alert_channels > 0 {
                format!("{} alert channel(s) set up", f.alert_channels)
            } else {
                "no webhook, ntfy or e-mail configured".into()
            },
            "Set an alert channel under Settings → Integrations → Alerts & log forwarding so failures and lock-outs are noticed.",
        )
        .link("settings"),
    );
    v.push(
        c(
            "clock",
            "Clock synchronised",
            "CC7.2",
            match f.clock_synced {
                Some(true) => Pass,
                Some(false) => Warn,
                None => Unknown,
            },
            match f.clock_synced {
                Some(true) => "NTP synchronised",
                Some(false) => "not synchronised: log and audit times may be wrong",
                None => "unknown",
            },
            "Audit times and authenticator codes depend on it.",
        )
        .fix("clock_sync"),
    );
    v.push(
        c(
            "journal",
            "System log survives reboots",
            "CC7.2",
            if f.journal_on_sd { Pass } else { Warn },
            if f.journal_on_sd {
                "kept on the system disk"
            } else {
                "kept in RAM (lost at reboot), but TapKVM saves its own log and audit trail in both cases"
            },
            "Settings → Device → Storage. Costs a few writes an hour to the system disk.",
        )
        .fix("journal_on_sd"),
    );
    if let Some(l) = root.and_then(|r| r.get("lynis")) {
        let installed = l["installed"].as_bool().unwrap_or(false);
        let index = l["report"]["hardening_index"].as_u64();
        let mut ch = c(
            "lynis",
            "Lynis security scan",
            "CC7.1",
            match (installed, index) {
                (false, _) | (true, None) => Warn,
                (true, Some(i)) if i >= 65 => Pass,
                _ => Warn,
            },
            match (installed, index) {
                (false, _) => "Lynis is not installed".to_string(),
                (true, None) => "no scan yet".to_string(),
                (true, Some(i)) => {
                    // Warnings accepted as known risks (Security checks → Lynis) are not open.
                    let warnings = l["report"]["warnings"].as_array().map(Vec::as_slice).unwrap_or_default();
                    let accepted =
                        warnings.iter().filter(|w| w["id"].as_str().is_some_and(|id| f.lynis_accepted.iter().any(|a| a == id))).count();
                    format!(
                        "hardening index {i}/100, {} warning(s){}, {} suggestion(s), {}",
                        warnings.len() - accepted,
                        if accepted > 0 { format!(", {accepted} accepted") } else { String::new() },
                        l["report"]["suggestions"],
                        l["report"]["finished"].as_str().unwrap_or("")
                    )
                }
            },
            "Lynis (open source, by CISOfy) checks hundreds of system settings. Run it after changes. A scan takes several minutes on a small board.",
        );
        ch.fix = Some(if installed { "lynis_scan" } else { "lynis_install" });
        if l["running"].as_bool() == Some(true) {
            ch.detail = "scan running…".into();
            ch.fix = None;
        }
        v.push(ch);
    }

    // ---- CC8 / A1: change management, availability
    let uu = root.map(|r| &r["unattended_upgrades"]);
    let pm = uu.and_then(|u| u["pm"].as_str()).unwrap_or("apt");
    // Older root helpers don't say; they knew apt and dnf only.
    let fixable = uu.and_then(|u| u["fixable"].as_bool()).unwrap_or(pm == "apt" || pm == "dnf");
    let timers_off: Vec<&str> =
        uu.and_then(|u| u["timers_off"].as_array()).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    match uu.and_then(|u| u["enabled"].as_bool()) {
        Some(on) => {
            let detail = match (on, pm) {
                (true, "apt") => "unattended-upgrades is on".to_string(),
                (true, _) => "the automatic update timer is on".to_string(),
                (false, "apt") if !timers_off.is_empty() => {
                    format!("{} off, so unattended-upgrades never runs", timers_off.join(" and "))
                }
                (false, _) if !fixable => {
                    "this system has no automatic updates that TapKVM can switch on, so install updates by hand regularly".to_string()
                }
                (false, _) => "security updates are only installed by hand".to_string(),
            };
            let ch = c(
                "updates",
                "Automatic security updates",
                "CC7.1, CC8.1",
                if on { Pass } else { Warn },
                detail,
                match pm {
                    "apt" => "Installs security updates daily (unattended-upgrades, run by apt's daily timers).",
                    "dnf" => "Fix installs and turns on dnf-automatic.",
                    _ => "System → Terminal & packages shows what is waiting.",
                },
            );
            // Offered only where this system can do it (G19).
            v.push(if fixable { ch.fix("updates_on") } else { ch.link("system") });
        }
        None => v.push(c("updates", "Automatic security updates", "CC7.1, CC8.1", Unknown, "root helper not available", "")),
    }
    if let Some((auto, source)) = f.self_update {
        v.push(
            c(
                "self_update",
                "TapKVM installs its own updates",
                "CC7.1, CC8.1",
                if auto && source { Pass } else { Warn },
                match (auto, source) {
                    (_, false) => "no GitHub repository is set, so TapKVM does not look for updates",
                    (true, _) => "on: signed releases install between 03:00 and 05:00, while nobody uses the box",
                    (false, _) => "off: an administrator installs each release by hand",
                },
                "System → Maintenance → Update TapKVM. An install from a .deb or .rpm only says that a version is there: update it with the package manager.",
            )
            .link("system/update"),
        );
    }
    let scheduled = f.backup_schedule.as_deref().is_some_and(|s| s != "off" && !s.is_empty());
    v.push(
        c(
            "backups",
            "Scheduled backups",
            "A1.2",
            match (scheduled, &f.backup_error, f.backup_age_days, f.backup_period_days) {
                (false, ..) => Warn,
                (true, Some(_), ..) => Fail,
                // Two missed runs in a row: the schedule isn't working.
                (true, None, Some(age), Some(period)) if age > 2 * period => Fail,
                _ => Pass,
            },
            match (scheduled, &f.backup_error, f.backup_age_days) {
                (false, ..) => "no schedule".into(),
                (true, Some(e), _) => format!("the last scheduled backup failed: {e}"),
                (true, None, Some(age)) => {
                    format!("{} backups, last good one {age} day(s) ago", f.backup_schedule.as_deref().unwrap_or(""))
                }
                (true, None, None) => format!("{} backups, none made yet", f.backup_schedule.as_deref().unwrap_or("")),
            },
            "System → Storage & backup → Schedule, to a USB drive or network share.",
        )
        .link("system"),
    );
    if let Some(set) = f.backup_recovery {
        v.push(
            c(
                "backup_recovery",
                "Backups can be restored on a new device",
                "A1.2, A1.3",
                if set { Pass } else { Warn },
                if set { "recovery passphrase set" } else { "no recovery passphrase: backups open only on this device" },
                "Backups are encrypted (AES-256-GCM). Without a recovery passphrase, nobody can restore a backup if this device or its system disk is lost. Set one under System → Storage & backup → Recovery passphrase and keep it safe.",
            )
            .link("system"),
        );
    }
    if let Some(w) = root.and_then(|r| r.get("wifi_blocked")).filter(|w| !w.is_null()) {
        let hard = w["hard"].as_bool() == Some(true);
        let blocked = w["soft"].as_bool() == Some(true) || hard;
        let chosen = w["chosen"].as_bool() == Some(true);
        let check = c(
            "wifi_blocked",
            "Wi-Fi radio not blocked",
            "A1.1",
            if blocked && !chosen { Fail } else { Pass },
            if chosen {
                "off, as chosen (Settings → Network, or --no-wifi)"
            } else if blocked {
                "Wi-Fi is blocked (rfkill): the box cannot join a network or start the setup hotspot"
            } else {
                "radio on"
            },
            if chosen {
                "Keep the network cable connected. Without a network, the setup hotspot starts only if Settings → Network → Wi-Fi is not Off."
            } else if hard {
                "Blocked in hardware (a switch or the firmware): software cannot remove this block."
            } else {
                "Usually set by a fresh image without a Wi-Fi country."
            },
        );
        // Only a soft block can be cleared by software.
        v.push(if hard || chosen { check } else { check.fix("wifi_unblock") });
    }
    if let Some(e) = &f.flush_error {
        v.push(c(
            "db_flush",
            "Settings and audit trail saved to the system disk",
            "A1.2, CC7.2",
            Fail,
            format!("the last save failed: {e}"),
            "Until it works again, a power cut loses changes since the last good save. Fix tries to save now. If it fails again, check the system disk (Dashboard → Storage & integrity).",
        )
        .fix("db_save_now"));
    } else {
        v.push(c("db_flush", "Settings and audit trail saved to the system disk", "A1.2, CC7.2", Pass, "last save worked", ""));
    }

    // ---- CC6: optional ways in, and how long a sign-in lasts
    v.push(
        c(
            "virtual_media",
            "Virtual media is off",
            "CC6.1, CC6.8",
            if f.media_enabled { Warn } else { Pass },
            match (&f.media_inserted, f.media_enabled) {
                (Some(i), _) => format!("on, with \"{i}\" in the drive: the source can boot from it"),
                (None, true) => "on, the drive is empty".to_string(),
                (None, false) => "off".to_string(),
            },
            "Leave it off unless you install or repair the source. Eject the image when you finish: a machine can boot from what is in the drive.",
        )
        .fix("media_off")
        .link("settings"),
    );
    v.push(
        c(
            "serial_console",
            "Serial console is off",
            "CC6.1, CC6.6",
            if f.console_enabled { Warn } else { Pass },
            if f.console_enabled { "on: people with the serial-console permission reach the source's text console" } else { "off" },
            "Leave it off unless you use it. A serial console often gives a login prompt, and on some machines the boot loader, without the source's own network protections.",
        )
        .fix("console_off")
        .link("settings"),
    );
    let nopasswd: Vec<&str> =
        root.and_then(|r| r["nopasswd_users"].as_array()).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    v.push(
        // One account or several (D120): the riskiest one decides.
        match f.terminal_user.as_deref().map(|l| {
            let all: Vec<&str> = l.split_whitespace().collect();
            let risky = all.iter().copied().find(|u| *u == "root").or_else(|| all.iter().copied().find(|u| nopasswd.contains(u)));
            (all.join(", "), risky)
        }) {
            None => c("terminal", "Web terminal is off", "CC6.1, CC6.3", Pass, "off", ""),
            Some((_, Some(u))) => c(
                "terminal",
                "Web terminal is off",
                "CC6.1, CC6.3",
                Fail,
                if u == "root" { "on, as root".to_string() } else { format!("on, as {u}, who can become root without a password") },
                "Anyone with the Web terminal permission is root on this device. Turn it off when not needed, or run it as an account that must type a password for sudo.",
            ),
            Some((u, None)) => c(
                "terminal",
                "Web terminal is off",
                "CC6.1, CC6.3",
                Warn,
                format!("on, as {u}"),
                "Turn it off when not needed. What is typed is not recorded, only that it was opened.",
            ),
        }
        .fix("terminal_off")
        .link("system"),
    );
    // D187: what can be reached from the internet, and with what proof.
    let open_page = f.remote_access && f.remote_page;
    let no_mfa: Vec<&str> = no_mfa.into_iter().filter(|n| f.remote_admins.iter().any(|a| a == n)).collect();
    let password_alone: Vec<&str> = no_mfa.iter().copied().filter(|n| !f.mfa_blocked.iter().any(|b| b == n)).collect();
    v.push(
        c(
            "remote_access",
            "Remote access needs an authenticator",
            "CC6.1, CC6.6",
            if open_page && !password_alone.is_empty() { Fail } else { Pass },
            if !f.remote_access {
                "off: nothing on this device is open to the internet through Cloudflare".to_string()
            } else if !open_page {
                "on for the apps only: the admin page stays on the local network".to_string()
            } else if no_mfa.is_empty() {
                "on, with the admin page: everyone who can open it has an authenticator".to_string()
            } else if password_alone.is_empty() {
                "on, with the admin page: it stays closed for accounts without an authenticator".to_string()
            } else {
                format!("the admin page opens over the internet with a password alone for: {}", password_alone.join(", "))
            },
            "Each of these people sets up an authenticator under Settings → Security. Or Fix turns the admin page over the internet off. The apps keep their remote access.",
        )
        .fix("admin_page_off")
        .link("settings"),
    );
    // G26: MQTT has no encryption here, so anyone on the network path could send commands.
    if let Some((id, supported, missing)) = &f.os {
        // External audit PORT-6: on an OS without what TapKVM needs (systemd,
        // NetworkManager), features would fail one by one; say so up front.
        v.push(c(
            "os_supported",
            "The operating system is one TapKVM supports",
            "CC7.1, A1.2",
            if *supported { Pass } else { Warn },
            if *supported { format!("{id}: supported") } else { format!("{id}: not supported") },
            &if *supported {
                "TapKVM's OS profile for this system is marked supported (distros/README.md).".to_string()
            } else {
                format!("Features that need systemd or NetworkManager (Wi-Fi, services, storage mounts, restore) can fail here. {missing}")
            },
        ));
    }
    if let Some(host) = &f.mqtt_control_host {
        let local = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1");
        v.push(
            c(
                "ha_control",
                "Home Assistant controls TapKVM only over a safe path",
                "CC6.6, CC6.7",
                if local { Pass } else { Warn },
                if local { "control allowed, broker on this device".to_string() } else { format!("control allowed over unencrypted MQTT to {host}") },
                "Recording, input rescan and the source's power button can be pressed by anyone who can publish to the broker. Keep it on a trusted network with broker passwords, or turn control off.",
            )
            .fix("ha_control_off")
            .link("settings"),
        );
    }
    let mut plain = vec![];
    if f.mqtt_enabled {
        plain.push("MQTT (Home Assistant status)");
    }
    if f.syslog_remote {
        plain.push("log forwarding (syslog over UDP)");
    }
    let shares = f.plain_shares.iter().map(|n| format!("network share {n}")).collect::<Vec<_>>();
    let mut plain: Vec<String> = plain.into_iter().map(String::from).chain(shares).collect();
    plain.sort();
    v.push(
        c(
            "plain_links",
            "No unencrypted links to other systems",
            "CC6.7",
            if plain.is_empty() { Pass } else { Warn },
            if plain.is_empty() { "none in use".to_string() } else { format!("not encrypted on the network: {}", plain.join(", ")) },
            "Fine on a trusted home network or inside a VPN. Others on the same network could read it. SMB 3 shares can be encrypted: System → Storage & backup → Network shares → Edit → Encrypt.",
        )
        .link("settings"),
    );
    if let Some((hours, idle, elev)) = f.session {
        use crate::sessions_cfg::{ELEVATED_MINUTES_RANGE, IDLE_MINUTES_RANGE, MAX_HOURS_RANGE};
        let mut at_max = vec![];
        if hours >= MAX_HOURS_RANGE.1 {
            at_max.push("session length");
        }
        if idle >= IDLE_MINUTES_RANGE.1 {
            at_max.push("idle sign-out");
        }
        if elev >= ELEVATED_MINUTES_RANGE.1 {
            at_max.push("elevated mode");
        }
        // A year is the usual limit for a remembered device; longer is flagged.
        if f.app_token_days.is_some_and(|d| d > 365) {
            at_max.push("app sign-ins over a year");
        }
        let apps = f.app_token_days.map(|d| format!(", app sign-ins {d} days")).unwrap_or_default();
        v.push(
            c(
                "session_limits",
                "Sign-ins end in reasonable time",
                "CC6.1",
                if at_max.is_empty() { Pass } else { Warn },
                format!(
                    "session {hours} h, idle sign-out {idle} min, elevated mode {elev} min{apps}{}",
                    if at_max.is_empty() { String::new() } else { format!(" (at the longest allowed: {})", at_max.join(", ")) }
                ),
                "Shorter is safer: a forgotten browser tab, or a lost laptop or TV with the app, stays usable for this long. Fix shortens only the limits that are longer than the default. Remove a lost device under Clients & users.",
            )
            .fix("session_defaults")
            .link("settings"),
        );
    }
    if !f.security_admins.is_empty() {
        let n = f.security_admins.len();
        v.push(
            c(
                "admins",
                "Few accounts can change security, users or the system",
                "CC6.2, CC6.3",
                if n > 3 { Warn } else { Pass },
                format!("{n}: {}", f.security_admins.join(", ")),
                "Give day-to-day accounts the Operator or Viewer group. Keep administrator rights for the people who need them.",
            )
            .link("clients"),
        );
    }
    if let Some((name, unchanged)) = &f.init_password {
        v.push(
            c(
                "init_password",
                "First admin password was changed",
                "CC6.1",
                if *unchanged { Fail } else { Pass },
                if *unchanged { format!("'{name}' still has the password the installer generated") } else { format!("'{name}' has its own password") },
                "The generated password is written in a file on the device and may have been copied around during setup. Change it: top bar → Password.",
            ),
        );
    }
    let guessable: Vec<&str> = f.security_admins.iter().map(String::as_str).filter(|n| crate::auth::guessable_username(n)).collect();
    if !f.security_admins.is_empty() {
        v.push(
            c(
                "admin_names",
                "Administrator names are not the obvious ones",
                "CC6.1",
                if guessable.is_empty() { Pass } else { Warn },
                if guessable.is_empty() { "none of them is admin, root or the like".to_string() } else { format!("easy to guess: {}", guessable.join(", ")) },
                "Someone guessing passwords starts with these names. Create an administrator with another name, sign in as it, then delete or disable this one (Clients & users).",
            )
            .link("clients"),
        );
    }
    // The last background fix of this kind failed: say why (it reported
    // "started" when it was asked for).
    let results = f.root.as_ref().map(|r| r["fix_results"].clone()).unwrap_or(Value::Null);
    for ch in v.iter_mut() {
        if let Some(f) = ch.fix
            && (ch.status != Status::Pass || f == "lynis_scan")
            && results[f]["ok"] == Value::Bool(false)
        {
            let what = if f == "lynis_scan" { "the last scan" } else { "the last fix attempt" };
            ch.detail = format!("{} ({what} failed: {})", ch.detail, results[f]["error"].as_str().unwrap_or("unknown error"));
        }
    }
    // A fix still running in the background: say so and don't offer it again.
    for ch in v.iter_mut() {
        if let Some(f) = ch.fix
            && busy.contains(&f)
        {
            ch.detail = format!("{} (fix in progress…)", ch.detail);
            ch.fix = None;
        }
    }
    v
}

/// Summary for the page header.
pub fn summary(checks: &[Check]) -> Value {
    let n = |s: Status| checks.iter().filter(|c| c.status == s).count();
    json!({ "pass": n(Status::Pass), "warn": n(Status::Warn), "fail": n(Status::Fail), "unknown": n(Status::Unknown) })
}

/// Fixes the page may ask for. Anything else is refused.
/// Hardening items from Lynis findings (D102); each is also a fix ID.
pub const HARDENING: &[&str] = &[
    "ssh_harden",
    "sysctl_harden",
    "protocols_off",
    "login_banner",
    "umask_strict",
    "fail2ban_on",
    "auditd_on",
    "needrestart_on",
    "listbugs_on",
    "pam_tmpdir_on",
];

pub const FIXES: &[&str] = &[
    "require_totp_on",
    "password_min_raise",
    "other_firewall_open",
    "ssh_harden",
    "sysctl_harden",
    "protocols_off",
    "login_banner",
    "umask_strict",
    "fail2ban_on",
    "auditd_on",
    "needrestart_on",
    "listbugs_on",
    "pam_tmpdir_on",
    "needrestart_restart",
    "ssh_password_off",
    "ssh_root_keys_only",
    "rtsp_local_only",
    "plain_off",
    "clock_sync",
    "journal_on_sd",
    "lynis_install",
    "lynis_scan",
    "updates_on",
    "wifi_unblock",
    "firewall_on",
    "firewall_install",
    "media_off",
    "console_off",
    "terminal_off",
    "admin_page_off",
    "session_defaults",
    "first_run_file_remove",
    "sudo_nopasswd_off",
    "default_passwords_lock",
    "hotspot_password_new",
    "db_save_now",
    "ha_control_off",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn by<'a>(v: &'a [Check], id: &str) -> &'a Check {
        v.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no check {id}"))
    }

    #[test]
    fn device_key_and_hardware_clock_checks() {
        let by = |h: Value| evaluate(&Facts { hardware: Some(h), ..Default::default() });
        let find = |v: &[Check], id: &str| v.iter().find(|c| c.id == id).map(|c| (c.status, c.detail.clone()));
        let v = by(json!({ "key": { "mode": "software", "tpm": null }, "rtc": { "state": "none" } }));
        assert_eq!(find(&v, "device_key").unwrap().0, Status::Pass, "no TPM is fine");
        assert!(find(&v, "rtc").is_none(), "no clock, never bound: no check");
        let v = by(json!({ "key": { "mode": "software", "tpm": { "name": "tpm0" }, "note": "can't open" } }));
        assert_eq!(find(&v, "device_key").unwrap().0, Status::Warn, "a TPM that isn't used");
        let v = by(
            json!({ "key": { "mode": "tpm", "marker": { "manufacturer": "IFX" } }, "rtc": { "state": "ok", "rtc": { "device": "rtc0" } } }),
        );
        assert_eq!(
            find(&v, "device_key").unwrap(),
            (Status::Pass, "sealed by the TPM (IFX), and the secrets open only in this device".into())
        );
        assert_eq!(find(&v, "rtc").unwrap().0, Status::Pass);
        let v = by(
            json!({ "key": { "mode": "mismatch", "problem": "TPM hardware mismatch, recovery required: gone" }, "rtc": { "state": "problem", "reason": "the hardware clock (x) is gone" } }),
        );
        assert_eq!(find(&v, "device_key").unwrap().0, Status::Fail);
        assert!(v.iter().find(|c| c.id == "device_key").unwrap().advice.contains("factory-reset"));
        assert_eq!(find(&v, "rtc").unwrap(), (Status::Fail, "the hardware clock (x) is gone".into()));
    }

    #[test]
    fn a_fresh_box_has_clear_findings() {
        let f = Facts {
            web_users: vec![("admin".into(), true, false), ("tv".into(), false, false)],
            audit_ok: Some(true),
            clock_synced: Some(true),
            dev_build: true,
            hotspot_default_password: Some(true),
            root: Some(json!({
                "sshd": { "password_auth": true, "root_login": "prohibit-password" },
                "nopasswd_users": ["rpi"],
                "unattended_upgrades": { "installed": false, "enabled": false },
                "firewall": { "nft": true, "has_input_filter": false },
                "wifi_blocked": { "soft": false, "hard": false },
                "lynis": { "installed": false, "running": false, "report": null },
            })),
            ..Default::default()
        };
        let v = evaluate(&f);
        assert_eq!(by(&v, "mfa").status, Status::Fail);
        assert!(v.iter().all(|c| c.id != "mfa_control"), "no control check while remote control is off");
        let g = evaluate(&Facts { control_on: true, control_no_mfa: vec!["desk".into()], ..Default::default() });
        assert_eq!((by(&g, "mfa_control").status, by(&g, "mfa_control").detail.contains("desk")), (Status::Warn, true));
        let g = evaluate(&Facts { control_on: true, ..Default::default() });
        assert_eq!(by(&g, "mfa_control").status, Status::Pass);
        assert!(by(&v, "mfa").detail.contains("admin") && !by(&v, "mfa").detail.contains("tv"), "watch-only accounts don't need it");
        assert_eq!(by(&v, "ssh_password").fix, Some("ssh_password_off"));
        assert_eq!(by(&v, "ssh_root").status, Status::Pass);
        assert_eq!(by(&v, "ssh_root").fix, None, "no fix offered for a passing check");
        assert!(by(&v, "sudo_nopasswd").detail.contains("rpi"));
        assert_eq!(by(&v, "dev_build").status, Status::Fail);
        assert_eq!(by(&v, "hotspot_password").status, Status::Fail);
        let wifi = |w: serde_json::Value| evaluate(&Facts { root: Some(json!({ "wifi_blocked": w })), ..Default::default() });
        let g = wifi(json!({ "soft": true, "hard": false, "chosen": false }));
        assert_eq!((by(&g, "wifi_blocked").status, by(&g, "wifi_blocked").fix), (Status::Fail, Some("wifi_unblock")));
        let g = wifi(json!({ "soft": true, "hard": false, "chosen": true }));
        assert_eq!((by(&g, "wifi_blocked").status, by(&g, "wifi_blocked").fix), (Status::Pass, None), "off by choice is no fault");
        assert_eq!(by(&v, "lynis").fix, Some("lynis_install"));
        assert_eq!(by(&v, "updates").fix, Some("updates_on"));
        assert!(v.iter().all(|c| c.fix.is_none_or(|f| FIXES.contains(&f))), "every offered fix is allowed");
        let s = summary(&v);
        assert!(s["fail"].as_u64().unwrap() >= 3);
    }

    #[test]
    fn setup_hotspot_depends_on_the_hardware() {
        let has = |f: &Facts, id: &str| evaluate(f).iter().any(|c| c.id == id);
        // Wi-Fi with access-point mode: available, and its password is checked.
        let f = Facts { wifi_present: Some(true), hotspot_default_password: Some(true), ..Default::default() };
        let v = evaluate(&f);
        assert_eq!(by(&v, "setup_hotspot").status, Status::Pass);
        assert_eq!(by(&v, "hotspot_password").status, Status::Fail);
        // Wi-Fi that can't be an access point: a warning, and no password check
        // for a hotspot that can never start.
        let f = Facts {
            wifi_present: Some(true),
            hotspot_unavailable: Some("can't act as an access point".into()),
            hotspot_default_password: Some(true),
            ..Default::default()
        };
        let v = evaluate(&f);
        assert_eq!(by(&v, "setup_hotspot").status, Status::Warn);
        assert!(by(&v, "setup_hotspot").detail.contains("access point"));
        assert!(!has(&f, "hotspot_password"));
        // No Wi-Fi at all (a PC, an Ethernet-only board): not a problem, said plainly.
        let f = Facts {
            wifi_present: Some(false),
            hotspot_unavailable: Some("no Wi-Fi".into()),
            hotspot_default_password: Some(true),
            ..Default::default()
        };
        let v = evaluate(&f);
        assert_eq!(by(&v, "setup_hotspot").status, Status::Pass);
        assert!(by(&v, "setup_hotspot").detail.contains("Ethernet only"));
        assert!(!has(&f, "hotspot_password"));
        // Helper not reachable: no claim either way.
        assert!(!has(&Facts::default(), "setup_hotspot"));
    }

    #[test]
    fn optional_ways_in_and_limits() {
        let base = Facts { session: Some((12, 30, 20)), security_admins: vec!["admin".into()], ..Default::default() };
        let v = evaluate(&base);
        for id in ["virtual_media", "serial_console", "terminal", "plain_links", "session_limits", "admins", "db_flush"] {
            assert_eq!(by(&v, id).status, Status::Pass, "{id}");
        }
        // D83: the obvious administrator name, and the installer's password.
        assert_eq!(by(&v, "admin_names").status, Status::Warn);
        assert!(v.iter().all(|c| c.id != "init_password"), "nothing recorded: not shown");
        let named = |n: &str, unchanged| {
            evaluate(&Facts { security_admins: vec![n.into()], init_password: Some((n.into(), unchanged)), ..base.clone() })
        };
        assert_eq!(by(&named("k3x9ab", true), "admin_names").status, Status::Pass);
        assert_eq!(by(&named("k3x9ab", true), "init_password").status, Status::Fail);
        assert_eq!(by(&named("k3x9ab", false), "init_password").status, Status::Pass);
        let root = json!({ "nopasswd_users": ["pi"] });
        let on = |user: &str| {
            evaluate(&Facts { terminal_user: Some(user.into()), root: Some(root.clone()), ..base.clone() })
                .into_iter()
                .find(|c| c.id == "terminal")
                .unwrap()
        };
        assert_eq!(on("alice").status, Status::Warn);
        assert_eq!(on("root").status, Status::Fail);
        assert_eq!(on("pi").status, Status::Fail, "passwordless sudo is root in practice");
        assert_eq!(on("alice bob").status, Status::Warn, "several ordinary accounts (D120)");
        assert_eq!(on("alice pi").status, Status::Fail, "one risky account decides");
        assert!(on("alice root").detail.contains("as root"));
        assert!(on("pi").detail.contains("without a password"));
        let v = evaluate(&Facts {
            mqtt_enabled: true,
            syslog_remote: true,
            session: Some((24, 120, 20)),
            security_admins: (0..4).map(|i| format!("a{i}")).collect(),
            flush_error: Some("No space left on device".into()),
            ..Default::default()
        });
        let m = evaluate(&Facts { media_enabled: true, media_inserted: Some("rescue.iso".into()), ..Default::default() });
        assert_eq!(by(&m, "virtual_media").status, Status::Warn);
        assert!(by(&m, "virtual_media").detail.contains("rescue.iso"));
        assert!(by(&v, "plain_links").detail.contains("MQTT") && by(&v, "plain_links").detail.contains("syslog"));
        let sh = evaluate(&Facts { plain_shares: vec!["nas".into()], ..Default::default() });
        assert_eq!(by(&sh, "plain_links").status, Status::Warn);
        assert!(by(&sh, "plain_links").detail.contains("network share nas"), "G8: unencrypted shares are named");
        let ofw = evaluate(&Facts { other_firewall: Some(("ufw".into(), vec!["8554/tcp".into()])), ..Default::default() });
        assert_eq!(by(&ofw, "firewall_other").fix, Some("other_firewall_open"), "G10: ufw blocking a served port");
        let ok = evaluate(&Facts { other_firewall: Some(("firewalld".into(), vec![])), ..Default::default() });
        assert_eq!(by(&ok, "firewall_other").status, Status::Pass);
        assert!(evaluate(&Facts::default()).iter().all(|c| c.id != "firewall_other"), "no other manager: no check");
        let s = by(&v, "session_limits");
        assert_eq!(s.status, Status::Warn);
        assert!(
            s.detail.contains("session length") && s.detail.contains("idle sign-out") && !s.detail.contains("longest allowed: elevated")
        );
        assert_eq!(by(&v, "admins").status, Status::Warn);
        assert_eq!(by(&v, "db_flush").status, Status::Fail);
    }

    #[test]
    fn a_missing_recovery_passphrase_is_flagged() {
        let r = |s: bool| by(&evaluate(&Facts { backup_recovery: Some(s), ..Default::default() }), "backup_recovery").status;
        assert_eq!(r(false), Status::Warn);
        assert_eq!(r(true), Status::Pass);
        assert!(evaluate(&Facts::default()).iter().all(|c| c.id != "backup_recovery"), "unknown: no check");
    }

    #[test]
    fn backups_must_actually_happen() {
        let f = |age: Option<u64>, err: Option<&str>| {
            let v = evaluate(&Facts {
                backup_schedule: Some("daily".into()),
                backup_period_days: Some(1),
                backup_age_days: age,
                backup_error: err.map(str::to_string),
                ..Default::default()
            });
            by(&v, "backups").status
        };
        assert_eq!(f(Some(0), None), Status::Pass);
        assert_eq!(f(Some(2), None), Status::Pass, "one missed run is tolerated");
        assert_eq!(f(Some(3), None), Status::Fail, "two missed runs are not");
        assert_eq!(f(Some(0), Some("disk full")), Status::Fail);
        assert_eq!(f(None, None), Status::Pass, "just scheduled, nothing due yet");
        assert_eq!(by(&evaluate(&Facts::default()), "backups").status, Status::Warn);
    }

    #[test]
    fn an_unsupported_os_is_flagged() {
        let os = |s: bool| Facts { os: Some(("dietpi".into(), s, "needs NetworkManager".into())), ..Default::default() };
        let bad = by(&evaluate(&os(false)), "os_supported").clone();
        assert_eq!(bad.status, Status::Warn);
        assert!(bad.advice.contains("needs NetworkManager"), "{}", bad.advice);
        assert_eq!(by(&evaluate(&os(true)), "os_supported").status, Status::Pass);
    }

    #[test]
    fn home_assistant_control_over_the_network_is_flagged() {
        let h = |host: &str| by(&evaluate(&Facts { mqtt_control_host: Some(host.into()), ..Default::default() }), "ha_control").clone();
        assert_eq!(h("192.168.1.5").status, Status::Warn);
        assert_eq!(h("192.168.1.5").fix, Some("ha_control_off"));
        assert_eq!(h("127.0.0.1").status, Status::Pass);
        assert!(evaluate(&Facts::default()).iter().all(|c| c.id != "ha_control"), "no check without control");
    }

    #[test]
    fn long_app_sign_ins_are_flagged() {
        let s = |d: u32| {
            by(&evaluate(&Facts { session: Some((12, 30, 20)), app_token_days: Some(d), ..Default::default() }), "session_limits").clone()
        };
        assert_eq!(s(365).status, Status::Pass);
        assert_eq!(s(730).status, Status::Warn);
        assert!(s(730).detail.contains("app sign-ins 730 days"), "{}", s(730).detail);
        assert_eq!(s(730).fix, Some("session_defaults"));
    }

    #[test]
    fn automatic_updates_on_other_distributions() {
        let f = |pm: &str, on: bool| {
            let v = evaluate(&Facts { root: Some(json!({ "unattended_upgrades": { "enabled": on, "pm": pm } })), ..Default::default() });
            by(&v, "updates").clone()
        };
        assert_eq!(f("apt", false).fix, Some("updates_on"));
        assert_eq!(f("dnf", false).fix, Some("updates_on"), "Fedora: the dnf-automatic timer");
        assert_eq!(f("pacman", false).fix, None, "Arch has no supported automatic updates");
        assert_eq!(f("dnf", true).status, Status::Pass);
        assert!(f("pacman", false).detail.contains("no automatic updates"));
        // G19: Fix is offered only where the root helper says it can; apt names the timers that are off.
        let g =
            |u: Value| by(&evaluate(&Facts { root: Some(json!({ "unattended_upgrades": u })), ..Default::default() }), "updates").clone();
        assert_eq!(g(json!({ "enabled": false, "pm": "dnf", "fixable": false })).fix, None);
        assert_eq!(g(json!({ "enabled": false, "pm": "dnf", "fixable": true })).fix, Some("updates_on"));
        let masked = g(json!({ "enabled": false, "pm": "apt", "fixable": true, "timers_off": ["apt-daily-upgrade.timer"] }));
        assert!(masked.detail.contains("apt-daily-upgrade.timer off"), "{}", masked.detail);
        assert_eq!(masked.fix, Some("updates_on"));
    }

    #[test]
    fn without_the_root_helper_root_checks_are_unknown() {
        let v = evaluate(&Facts { audit_ok: Some(true), ..Default::default() });
        assert_eq!(by(&v, "ssh_password").status, Status::Unknown);
        assert_eq!(by(&v, "updates").status, Status::Unknown);
        assert!(v.iter().all(|c| c.id != "lynis"));
    }

    #[test]
    fn lynis_scores() {
        let f = |index: u64| Facts {
            root: Some(
                json!({ "lynis": { "installed": true, "running": false, "report": { "hardening_index": index, "warnings": [], "suggestions": 3, "finished": "x" } } }),
            ),
            ..Default::default()
        };
        assert_eq!(by(&evaluate(&f(70)), "lynis").status, Status::Pass);
        assert_eq!(by(&evaluate(&f(50)), "lynis").status, Status::Warn);
        assert_eq!(by(&evaluate(&f(70)), "lynis").fix, Some("lynis_scan"), "re-scan always offered");
    }

    /// P-C9: a warning accepted as a known risk is not counted as open, and
    /// the check says how many were accepted.
    #[test]
    fn lynis_counts_only_open_warnings() {
        let warnings = json!([{ "id": "SSH-7408", "text": "x" }, { "id": "AUTH-9286", "text": "y" }]);
        let f = |accepted: Vec<String>| Facts {
            root: Some(
                json!({ "lynis": { "installed": true, "running": false, "report": { "hardening_index": 70, "warnings": warnings, "suggestions": 3, "finished": "x" } } }),
            ),
            lynis_accepted: accepted,
            ..Default::default()
        };
        let d = by(&evaluate(&f(vec!["SSH-7408".into()])), "lynis").detail.clone();
        assert!(d.contains("1 warning(s), 1 accepted"), "{d}");
        let d = by(&evaluate(&f(vec![])), "lynis").detail.clone();
        assert!(d.contains("2 warning(s), 3 suggestion(s)") && !d.contains("accepted"), "{d}");
        let d = by(&evaluate(&f(vec!["OTHER-1".into()])), "lynis").detail.clone();
        assert!(d.contains("2 warning(s)") && !d.contains("accepted"), "an accepted id that is not in this report: {d}");
    }
}

#[cfg(test)]
mod default_password_checks {
    use super::*;
    use serde_json::json;

    fn check(root: Value, id: &str) -> Check {
        evaluate(&Facts { root: Some(root), ..Default::default() })
            .into_iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("no check {id}"))
    }

    #[test]
    fn linux_accounts_with_default_or_no_password_fail() {
        let c = check(json!({ "default_passwords": { "empty": [], "well_known": [] } }), "default_passwords");
        assert_eq!(c.status, Status::Pass);
        let c = check(json!({ "default_passwords": { "empty": ["guest"], "well_known": ["pi"] } }), "default_passwords");
        assert_eq!(c.status, Status::Fail);
        assert!(c.detail.contains("guest (no password at all)") && c.detail.contains("pi (a well-known password)"), "{}", c.detail);
        // The password itself is never part of the finding.
        assert!(!c.detail.contains("raspberry"));
        // Couldn't try the list: unknown, unless an account has no password at all.
        assert_eq!(check(json!({ "default_passwords": { "empty": [], "well_known": null } }), "default_passwords").status, Status::Unknown);
        assert_eq!(check(json!({ "default_passwords": { "empty": ["x"], "well_known": null } }), "default_passwords").status, Status::Fail);
        // No root helper: unknown, not a pass.
        assert_eq!(evaluate(&Facts::default()).into_iter().find(|c| c.id == "default_passwords").unwrap().status, Status::Unknown);
    }

    #[test]
    fn first_run_password_file_is_a_warning_while_it_exists() {
        assert_eq!(check(json!({ "first_run_credentials": true }), "first_run_file").status, Status::Warn);
        assert_eq!(check(json!({ "first_run_credentials": false }), "first_run_file").status, Status::Pass);
        assert!(evaluate(&Facts::default()).iter().all(|c| c.id != "first_run_file"), "not shown without the root helper's answer");
    }
}

#[cfg(test)]
mod fix_button_tests {
    use super::*;
    use serde_json::json;

    fn by(v: &[Check], id: &str) -> Check {
        v.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no check {id}")).clone()
    }

    /// D187: open to the internet with a password alone is a failure; nothing else about it is.
    #[test]
    fn the_admin_page_over_the_internet_needs_authenticators() {
        let run = |access: bool, page: bool, totp: bool| {
            let f = Facts {
                remote_access: access,
                remote_page: page,
                web_users: vec![
                    ("ann".into(), true, true),
                    ("bob".into(), true, totp),
                    ("cam".into(), false, false),
                    ("dee".into(), true, false),
                ],
                remote_admins: vec!["ann".into(), "bob".into()],
                ..Default::default()
            };
            by(&evaluate(&f), "remote_access")
        };
        let bad = run(true, true, false);
        assert_eq!((bad.status, bad.fix), (Status::Fail, Some("admin_page_off")));
        assert!(bad.detail.contains("bob"), "{}", bad.detail);
        for other in ["ann", "cam", "dee"] {
            assert!(!bad.detail.contains(other), "{other}: {}", bad.detail);
        }
        for (access, page, totp) in [(true, true, true), (true, false, false), (false, true, false), (false, false, false)] {
            let c = run(access, page, totp);
            assert_eq!((c.status, c.fix), (Status::Pass, None), "{access} {page} {totp}: {}", c.detail);
        }
    }

    /// Every fix a check offers is one the API accepts, and the other way round.
    #[test]
    fn offered_fixes_and_accepted_fixes_are_the_same_list() {
        let src = include_str!("compliance.rs");
        let mut offered: Vec<&str> = src
            .split(".fix(\"")
            .skip(1)
            .filter_map(|s| s.split('"').next())
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
            .collect();
        offered.extend(["lynis_install", "lynis_scan"]); // offered by the scanner card, not a check
        offered.extend(HARDENING); // offered by the hardening checks (D102), by variable
        offered.sort_unstable();
        offered.dedup();
        let mut accepted = FIXES.to_vec();
        accepted.sort_unstable();
        assert_eq!(offered, accepted);
    }

    #[test]
    fn each_hardening_item_offers_its_fix_until_it_is_in_place() {
        let all = |on: bool| {
            let h: serde_json::Map<String, Value> = HARDENING.iter().map(|i| (i.to_string(), json!(on))).collect();
            evaluate(&Facts { root: Some(json!({ "hardening": h })), ..Default::default() })
        };
        let off = all(false);
        for id in HARDENING {
            assert_eq!(by(&off, id).fix, Some(*id), "{id} offers its fix");
        }
        let on = all(true);
        for id in HARDENING {
            assert!(by(&on, id).fix.is_none(), "{id}: nothing to fix once in place");
        }
        assert!(on.iter().all(|c| c.id != "reboot_needed"), "no restart warning unless one is needed");
    }

    #[test]
    fn the_firewall_check_follows_what_is_installed_and_on() {
        let fw = |v: Value| by(&evaluate(&Facts { root: Some(json!({ "firewall": v })), ..Default::default() }), "firewall");
        let on = fw(json!({ "nft": true, "has_input_filter": true, "tapkvm": true }));
        assert_eq!((on.status, on.fix), (Status::Pass, None));
        let other = fw(json!({ "nft": true, "has_input_filter": true, "tapkvm": false }));
        assert_eq!(other.status, Status::Pass);
        let off = fw(json!({ "nft": true, "has_input_filter": false, "tapkvm": false }));
        assert_eq!((off.status, off.fix), (Status::Fail, Some("firewall_on")));
        let missing = fw(json!({ "nft": false, "has_input_filter": null, "tapkvm": false }));
        assert_eq!((missing.status, missing.fix), (Status::Fail, Some("firewall_install")));
        assert_eq!(by(&evaluate(&Facts::default()), "firewall").status, Status::Unknown);
    }

    #[test]
    fn things_that_are_on_can_be_turned_off_from_the_page() {
        let f = Facts {
            media_enabled: true,
            console_enabled: true,
            terminal_user: Some("alice".into()),
            session: Some((24, 120, 60)),
            ..Default::default()
        };
        let v = evaluate(&f);
        for (id, fix) in [
            ("virtual_media", "media_off"),
            ("serial_console", "console_off"),
            ("terminal", "terminal_off"),
            ("session_limits", "session_defaults"),
        ] {
            assert_eq!(by(&v, id).fix, Some(fix), "{id}");
        }
        // Nothing to fix when they are off.
        let v = evaluate(&Facts { session: Some((12, 30, 20)), ..Default::default() });
        for id in ["virtual_media", "serial_console", "terminal", "session_limits"] {
            assert_eq!(by(&v, id).fix, None, "{id}");
        }
    }

    #[test]
    fn the_first_run_file_can_be_removed_only_after_the_password_changed() {
        let root = json!({ "first_run_credentials": true });
        let with = |init| by(&evaluate(&Facts { root: Some(root.clone()), init_password: init, ..Default::default() }), "first_run_file");
        assert_eq!(with(Some(("k3x9ab".to_string(), false))).fix, Some("first_run_file_remove"));
        assert_eq!(with(Some(("k3x9ab".to_string(), true))).fix, None, "still the only copy of a password in use");
        assert_eq!(with(None).fix, None, "unknown: not offered");
    }
}

#[cfg(test)]
mod more_checks {
    use super::*;

    fn find(f: &Facts, id: &str) -> Option<Check> {
        evaluate(f).into_iter().find(|c| c.id == id)
    }

    fn st(f: &Facts, id: &str) -> Status {
        find(f, id).unwrap_or_else(|| panic!("no check {id}")).status
    }

    /// The sign-in rules (D135): the authenticator rule and password length.
    #[test]
    fn sign_in_rules() {
        let off = Facts::default();
        assert_eq!((st(&off, "mfa_required"), find(&off, "mfa_required").unwrap().fix), (Status::Warn, Some("require_totp_on")));
        assert_eq!(st(&Facts { require_totp: true, ..Default::default() }, "mfa_required"), Status::Pass);
        assert!(find(&off, "password_length").is_none(), "not known: no check");
        let short = Facts { password_min: 8, ..Default::default() };
        assert_eq!(st(&short, "password_length"), Status::Warn);
        assert!(find(&short, "password_length").unwrap().detail.contains("8 characters"));
        assert_eq!(st(&Facts { password_min: 12, ..Default::default() }, "password_length"), Status::Pass);
    }

    /// Checks that follow a single fact, each way.
    #[test]
    fn single_fact_checks() {
        let d = Facts::default();
        for (id, yes, no) in [
            ("stream_encrypted", Facts { plain_lan: true, ..Default::default() }, Status::Pass),
            ("dev_build", Facts { dev_build: true, ..Default::default() }, Status::Pass),
        ] {
            assert_eq!((st(&yes, id), st(&d, id)), (Status::Fail, no), "{id}");
        }
        assert_eq!((st(&d, "tls"), st(&Facts { custom_tls: true, ..Default::default() }, "tls")), (Status::Warn, Status::Pass));
        assert_eq!((st(&d, "alerts"), st(&Facts { alert_channels: 2, ..Default::default() }, "alerts")), (Status::Warn, Status::Pass));
        assert!(find(&Facts { alert_channels: 2, ..Default::default() }, "alerts").unwrap().detail.starts_with("2 alert channel"));
        assert_eq!((st(&d, "journal"), st(&Facts { journal_on_sd: true, ..Default::default() }, "journal")), (Status::Warn, Status::Pass));
        for (v, s) in [(Some(true), Status::Pass), (Some(false), Status::Fail), (None, Status::Unknown)] {
            assert_eq!(st(&Facts { audit_ok: v, ..Default::default() }, "audit_chain"), s);
        }
        for (v, s) in [(Some(true), Status::Pass), (Some(false), Status::Warn), (None, Status::Unknown)] {
            assert_eq!(st(&Facts { clock_synced: v, ..Default::default() }, "clock"), s);
        }
        assert!(find(&d, "rtsp_public").is_none(), "the camera stream is off");
        let rtsp = |public| Facts { rtsp_enabled: true, rtsp_public: public, ..Default::default() };
        assert_eq!((st(&rtsp(false), "rtsp_public"), st(&rtsp(true), "rtsp_public")), (Status::Pass, Status::Warn));
        assert_eq!(st(&d, "sudo_nopasswd"), Status::Unknown, "no root helper");
    }

    #[test]
    fn health_and_system_checks() {
        let at = |w: Option<&str>, age: Option<i64>| {
            let f = Facts { health_worst: w.map(String::from), health_age_secs: age, ..Default::default() };
            find(&f, "health").map(|c| (c.status, c.detail)).unwrap()
        };
        let h = |w: Option<&str>| at(w, Some(3600)).0;
        assert_eq!([h(None), h(Some("fail")), h(Some("warn")), h(Some("ok"))], [Status::Unknown, Status::Fail, Status::Warn, Status::Pass]);
        // An old good result is no evidence. An old problem stays a problem.
        assert_eq!(at(Some("ok"), Some(47 * 3600)).0, Status::Pass, "the daily check");
        for age in [Some(40 * 86_400), Some(-7200), None] {
            assert_eq!(at(Some("ok"), age).0, Status::Unknown, "{age:?}");
            assert_eq!((at(Some("fail"), age).0, at(Some("warn"), age).0), (Status::Fail, Status::Warn), "{age:?}");
        }
        assert!(at(Some("ok"), Some(40 * 86_400)).1.contains("40 days"), "{}", at(Some("ok"), Some(40 * 86_400)).1);
        // D136: what the running system lacks.
        let hw = |v: Value| Facts { hardware: Some(v), ..Default::default() };
        let f = hw(json!({ "key": {}, "system_problems": ["no seccomp", "no systemd"] }));
        assert_eq!(find(&f, "os_runtime").map(|c| (c.status, c.detail)), Some((Status::Warn, "no seccomp, no systemd".into())));
        assert_eq!(st(&f, "device_key"), Status::Unknown, "the key wasn't loaded");
        assert!(find(&hw(json!({ "key": {}, "system_problems": [] })), "os_runtime").is_none());
    }

    /// The input filter (D84) in every state the helper can report.
    #[test]
    fn firewall_states() {
        let fw = |v: Value| Facts { root: Some(json!({ "firewall": v })), ..Default::default() };
        let get = |f: &Facts| find(f, "firewall").map(|c| (c.status, c.fix)).unwrap();
        assert_eq!(get(&fw(json!({ "tapkvm": true }))), (Status::Pass, None));
        assert_eq!(get(&fw(json!({ "has_input_filter": true }))), (Status::Pass, None), "someone else's filter");
        assert_eq!(get(&fw(json!({ "has_input_filter": false }))), (Status::Fail, Some("firewall_on")));
        assert_eq!(get(&fw(json!({ "nft": false }))), (Status::Fail, Some("firewall_install")));
        assert_eq!(get(&Facts::default()), (Status::Unknown, None));
        // G10: another firewall manager.
        let other = |b: Vec<String>| Facts { other_firewall: Some(("ufw".into(), b)), ..Default::default() };
        assert_eq!(find(&other(vec![]), "firewall_other").map(|c| (c.status, c.fix)), Some((Status::Pass, None)));
        let c = find(&other(vec!["8554/tcp".into()]), "firewall_other").unwrap();
        assert_eq!((c.status, c.fix), (Status::Warn, Some("other_firewall_open")));
        assert!(c.detail.contains("ufw blocks 8554/tcp"));
    }

    /// D119: services on old libraries, and a pending kernel.
    #[test]
    fn outdated_services_and_kernel() {
        let nr = |services: Value, reboot: bool| Facts {
            root: Some(json!({ "needrestart": { "services": services }, "hardening": { "reboot_needed": reboot } })),
            ..Default::default()
        };
        assert_eq!(find(&nr(json!([]), false), "services_current").map(|c| c.status), Some(Status::Pass));
        let c = find(&nr(json!([{ "name": "cron" }, { "name": "ssh", "protected": true }]), false), "services_current").unwrap();
        assert_eq!((c.status, c.fix), (Status::Warn, Some("needrestart_restart")));
        assert!(c.detail.starts_with("2 service(s)"));
        let c = find(&nr(json!([{ "name": "tapkvm-server", "protected": true }]), true), "services_current").unwrap();
        assert_eq!(c.fix, None, "only services that restart with the device: nothing to restart now");
        assert_eq!(find(&nr(json!([]), true), "reboot_needed").map(|c| c.status), Some(Status::Warn));
        assert!(find(&nr(json!([]), false), "reboot_needed").is_none());
        assert!(find(&Facts::default(), "services_current").is_none(), "needrestart never ran");
    }

    #[test]
    fn summary_counts_each_status() {
        let checks = evaluate(&Facts::default());
        let s = summary(&checks);
        let total: u64 = ["pass", "warn", "fail", "unknown"].iter().map(|k| s[k].as_u64().unwrap()).sum();
        assert_eq!(total as usize, checks.len());
        assert!(s["unknown"].as_u64().unwrap() > 0, "no root helper in tests");
        // Every offered fix is one the page may ask for.
        for c in &checks {
            if let Some(f) = c.fix {
                assert!(FIXES.contains(&f), "{}: {f}", c.id);
            }
        }
    }
}

#[cfg(test)]
mod fix_state_tests {
    use super::*;

    fn by(f: &Facts, id: &str) -> Check {
        evaluate(f).into_iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{id}"))
    }

    #[test]
    fn linux_account_checks_open_the_linux_users_page() {
        let f = Facts {
            root: Some(json!({ "nopasswd_users": [], "default_passwords": { "empty": [], "well_known": [] } })),
            ..Default::default()
        };
        for id in ["sudo_nopasswd", "default_passwords"] {
            let c = by(&f, id);
            assert_eq!((c.status, c.link), (Status::Pass, Some("system/access")), "{id}");
        }
    }

    /// Accounts that the authenticator rule stops are not named; others are.
    #[test]
    fn remote_access_names_only_accounts_a_password_lets_in() {
        let f = |blocked: &[&str]| Facts {
            web_users: vec![("ann".into(), true, false), ("bob".into(), true, false), ("cat".into(), true, true)],
            remote_access: true,
            remote_page: true,
            require_totp: true,
            remote_admins: vec!["ann".into(), "bob".into(), "cat".into()],
            mfa_blocked: blocked.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let c = by(&f(&["ann"]), "remote_access");
        assert_eq!(c.status, Status::Fail);
        assert!(c.detail.contains("bob") && !c.detail.contains("ann"), "{}", c.detail);
        let c = by(&f(&["ann", "bob"]), "remote_access");
        assert_eq!((c.status, c.fix), (Status::Pass, None));
        assert!(!c.detail.contains("everyone who can open it has"), "ann and bob have none: {}", c.detail);
        assert_eq!(by(&f(&["ann", "bob"]), "mfa").status, Status::Fail, "the authenticator check still names them");
    }

    /// A failed scan shows its reason, also next to an older good report.
    #[test]
    fn a_failed_scan_is_shown() {
        for report in [Value::Null, json!({ "hardening_index": 70, "warnings": [], "suggestions": 0, "finished": "x" })] {
            let f = Facts {
                root: Some(json!({
                    "lynis": { "installed": true, "running": false, "report": report },
                    "fix_results": { "lynis_scan": { "ok": false, "error": "lynis timed out", "at": 1 } },
                })),
                ..Default::default()
            };
            let c = by(&f, "lynis");
            assert!(c.detail.contains("the last scan failed: lynis timed out"), "{}", c.detail);
        }
    }
}
