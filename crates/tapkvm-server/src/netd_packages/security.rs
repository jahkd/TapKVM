//! The system's own automatic updates (D197): read for System > Jobs, never
//! started or changed here. The Fix on the Compliance page turns them on.

use crate::netd_tools::host;
use crate::system_updates::{Scope, SecurityUpdates};

const APT_LOG: &str = "/var/log/unattended-upgrades/unattended-upgrades.log";

fn read(p: &str) -> String {
    std::fs::read_to_string(host::path(p)).unwrap_or_default()
}

fn mtime(p: &str) -> Option<i64> {
    let t = std::fs::metadata(host::path(p)).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// Properties of a unit; times as Unix seconds.
async fn show(unit: &str, properties: &str) -> String {
    host::run("systemctl", &["show", unit, "--timestamp=unix", &format!("--property={properties}")], 10).await.unwrap_or_default()
}

fn value<'a>(shown: &'a str, key: &str) -> Option<&'a str> {
    shown.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(str::trim)
}

fn time(shown: &str, key: &str) -> Option<i64> {
    value(shown, key)?.strip_prefix('@')?.parse().ok().filter(|t| *t > 0)
}

/// A time property of a timer, as Unix seconds. From D-Bus: `systemctl show`
/// writes these as local text before systemd 258, whatever `--timestamp` says.
async fn timer_time(timer: &str, property: &str) -> Option<i64> {
    let escaped: String =
        timer.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("_{b:02x}") }).collect();
    let object = format!("/org/freedesktop/systemd1/unit/{escaped}");
    let bus = "org.freedesktop.systemd1";
    let out = host::run("busctl", &["get-property", bus, &object, &format!("{bus}.Timer"), property], 10).await.ok()?;
    let us: u64 = out.trim().strip_prefix("t ")?.parse().ok()?;
    // 0 or the highest number: never.
    (us > 0 && us < u64::MAX).then_some((us / 1_000_000) as i64)
}

pub async fn security_status() -> SecurityUpdates {
    let on = crate::netd_compliance::auto_updates().await["enabled"] == true;
    match host::package_manager() {
        "apt" => apt(on).await,
        "dnf" => dnf(on).await,
        _ => SecurityUpdates::default(),
    }
}

async fn apt(on: bool) -> SecurityUpdates {
    let origins = origins(&host::run("apt-config", &["dump", "Unattended-Upgrade"], 20).await.unwrap_or_default());
    let scope = match origins.iter().all(|o| o.to_ascii_lowercase().contains("security")) {
        _ if origins.is_empty() => Scope::Unknown,
        true => Scope::Security,
        false => Scope::More,
    };
    let (last_ok, last_result) = last_apt_run(&read(APT_LOG));
    let next = timer_time("apt-daily-upgrade.timer", "NextElapseUSecRealtime").await;
    SecurityUpdates {
        available: true,
        on,
        program: "unattended-upgrades".into(),
        scope,
        origins,
        last_run: mtime("/var/lib/apt/periodic/upgrade-stamp").max(mtime(APT_LOG)),
        last_ok,
        last_result,
        next_run: next.filter(|_| on),
    }
}

/// The sources in `apt-config dump` that unattended-upgrades may install from.
fn origins(dump: &str) -> Vec<String> {
    let line = |l: &str| {
        let r = l.strip_prefix("Unattended-Upgrade::Origins-Pattern:: ").or(l.strip_prefix("Unattended-Upgrade::Allowed-Origins:: "))?;
        Some(r.trim().trim_end_matches(';').trim_matches('"').to_string())
    };
    dump.lines().filter_map(line).filter(|o| !o.is_empty()).collect()
}

/// The result of the last run in unattended-upgrades' log: its first error, or
/// its last message. Lines are "date time,ms LEVEL text".
fn last_apt_run(log: &str) -> (Option<bool>, String) {
    let lines: Vec<&str> = log.lines().collect();
    let Some(from) = lines.iter().rposition(|l| l.contains("Starting unattended upgrades script")) else { return (None, String::new()) };
    let run: Vec<(&str, &str)> = lines[from + 1..]
        .iter()
        .filter_map(|l| {
            let mut w = l.splitn(4, ' ').skip(2);
            Some((w.next()?, w.next()?))
        })
        .filter(|(level, _)| matches!(*level, "INFO" | "WARNING" | "ERROR"))
        .collect();
    match run.iter().find(|(level, _)| *level == "ERROR") {
        Some((_, text)) => (Some(false), text.to_string()),
        // Only the start: it runs now, or was cut off.
        None => (run.last().map(|_| true), run.last().map(|(_, t)| t.to_string()).unwrap_or_default()),
    }
}

/// A key of dnf-automatic's settings: the admin's file, else the distribution's.
fn dnf_setting(files: &[&str], key: &str) -> Option<String> {
    files.iter().find_map(|f| {
        read(f).lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().to_ascii_lowercase())
        })
    })
}

async fn dnf(on: bool) -> SecurityUpdates {
    // The timers of dnf 5 and dnf 4, as the check on the Compliance page knows them.
    let timers = ["dnf5-automatic", "dnf-automatic", "dnf-automatic-install"];
    let mut name = timers[0];
    for t in timers {
        if crate::netd_compliance::unit_enabled(&format!("{t}.timer")).await {
            name = t;
            break;
        }
    }
    let files: &[&str] = if name.starts_with("dnf5") {
        &["/etc/dnf/dnf5-plugins/automatic.conf", "/usr/share/dnf5/dnf5-plugins/automatic.conf"]
    } else {
        &["/etc/dnf/automatic.conf"]
    };
    let yes = |v: Option<String>| v.is_some_and(|v| matches!(v.as_str(), "yes" | "true" | "1" | "on"));
    let installs = name == "dnf-automatic-install" || yes(dnf_setting(files, "apply_updates"));
    let scope = match dnf_setting(files, "upgrade_type").as_deref() {
        _ if !installs => Scope::NotInstalled,
        Some("security") => Scope::Security,
        _ => Scope::All,
    };
    let timer = format!("{name}.timer");
    let next = timer_time(&timer, "NextElapseUSecRealtime").await;
    let started = timer_time(&timer, "LastTriggerUSec").await;
    let service = show(&format!("{name}.service"), "ExecMainExitTimestamp,ExecMainStatus").await;
    // systemd forgets the result at a restart; the time of the last start stays.
    let ended = time(&service, "ExecMainExitTimestamp");
    let last_ok = ended.and(value(&service, "ExecMainStatus")).map(|s| s == "0");
    SecurityUpdates {
        available: true,
        on,
        program: "dnf-automatic".into(),
        scope,
        origins: vec![],
        last_run: ended.or(started),
        last_ok,
        last_result: match last_ok {
            Some(true) => "finished".into(),
            Some(false) => format!("failed with code {}", value(&service, "ExecMainStatus").unwrap_or("?")),
            None => String::new(),
        },
        next_run: next.filter(|_| on),
    }
}
