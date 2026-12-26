//! Security and maintenance tools from Lynis findings, root side (DECISIONS.md D119).
//!
//! | tool | Lynis | what TapKVM does with it |
//! |---|---|---|
//! | `fail2ban` | DEB-0880 | SSH jail (hardening item `fail2ban_on`); jails, bans, unban and limits on its own page |
//! | `needrestart` | DEB-0831 | which services still run old libraries; restart them one by one; list-only or automatic |
//! | `apt-listbugs` | DEB-0810 | critical Debian bugs of pending updates, before they are installed |
//! | `libpam-tmpdir` | DEB-0280 | a private `$TMPDIR` per login session (terminal, SSH) |
//!
//! Installing goes through the hardening items (`netd_hardening`), so the daily
//! "Keep hardening applied" job keeps an installed tool installed. Removing
//! goes through [`remove`]; the server then forgets the item, or that job would
//! put it straight back.
//!
//! Conflicts handled here, not left to chance:
//! - needrestart never restarts TapKVM itself or the network stack, in either
//!   mode: a restart of `tapkvm-server` mid-update would cut the web terminal
//!   the update runs in, and NetworkManager or wpa_supplicant would drop the
//!   Wi-Fi the page is reached over. Its kernel and microcode pop-ups are off.
//! - Package installs TapKVM runs itself (Fix buttons, these tools) pass
//!   `NEEDRESTART_MODE=l`, `APT_LISTBUGS_FRONTEND=none` and
//!   `DEBIAN_FRONTEND=noninteractive` (`netd_compliance::install_packages`):
//!   nothing may stop to ask a question no one can answer.
//! - fail2ban never bans the device itself (`ignoreip` always holds loopback),
//!   lives in its own nftables table (TapKVM's firewall only ever replaces
//!   `inet tapkvm`), and keeps the admin's limits when the daily job re-applies it.
//! - apt-listbugs and libpam-tmpdir exist only on Debian-family systems; on
//!   others they are reported unsupported, never attempted.

#[cfg(unix)]
use serde_json::{Value, json};

#[cfg(unix)]
#[cfg(unix)]
#[path = "netd_host.rs"]
pub(crate) mod host;

/// The tools this module manages.
pub const TOOLS: &[&str] = &["fail2ban", "needrestart", "apt-listbugs", "libpam-tmpdir"];

#[cfg(unix)]
pub const NEEDRESTART_CONF: &str = "/etc/needrestart/conf.d/tapkvm.conf";
#[cfg(unix)]
const LISTBUGS_RESULT: &str = "/run/tapkvm-netd/listbugs.json";
#[cfg(unix)]
const NEEDRESTART_CACHE: &str = "/run/tapkvm-netd/needrestart.json";

/// The hardening item that installs a tool (D102 framework).
pub fn hardening_id(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "fail2ban" => "fail2ban_on",
        "needrestart" => "needrestart_on",
        "apt-listbugs" => "listbugs_on",
        "libpam-tmpdir" => "pam_tmpdir_on",
        _ => return None,
    })
}

#[cfg(unix)]
/// Can this tool be used with this package manager?
pub fn supported(tool: &str, pm: &str) -> bool {
    match tool {
        "fail2ban" => matches!(pm, "apt" | "dnf" | "pacman"),
        // Packaged for Debian/Ubuntu and Fedora/EPEL; not in Arch's main repositories.
        "needrestart" => matches!(pm, "apt" | "dnf"),
        "apt-listbugs" | "libpam-tmpdir" => pm == "apt",
        _ => false,
    }
}

#[cfg(unix)]
/// [`supported`] narrowed to an operating system (`os`: the profile id in
/// `distros/`). apt-listbugs asks Debian's bug tracker, which knows nothing
/// about Ubuntu's packages, and it does not install cleanly there (D121).
pub fn supported_on(tool: &str, pm: &str, os: &str) -> bool {
    supported(tool, pm) && !(tool == "apt-listbugs" && os == "ubuntu")
}

#[cfg(unix)]
/// Can this system have `tool`?
pub fn supported_here(tool: &str) -> bool {
    #[cfg(unix)]
    return supported_on(tool, host::package_manager(), host::os_id());
    #[cfg(not(unix))]
    supported_on(tool, crate::modules::package_manager(), crate::distro::current().map_or("", |o| o.id.as_str()))
}

#[cfg(unix)]
/// Package name of a tool for a package manager.
pub fn package(tool: &str) -> &'static str {
    match tool {
        "fail2ban" => "fail2ban",
        "needrestart" => "needrestart",
        "apt-listbugs" => "apt-listbugs",
        _ => "libpam-tmpdir",
    }
}

// ------------------------------------------------------------- needrestart

#[cfg(unix)]
/// Services needrestart must never restart (see the module comment).
pub const NEVER_RESTART: &[&str] =
    &["tapkvm-", "NetworkManager", "wpa_supplicant", "systemd-networkd", "hostapd", "dnsmasq", "systemd-logind", "getty@", "user@"];

#[cfg(unix)]
/// Is this service one TapKVM refuses to restart from the page?
pub fn protected_service(svc: &str) -> bool {
    NEVER_RESTART.iter().any(|p| svc.starts_with(p))
}

#[cfg(unix)]
/// needrestart's drop-in: `l` = only list, `a` = restart automatically after upgrades.
pub fn needrestart_text(mode: &str) -> String {
    let mut t = String::from("# Managed by TapKVM (System → Restarts, DECISIONS.md D119).\n");
    t += crate::netd_hardening::UNDO;
    t += &format!("$nrconf{{restart}} = '{}';\n", if mode == "a" { "a" } else { "l" });
    // -1: hints in the output, never a pop-up (the web terminal). Unless a
    // distribution file turned them off: Raspberry Pi OS's rpi-kernel.conf (read
    // before ours) sets 0 because needrestart misreads its kernel flavours.
    t += "$nrconf{kernelhints} = -1 if ($nrconf{kernelhints} // 1) != 0;\n$nrconf{ucodehints} = 0;\n";
    for p in NEVER_RESTART {
        let re = p.replace('@', "\\@");
        t += &format!("$nrconf{{override_rc}}->{{qr(^{re})}} = 0;\n");
    }
    t
}

#[cfg(unix)]
/// The mode in our drop-in ("l" when missing or unreadable).
pub fn needrestart_mode_of(text: &str) -> &'static str {
    if text.contains("$nrconf{restart} = 'a';") { "a" } else { "l" }
}

#[cfg(unix)]
/// Parse `needrestart -b` (batch) output.
pub fn parse_needrestart(out: &str) -> Value {
    let mut services = vec![];
    let mut sessions = vec![];
    let (mut kcur, mut kexp, mut ksta, mut ucsta) = (String::new(), String::new(), 0i64, 0i64);
    for l in out.lines() {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim();
        match k.trim() {
            "NEEDRESTART-KCUR" => kcur = v.into(),
            "NEEDRESTART-KEXP" => kexp = v.into(),
            "NEEDRESTART-KSTA" => ksta = v.parse().unwrap_or(0),
            "NEEDRESTART-UCSTA" => ucsta = v.parse().unwrap_or(0),
            "NEEDRESTART-SVC" if !v.is_empty() => services.push(json!({ "name": v, "protected": protected_service(v) })),
            "NEEDRESTART-SESS" if !v.is_empty() => sessions.push(v.to_string()),
            _ => {}
        }
    }
    // Raspberry Pi OS installs every flavour of one kernel (rpi-v6, -v7, -v8,
    // -2712) and needrestart "expects" the highest, which this board may not
    // even run: only a newer kernel of the running family waits (D197).
    if ksta >= 2 && !kcur.is_empty() && kcur != kexp && !crate::kernels::newer(&kcur, &kexp) {
        ksta = 1;
    }
    json!({
        "kernel": { "running": kcur, "expected": kexp,
            // 0 unknown, 1 current, 2 ABI-compatible upgrade, 3 newer version installed
            "status": ksta, "reboot": ksta >= 2 },
        "microcode_reboot": ucsta >= 2,
        "services": services,
        "sessions": sessions,
    })
}

#[cfg(unix)]
/// A systemd unit name as needrestart reports it (no paths, no options).
pub fn valid_unit(u: &str) -> bool {
    !u.is_empty()
        && u.len() <= 128
        && !u.starts_with('-')
        && u.bytes().all(|c| c.is_ascii_alphanumeric() || b"@._-:\\".contains(&c))
        && u.ends_with(".service")
}

// ---------------------------------------------------------------- fail2ban

/// What the fail2ban limits may be: (lowest, highest) each, and how many
/// never-banned addresses (the page checks the same, pure.js FORM_LIMITS).
pub struct F2bLimits {
    pub maxretry: (u32, u32),
    pub findtime_min: (u32, u32),
    pub bantime_min: (u32, u32),
    pub ignoreip_max: usize,
}
pub const F2B_LIMITS: F2bLimits = F2bLimits { maxretry: (2, 20), findtime_min: (1, 1440), bantime_min: (1, 10080), ignoreip_max: 20 };

/// The admin's fail2ban limits (written to `netd_hardening::FAIL2BAN_FILE`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct F2b {
    pub maxretry: u32,
    pub findtime_min: u32,
    pub bantime_min: u32,
    /// Extra addresses or networks that are never banned (loopback always is).
    pub ignoreip: Vec<String>,
}
impl Default for F2b {
    fn default() -> Self {
        F2b { maxretry: 5, findtime_min: 10, bantime_min: 60, ignoreip: vec![] }
    }
}
impl F2b {
    /// Refuse values that would lock everyone out or ban no one.
    pub fn validate(&self) -> anyhow::Result<()> {
        let l = F2B_LIMITS;
        let within = |v: u32, (lo, hi): (u32, u32)| (lo..=hi).contains(&v);
        anyhow::ensure!(within(self.maxretry, l.maxretry), "failed logins before a ban: 2 to 20");
        anyhow::ensure!(within(self.findtime_min, l.findtime_min), "counting window: 1 minute to 24 hours");
        anyhow::ensure!(within(self.bantime_min, l.bantime_min), "ban length: 1 minute to 7 days");
        anyhow::ensure!(self.ignoreip.len() <= l.ignoreip_max, "at most 20 never-banned addresses");
        for a in &self.ignoreip {
            anyhow::ensure!(valid_net(a), "'{a}' is not an IP address or network");
        }
        Ok(())
    }
    #[cfg(unix)]
    /// Read the limits back from our jail file (defaults for anything missing).
    pub fn parse(text: &str) -> F2b {
        let mut f = F2b::default();
        let num = |v: &str| -> Option<u32> {
            let v = v.trim();
            if let Some(h) = v.strip_suffix('h') {
                h.parse::<u32>().ok().map(|h| h * 60)
            } else if let Some(d) = v.strip_suffix('d') {
                d.parse::<u32>().ok().map(|d| d * 1440)
            } else {
                v.strip_suffix('m').unwrap_or(v).parse().ok()
            }
        };
        for l in text.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            match k.trim() {
                "maxretry" => f.maxretry = v.trim().parse().unwrap_or(f.maxretry),
                "findtime" => f.findtime_min = num(v).unwrap_or(f.findtime_min),
                "bantime" => f.bantime_min = num(v).unwrap_or(f.bantime_min),
                "ignoreip" => {
                    f.ignoreip = v.split_whitespace().filter(|a| !LOOPBACK.contains(a)).map(String::from).collect();
                }
                _ => {}
            }
        }
        f
    }
}
#[cfg(unix)]
const LOOPBACK: &[&str] = &["127.0.0.1/8", "::1"];

/// An IPv4/IPv6 address, optionally with a /prefix.
pub fn valid_net(s: &str) -> bool {
    let (ip, pfx) = match s.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (s, None),
    };
    let Ok(ip) = ip.parse::<std::net::IpAddr>() else { return false };
    match pfx {
        None => true,
        Some(p) => p.parse::<u8>().is_ok_and(|p| p <= if ip.is_ipv4() { 32 } else { 128 }),
    }
}

#[cfg(unix)]
/// The jail file text for these limits.
pub fn fail2ban_text(nft: bool, f: &F2b) -> String {
    let mut ign: Vec<&str> = LOOPBACK.to_vec();
    ign.extend(f.ignoreip.iter().map(String::as_str));
    format!(
        "# Managed by TapKVM (Security checks → Fail2ban, DECISIONS.md D102, D119).\n{}[DEFAULT]\nbantime = {}m\nfindtime = {}m\nmaxretry = {}\nignoreip = {}\nbanaction = {}\n\n[sshd]\nenabled = true\nbackend = systemd\n",
        crate::netd_hardening::UNDO,
        f.bantime_min,
        f.findtime_min,
        f.maxretry,
        ign.join(" "),
        if nft { "nftables-multiport" } else { "iptables-multiport" }
    )
}

#[cfg(unix)]
/// `key: value` pairs of `fail2ban-client status [jail]` (tree drawing removed).
fn f2b_fields(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|l| {
            let l = l.trim_start_matches(|c: char| " |`-".contains(c));
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}
#[cfg(unix)]
/// Jail names from `fail2ban-client status`.
pub fn parse_jail_list(out: &str) -> Vec<String> {
    f2b_fields(out)
        .into_iter()
        .find(|(k, _)| k == "Jail list")
        .map(|(_, v)| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}
#[cfg(unix)]
/// One jail from `fail2ban-client status <jail>`.
pub fn parse_jail(name: &str, out: &str) -> Value {
    let f = f2b_fields(out);
    let get = |k: &str| f.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let n = |k: &str| get(k).parse::<u64>().unwrap_or(0);
    json!({
        "name": name,
        "failed_now": n("Currently failed"),
        "failed_total": n("Total failed"),
        "banned_now": n("Currently banned"),
        "banned_total": n("Total banned"),
        "banned": get("Banned IP list").split_whitespace().collect::<Vec<_>>(),
    })
}
#[cfg(unix)]
/// A jail name as fail2ban prints it.
pub fn valid_jail(j: &str) -> bool {
    !j.is_empty() && j.len() <= 64 && j.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

// ------------------------------------------------------------ apt-listbugs

#[cfg(unix)]
/// Package names from `apt list --upgradable`.
pub fn parse_upgradable(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.split_once('/').map(|(n, _)| n.trim().to_string()))
        .filter(|n| crate::netd_compliance::valid_package(n))
        .collect()
}
#[cfg(unix)]
/// Bugs from `apt-listbugs list` output: `[{package, severity, id, title}]`.
pub fn parse_listbugs(out: &str) -> Vec<Value> {
    let mut v = vec![];
    let (mut pkg, mut sev) = (String::new(), String::new());
    for l in out.lines() {
        if let Some(i) = l.find(" bugs of ") {
            sev = l[..i].trim().to_string();
            pkg = l[i + 9..].split_whitespace().next().unwrap_or("").to_string();
        } else if let Some(h) = l.find('#') {
            let rest = &l[h + 1..];
            let (id, title) = rest.split_once(" - ").unwrap_or((rest, ""));
            if let Ok(id) = id.trim().parse::<u64>() {
                v.push(json!({ "package": pkg, "severity": sev, "id": id, "title": title.trim() }));
            }
        }
    }
    v
}

// ------------------------------------------------------------- root actions

#[cfg(unix)]
async fn installed(tool: &str) -> bool {
    crate::netd_compliance::installed_pkg(package(tool)).await
}
#[cfg(unix)]
fn read(p: &str) -> String {
    std::fs::read_to_string(host::path(p)).unwrap_or_default()
}

#[cfg(unix)]
/// Every tool: supported here?, installed?, and its own small facts.
pub async fn status() -> anyhow::Result<Value> {
    let pm = host::package_manager();
    let mut out = serde_json::Map::new();
    for t in TOOLS {
        let sup = supported_here(t);
        let inst = sup && installed(t).await;
        let mut v = json!({ "supported": sup, "installed": inst, "package": package(t), "hardening": hardening_id(t) });
        match *t {
            "fail2ban" if inst => {
                v["active"] = json!(host::run("systemctl", &["is-active", "fail2ban"], 10).await.is_ok());
                v["managed"] = json!(host::path(crate::netd_hardening::FAIL2BAN_FILE).exists());
            }
            "needrestart" if inst => {
                v["mode"] = json!(needrestart_mode_of(&read(NEEDRESTART_CONF)));
                v["managed"] = json!(host::path(NEEDRESTART_CONF).exists());
            }
            "libpam-tmpdir" if inst => v["active"] = json!(pam_tmpdir_active()),
            _ => {}
        }
        out.insert(t.to_string(), v);
    }
    let mem_mb = read("/proc/meminfo")
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        .map(|k| k / 1024);
    // An install started by a Fix (or the daily job) is running: packages take minutes on small boards.
    let busy = host::path("/run/tapkvm-netd/busy/hardening").exists();
    Ok(json!({ "pm": pm, "tools": out, "mem_mb": mem_mb, "busy": busy, "needrestart_last": needrestart_cached() }))
}

#[cfg(unix)]
/// Is pam_tmpdir in the session stack (Debian: `common-session`)?
pub fn pam_tmpdir_active() -> bool {
    read("/etc/pam.d/common-session").lines().any(|l| !l.trim_start().starts_with('#') && l.contains("pam_tmpdir.so"))
}

#[cfg(unix)]
/// Remove a tool and TapKVM's file for it.
pub async fn remove(tool: &str) -> anyhow::Result<Value> {
    use host::run;
    anyhow::ensure!(TOOLS.contains(&tool), "unknown tool");
    anyhow::ensure!(supported_here(tool), "{tool} is not available on this system");
    if tool == "fail2ban" {
        let _ = run("systemctl", &["disable", "--now", "fail2ban"], 300).await;
        let _ = std::fs::remove_file(host::path(crate::netd_hardening::FAIL2BAN_FILE));
    }
    if tool == "needrestart" {
        let _ = std::fs::remove_file(host::path(NEEDRESTART_CONF));
    }
    if tool == "apt-listbugs" {
        let _ = std::fs::remove_file(host::path(LISTBUGS_RESULT));
    }
    if installed(tool).await {
        crate::netd_compliance::remove_packages(&[package(tool)]).await?;
    }
    if tool == "needrestart" {
        // Its last list too: the security checks read it for two days.
        let _ = std::fs::remove_file(host::path(NEEDRESTART_CACHE));
    }
    Ok(json!({ "removed": tool }))
}

#[cfg(unix)]
/// fail2ban: jails, their bans and the limits in our jail file.
pub async fn fail2ban_status() -> anyhow::Result<Value> {
    use host::run;
    let limits = F2b::parse(&read(crate::netd_hardening::FAIL2BAN_FILE));
    if !installed("fail2ban").await {
        return Ok(json!({ "installed": false, "limits": limits }));
    }
    let active = run("systemctl", &["is-active", "fail2ban"], 10).await.is_ok();
    let mut jails = vec![];
    if active {
        let list = run("fail2ban-client", &["status"], 15).await.map(|o| parse_jail_list(&o)).unwrap_or_default();
        for j in list.iter().filter(|j| valid_jail(j)) {
            if let Ok(o) = run("fail2ban-client", &["status", j], 15).await {
                jails.push(parse_jail(j, &o));
            }
        }
    }
    Ok(
        json!({ "installed": true, "active": active, "managed": host::path(crate::netd_hardening::FAIL2BAN_FILE).exists(), "jails": jails, "limits": limits }),
    )
}

#[cfg(unix)]
pub async fn fail2ban_unban(jail: &str, ip: &str) -> anyhow::Result<Value> {
    anyhow::ensure!(valid_jail(jail), "not a jail name");
    anyhow::ensure!(ip.parse::<std::net::IpAddr>().is_ok(), "not an IP address");
    host::run("fail2ban-client", &["set", jail, "unbanip", ip], 15).await?;
    Ok(json!({ "unbanned": ip, "jail": jail }))
}

#[cfg(unix)]
/// New limits: rewrite our jail file and reload fail2ban.
pub async fn fail2ban_settings(f: &F2b) -> anyhow::Result<Value> {
    f.validate()?;
    anyhow::ensure!(installed("fail2ban").await, "fail2ban is not installed");
    let nft = host::run("nft", &["--version"], 5).await.is_ok();
    crate::netd_hardening::put_file(crate::netd_hardening::FAIL2BAN_FILE, &fail2ban_text(nft, f))?;
    host::run("fail2ban-client", &["reload"], 180).await?;
    Ok(json!({ "limits": f }))
}

/// One needrestart scan at a time (P-B13): it reads every process as root
/// for up to two minutes, and the dashboard, the page and the daily job may
/// all ask at once.
#[cfg(unix)]
static NR_SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// A kept result younger than this answers instead of a new scan.
#[cfg(unix)]
const NR_FRESH_SECS: i64 = 60;

#[cfg(unix)]
/// needrestart: kernel, microcode and services that still run old libraries.
/// Callers at the same time wait for one scan and share it; within a minute
/// of the last one, the kept result answers (unless a restart since made it
/// out of date).
pub async fn needrestart_status() -> anyhow::Result<Value> {
    let _one = NR_SCAN.lock().await;
    let kept: Value = serde_json::from_str(&read(NEEDRESTART_CACHE)).unwrap_or(Value::Null);
    let age = kept["checked"].as_i64().map(|t| crate::db::unix_now() - t);
    if kept["installed"] == json!(true) && kept["stale"] != json!(true) && age.is_some_and(|a| (0..NR_FRESH_SECS).contains(&a)) {
        return Ok(kept);
    }
    if !installed("needrestart").await {
        let _ = std::fs::remove_file(host::path(NEEDRESTART_CACHE));
        return Ok(json!({ "installed": false }));
    }
    // -b batch output, -r l: list only, whatever the configured mode.
    let out = host::run("needrestart", &["-b", "-r", "l"], 120).await?;
    let mut v = parse_needrestart(&out);
    // needrestart names the highest kernel of all families, so it can miss the
    // one that this board waits for.
    if let Some(k) = crate::kernels::newest_waiting() {
        v["kernel"] = json!({ "running": crate::kernels::running(), "expected": k, "status": 3, "reboot": true });
    }
    v["installed"] = json!(true);
    v["mode"] = json!(needrestart_mode_of(&read(NEEDRESTART_CONF)));
    v["checked"] = json!(crate::db::unix_now());
    keep_needrestart(&v);
    Ok(v)
}

#[cfg(unix)]
/// Keep a needrestart result: written aside and renamed, so a reader never
/// sees half a file.
fn keep_needrestart(v: &Value) {
    let cache = host::path(NEEDRESTART_CACHE);
    if let Some(d) = cache.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = cache.with_extension("json.tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &cache);
    }
}

#[cfg(unix)]
/// A service was restarted: the kept list is out of date, so the next caller scans.
fn needrestart_outdated() {
    let mut v: Value = serde_json::from_str(&read(NEEDRESTART_CACHE)).unwrap_or(Value::Null);
    if v.is_object() {
        v["stale"] = json!(true);
        keep_needrestart(&v);
    }
}

#[cfg(unix)]
/// The last check if it is under two days old, for the security checks.
pub fn needrestart_cached() -> Value {
    let v: Value = serde_json::from_str(&read(NEEDRESTART_CACHE)).unwrap_or(Value::Null);
    let fresh = v["checked"].as_i64().is_some_and(|t| crate::db::unix_now() - t < 2 * 86400);
    if fresh && v["installed"] == json!(true) { v } else { Value::Null }
}

#[cfg(unix)]
/// Restart one service needrestart lists; protected ones are refused.
pub async fn needrestart_restart(service: &str) -> anyhow::Result<Value> {
    anyhow::ensure!(valid_unit(service), "not a service name");
    anyhow::ensure!(
        !protected_service(service),
        "{service} is not restarted from here: it is TapKVM itself or the network the page uses. Restart the device instead (System → Maintenance)."
    );
    let now = needrestart_status().await?;
    let listed = now["services"].as_array().is_some_and(|a| a.iter().any(|s| s["name"] == json!(service)));
    anyhow::ensure!(listed, "{service} does not need a restart");
    host::run("systemctl", &["restart", service], 120).await?;
    needrestart_outdated();
    Ok(json!({ "restarted": service }))
}

#[cfg(unix)]
/// The security check's Fix: restart every listed service except the protected ones.
pub async fn restart_all_listed() -> anyhow::Result<Value> {
    let now = needrestart_status().await?;
    let mut done = vec![];
    let mut failed = vec![];
    for s in now["services"].as_array().cloned().unwrap_or_default() {
        let name = s["name"].as_str().unwrap_or_default().to_string();
        if s["protected"] == json!(true) || !valid_unit(&name) {
            continue;
        }
        match host::run("systemctl", &["restart", &name], 120).await {
            Ok(_) => done.push(name),
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    if !done.is_empty() {
        needrestart_outdated();
    }
    anyhow::ensure!(failed.is_empty(), "restarted {}, failed: {}", done.len(), failed.join(", "));
    Ok(json!({ "restarted": done, "message": format!("restarted {} service(s)", done.len()) }))
}

#[cfg(unix)]
pub async fn needrestart_mode(mode: &str) -> anyhow::Result<Value> {
    anyhow::ensure!(mode == "l" || mode == "a", "mode is 'l' (list only) or 'a' (automatic)");
    anyhow::ensure!(installed("needrestart").await, "needrestart is not installed");
    crate::netd_hardening::put_file(NEEDRESTART_CONF, &needrestart_text(mode))?;
    needrestart_outdated();
    Ok(json!({ "mode": mode }))
}

#[cfg(unix)]
/// Start a check of pending updates against Debian's bug tracker (needs the
/// internet; can take a minute). The result is kept for [`listbugs_result`].
pub fn listbugs_check() -> anyhow::Result<Value> {
    crate::netd_compliance::in_background("listbugs", async {
        use host::run;
        anyhow::ensure!(installed("apt-listbugs").await, "apt-listbugs is not installed");
        let up = run("apt", &["list", "--upgradable"], 60).await.unwrap_or_default();
        let pkgs = parse_upgradable(&up);
        let mut res = json!({ "at": crate::db::unix_now(), "packages": pkgs.len(), "bugs": [] });
        if !pkgs.is_empty() {
            let mut args = vec!["-s", "critical,grave,serious", "-q", "list"];
            args.extend(pkgs.iter().take(300).map(String::as_str));
            let out = run("apt-listbugs", &args, 240).await?;
            res["bugs"] = json!(parse_listbugs(&out));
        }
        let result = host::path(LISTBUGS_RESULT);
        if let Some(d) = result.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&result, res.to_string())?;
        Ok(json!({}))
    })
}

#[cfg(unix)]
/// The last check (null before the first), and whether one is running.
pub fn listbugs_result() -> anyhow::Result<Value> {
    let last: Value = serde_json::from_str(&read(LISTBUGS_RESULT)).unwrap_or(Value::Null);
    let running = host::path("/run/tapkvm-netd/busy/listbugs").exists();
    let failed: Value = serde_json::from_str(&read("/run/tapkvm-netd/fix-results/listbugs")).unwrap_or(Value::Null);
    Ok(json!({ "last": last, "running": running, "outcome": failed }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_follows_the_package_manager() {
        for pm in ["apt", "dnf", "pacman"] {
            assert!(supported("fail2ban", pm), "{pm}");
        }
        assert!(supported("needrestart", "dnf") && !supported("needrestart", "pacman"));
        assert!(supported("apt-listbugs", "apt") && !supported("apt-listbugs", "dnf"));
        assert!(supported_on("apt-listbugs", "apt", "debian") && supported_on("apt-listbugs", "apt", "raspios"));
        assert!(!supported_on("apt-listbugs", "apt", "ubuntu"), "Debian's bug tracker only");
        assert!(supported_on("fail2ban", "apt", "ubuntu") && supported_on("libpam-tmpdir", "apt", "ubuntu"));
        assert!(supported("libpam-tmpdir", "apt") && !supported("libpam-tmpdir", "dnf"));
        assert!(TOOLS.iter().all(|t| !supported(t, "")), "no package manager: nothing");
        assert!(TOOLS.iter().all(|t| hardening_id(t).is_some_and(|h| crate::compliance::HARDENING.contains(&h))));
    }

    #[test]
    fn needrestart_never_touches_tapkvm_or_the_network() {
        for m in ["l", "a"] {
            let t = needrestart_text(m);
            assert!(t.contains("$nrconf{override_rc}->{qr(^tapkvm-)} = 0;"), "{t}");
            assert!(t.contains("qr(^NetworkManager)") && t.contains("qr(^wpa_supplicant)"));
            // No pop-ups in the web terminal, and a distribution's own "off"
            // (Raspberry Pi OS's rpi-kernel.conf, loaded before ours) stays off.
            assert!(t.contains("$nrconf{kernelhints} = -1 if ($nrconf{kernelhints} // 1) != 0;"), "{t}");
            assert_eq!(needrestart_mode_of(&t), m);
        }
        assert!(needrestart_text("x").contains("'l'"), "anything else = list only");
        assert!(needrestart_text("a").contains("qr(^getty\\@)"), "@ escaped for Perl");
        assert_eq!(needrestart_mode_of(""), "l");
        assert!(protected_service("tapkvm-server.service") && protected_service("NetworkManager.service"));
        assert!(!protected_service("ssh.service") && !protected_service("cron.service"));
    }

    #[test]
    fn needrestart_batch_output_is_read() {
        let out = "NEEDRESTART-VER: 3.6\nNEEDRESTART-KCUR: 6.6.51+rpt-rpi-v6\nNEEDRESTART-KEXP: 6.6.62+rpt-rpi-v6\nNEEDRESTART-KSTA: 3\nNEEDRESTART-UCSTA: 0\nNEEDRESTART-SVC: ssh.service\nNEEDRESTART-SVC: tapkvm-server.service\nNEEDRESTART-SESS: rpi @ session #3\n";
        let v = parse_needrestart(out);
        assert_eq!(v["kernel"]["reboot"], json!(true));
        assert_eq!(v["kernel"]["expected"], json!("6.6.62+rpt-rpi-v6"));
        assert_eq!(v["services"].as_array().unwrap().len(), 2);
        assert_eq!(v["services"][1]["protected"], json!(true), "the page shows it but can't restart it");
        assert_eq!(v["sessions"][0], json!("rpi @ session #3"));
        // Raspberry Pi OS installs every flavour of one kernel (v6, v7, v8) and
        // needrestart "expects" the highest: a Pi Zero W on v6 is not waiting
        // for a restart (1.0.18 on the Pi; forum thread 384034: 6.6.74-v8+ vs
        // 6.6.74+rpt-rpi-v8). Only a new version number is a pending update.
        for (cur, exp) in [
            ("6.18.65+rpt-rpi-v6", "6.18.65+rpt-rpi-v8"),
            ("6.6.74-v8+", "6.6.74+rpt-rpi-v8"),
            ("6.6.74+rpt-rpi-v7", "6.6.74+rpt-rpi-2712"),
            // Another family may also be newer: this board cannot start it (D197).
            ("6.18.65+rpt-rpi-v6", "6.18.70+rpt-rpi-v8"),
        ] {
            let v = parse_needrestart(&format!("NEEDRESTART-KCUR: {cur}\nNEEDRESTART-KEXP: {exp}\nNEEDRESTART-KSTA: 3\n"));
            assert_eq!(v["kernel"]["reboot"], json!(false), "{cur} vs {exp}");
            assert_eq!(v["kernel"]["status"], json!(1), "shown as the newest installed: {cur} vs {exp}");
        }
        for (cur, exp) in [
            ("6.18.65+rpt-rpi-v6", "6.18.70+rpt-rpi-v6"),
            ("6.12.48+deb13-amd64", "6.12.57+deb13-amd64"),
            ("6.8.0-45-generic", "6.8.0-47-generic"),
            ("6.11.4-301.fc41.x86_64", "6.11.6-300.fc41.x86_64"),
        ] {
            let v = parse_needrestart(&format!("NEEDRESTART-KCUR: {cur}\nNEEDRESTART-KEXP: {exp}\nNEEDRESTART-KSTA: 3\n"));
            assert_eq!(v["kernel"]["reboot"], json!(true), "a real update: {cur} -> {exp}");
        }
        let clean = parse_needrestart("NEEDRESTART-KSTA: 1\n");
        assert_eq!(clean["kernel"]["reboot"], json!(false));
        assert!(clean["services"].as_array().unwrap().is_empty());
    }

    #[test]
    fn unit_names_are_plain() {
        assert!(valid_unit("ssh.service") && valid_unit("getty@tty1.service") && valid_unit("systemd-journald.service"));
        for bad in ["", "ssh", "-ssh.service", "../x.service", "a b.service", "x.service;rm"] {
            assert!(!valid_unit(bad), "{bad}");
        }
    }

    #[test]
    fn fail2ban_limits_round_trip_and_keep_loopback() {
        let f = F2b { maxretry: 3, findtime_min: 30, bantime_min: 1440, ignoreip: vec!["192.168.1.0/24".into(), "fd00::1".into()] };
        f.validate().unwrap();
        let t = fail2ban_text(true, &f);
        assert!(t.contains("ignoreip = 127.0.0.1/8 ::1 192.168.1.0/24 fd00::1"), "{t}");
        assert!(t.contains("nftables-multiport") && t.starts_with("# Managed by TapKVM"));
        assert_eq!(F2b::parse(&t), f, "the daily re-apply keeps the admin's limits");
        assert!(fail2ban_text(false, &F2b::default()).contains("iptables-multiport"));
        // The file written by 1.0.0 (hours) still reads correctly.
        let old = "[DEFAULT]\nbantime = 1h\nfindtime = 10m\nmaxretry = 5\n";
        assert_eq!(F2b::parse(old), F2b::default());
        assert_eq!(F2b::parse(""), F2b::default());
    }

    #[test]
    fn fail2ban_limits_that_would_misbehave_are_refused() {
        let ok = F2b::default();
        for bad in [
            F2b { maxretry: 1, ..ok.clone() },
            F2b { maxretry: 50, ..ok.clone() },
            F2b { bantime_min: 0, ..ok.clone() },
            F2b { findtime_min: 5000, ..ok.clone() },
            F2b { ignoreip: vec!["example.com".into()], ..ok.clone() },
            F2b { ignoreip: vec!["10.0.0.0/33".into()], ..ok.clone() },
            F2b { ignoreip: vec!["1.2.3.4 5.6.7.8".into()], ..ok.clone() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(valid_net("10.0.0.0/8") && valid_net("::1") && valid_net("2001:db8::/32"));
    }

    #[test]
    fn fail2ban_client_output_is_read() {
        let s = "Status\n|- Number of jail:\t2\n`- Jail list:\tsshd, recidive\n";
        assert_eq!(parse_jail_list(s), vec!["sshd", "recidive"]);
        let j = "Status for the jail: sshd\n|- Filter\n|  |- Currently failed:\t2\n|  |- Total failed:\t17\n|  `- Journal matches:\t_SYSTEMD_UNIT=sshd.service + _COMM=sshd\n`- Actions\n   |- Currently banned:\t2\n   |- Total banned:\t4\n   `- Banned IP list:\t203.0.113.7 2001:db8::5\n";
        let v = parse_jail("sshd", j);
        assert_eq!(v["failed_now"], json!(2));
        assert_eq!(v["banned_total"], json!(4));
        assert_eq!(v["banned"], json!(["203.0.113.7", "2001:db8::5"]));
        assert!(valid_jail("sshd") && !valid_jail("ss hd") && !valid_jail(""));
    }

    #[test]
    fn apt_listbugs_output_is_read() {
        let up = "Listing... Done\nopenssl/stable-security 3.0.15-1 armhf [upgradable from: 3.0.14-1]\nlibc6/stable 2.36-9 armhf [upgradable from: 2.36-8]\n";
        assert_eq!(parse_upgradable(up), vec!["openssl", "libc6"]);
        let out = "Retrieving bug reports... Done\nParsing Found/Fixed information... Done\ncritical bugs of openssl (3.0.14-1 → 3.0.15-1) <Outstanding>\n b1 - #1086000 - openssl: breaks TLS 1.2 renegotiation\ngrave bugs of libc6 (2.36-8 → 2.36-9) <Outstanding>\n b2 - #1086111 - libc6: segfault in getaddrinfo\nSummary:\n openssl(1 bug), libc6(1 bug)\n";
        let b = parse_listbugs(out);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0]["package"], json!("openssl"));
        assert_eq!(b[0]["severity"], json!("critical"));
        assert_eq!(b[1]["id"], json!(1086111));
        assert_eq!(b[1]["title"], json!("libc6: segfault in getaddrinfo"));
        assert!(parse_listbugs("Retrieving bug reports... Done\n").is_empty());
    }
}
