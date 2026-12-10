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
    pub backup_schedule: Option<String>,
    pub alert_channels: usize,
    pub journal_on_sd: bool,
    pub hotspot_default_password: Option<bool>,
    /// From the root helper (`None` = helper not available).
    pub root: Option<Value>,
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
            "Each person sets it up under Settings → Security (their own account). It can't be turned on for someone else.",
        )
        .link("settings"),
    );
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
                "Passwords can be guessed; keys can't. TapKVM refuses to turn passwords off until someone has a key.",
            )
            .fix("ssh_password_off"),
        ),
        None => v.push(c("ssh_password", "SSH accepts keys only (no passwords)", "CC6.1", Unknown, "root helper not available", "")),
    }
    if let Some(r) = sshd.and_then(|s| s["root_login"].as_str()) {
        v.push(
            c(
                "ssh_root",
                "root can't sign in over SSH with a password",
                "CC6.1",
                if r == "yes" { Fail } else { Pass },
                format!("PermitRootLogin {r}"),
                "Use your own account and sudo; root with a key only at most.",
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
                    "Anyone who gets that account's SSH key gets root without a second step. Turn it off per account under Clients & users → Linux users (keep it while you still need it for scripts).",
                )
                .link("clients"),
            );
        }
        None => v.push(c("sudo_nopasswd", "sudo asks for a password", "CC6.1, CC6.3", Unknown, "root helper not available", "")),
    }
    v.push(c(
        "dev_build",
        "Production build (no one-time sign-in codes)",
        "CC6.1, CC8.1",
        if f.dev_build { Fail } else { Pass },
        if f.dev_build { "this build includes `tapkvm-server admin login-code` (development only)" } else { "not included" },
        "Deploy a normal build: scripts/deploy-pi.sh without --dev-login-code.",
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
            "Turn off Settings → Security → Unencrypted video on the local network, unless this board can't keep up with encryption (try the ChaCha20 cipher setting first).",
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
                "The camera stream is unencrypted; keep it inside your network.",
            )
            .fix("rtsp_local_only"),
        );
    }
    if let Some(d) = f.hotspot_default_password {
        v.push(
            c(
                "hotspot_password",
                "Setup hotspot has its own password",
                "CC6.1",
                if d { Fail } else { Pass },
                if d { "still the default password" } else { "changed from the default" },
                "Anyone nearby who knows the default could join the hotspot while it's on. Settings → Setup hotspot.",
            )
            .link("settings"),
        );
    }
    let fw = root.and_then(|r| r.get("firewall"));
    match fw.and_then(|f| f["has_input_filter"].as_bool()) {
        Some(has) => v.push(c(
            "firewall",
            "Firewall filters incoming connections",
            "CC6.6",
            if has { Pass } else { Warn },
            if has { "an nftables input filter is active" } else { "no input filter: every listening port is reachable on the network" },
            "Optional on a home network. TapKVM listens on 443 (admin page, stream), 80 (redirect), 22 (SSH) and, if on, 8554 (camera).",
        )),
        None => v.push(c("firewall", "Firewall filters incoming connections", "CC6.6", Unknown, "nftables not available", "")),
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
                "self-signed certificate (encrypted; apps pin its fingerprint, browsers warn)"
            },
            "Install a certificate from your own CA or `tailscale cert` under System → TLS certificate.",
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
            "Set an alert channel under Settings → Alerts so failures and lock-outs are noticed.",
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
                "kept on the SD card"
            } else {
                "kept in RAM (lost at reboot); TapKVM's own log and audit trail are saved either way"
            },
            "Settings → Storage. Costs a few SD-card writes an hour.",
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
                (false, _) => "Lynis isn't installed".to_string(),
                (true, None) => "no scan yet".to_string(),
                (true, Some(i)) => format!(
                    "hardening index {i}/100, {} warning(s), {} suggestion(s), {}",
                    l["report"]["warnings"].as_array().map(Vec::len).unwrap_or(0),
                    l["report"]["suggestions"],
                    l["report"]["finished"].as_str().unwrap_or("")
                ),
            },
            "Lynis (open source, by CISOfy) checks hundreds of system settings. Run it after changes; a scan takes several minutes on a Pi Zero.",
        );
        ch.fix = Some(if installed { "lynis_scan" } else { "lynis_install" });
        if l["running"].as_bool() == Some(true) {
            ch.detail = "scan running…".into();
            ch.fix = None;
        }
        v.push(ch);
    }

    // ---- CC8 / A1: change management, availability
    match root.and_then(|r| r["unattended_upgrades"]["enabled"].as_bool()) {
        Some(on) => v.push(
            c(
                "updates",
                "Automatic security updates",
                "CC7.1, CC8.1",
                if on { Pass } else { Warn },
                if on { "unattended-upgrades is on" } else { "security updates are only installed by hand" },
                "Installs Debian security updates daily.",
            )
            .fix("updates_on"),
        ),
        None => v.push(c("updates", "Automatic security updates", "CC7.1, CC8.1", Unknown, "root helper not available", "")),
    }
    v.push(
        c(
            "backups",
            "Scheduled backups",
            "A1.2",
            if f.backup_schedule.as_deref().is_some_and(|s| s != "off" && !s.is_empty()) { Pass } else { Warn },
            match f.backup_schedule.as_deref() {
                Some(s) if s != "off" && !s.is_empty() => format!("{s} backups"),
                _ => "no schedule".into(),
            },
            "System → Scheduled backups, to a USB drive or network share.",
        )
        .link("system"),
    );
    if let Some(w) = root.and_then(|r| r.get("wifi_blocked")).filter(|w| !w.is_null()) {
        let blocked = w["soft"].as_bool() == Some(true) || w["hard"].as_bool() == Some(true);
        v.push(
            c(
                "wifi_blocked",
                "Wi-Fi radio not blocked",
                "A1.1",
                if blocked { Fail } else { Pass },
                if blocked { "Wi-Fi is blocked (rfkill): the box can't join a network or start the setup hotspot" } else { "radio on" },
                "Usually set by a fresh image without a Wi-Fi country.",
            )
            .fix("wifi_unblock"),
        );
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
pub const FIXES: &[&str] = &[
    "ssh_password_off",
    "ssh_root_keys_only",
    "rtsp_local_only",
    "clock_sync",
    "journal_on_sd",
    "lynis_install",
    "lynis_scan",
    "updates_on",
    "wifi_unblock",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn by<'a>(v: &'a [Check], id: &str) -> &'a Check {
        v.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no check {id}"))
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
        assert!(by(&v, "mfa").detail.contains("admin") && !by(&v, "mfa").detail.contains("tv"), "watch-only accounts don't need it");
        assert_eq!(by(&v, "ssh_password").fix, Some("ssh_password_off"));
        assert_eq!(by(&v, "ssh_root").status, Status::Pass);
        assert_eq!(by(&v, "ssh_root").fix, None, "no fix offered for a passing check");
        assert!(by(&v, "sudo_nopasswd").detail.contains("rpi"));
        assert_eq!(by(&v, "dev_build").status, Status::Fail);
        assert_eq!(by(&v, "hotspot_password").status, Status::Fail);
        assert_eq!(by(&v, "lynis").fix, Some("lynis_install"));
        assert_eq!(by(&v, "updates").fix, Some("updates_on"));
        assert!(v.iter().all(|c| c.fix.is_none_or(|f| FIXES.contains(&f))), "every offered fix is allowed");
        let s = summary(&v);
        assert!(s["fail"].as_u64().unwrap() >= 3);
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
}
