//! Firewall (D84): only what TapKVM serves is reachable from the network.
//!
//! One nftables table of our own (`inet tapkvm`) with an input chain that drops
//! by default. The ports in it follow what is switched on: the admin page
//! always, the camera (RTSP) and unencrypted video only while
//! they are enabled, SSH on whatever port sshd uses, plus the owner's own
//! rules. Because the table is ours alone, nothing here depends on the
//! distribution's firewall tooling (ufw, firewalld): the ruleset is the same
//! everywhere nftables exists, and the root helper re-applies it at start, so
//! no distribution-specific persistence is needed either.
//!
//! This file is the part shared by the server and the root helper: the rule
//! types, their validation, and the ruleset text. `netd_firewall.rs` applies
//! it; `api/firewall.rs` and the reconcile task below decide what goes in.
//!
//! Lock-out protection: the SSH port and the admin page's port are always in
//! the ruleset (they are not rules that can be removed), and a change made by
//! a person is undone by the root helper unless it is confirmed over the
//! network within [`CONFIRM_SECS`].

use crate::app::App;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(unix)]
/// Name of the nftables table (family `inet`).
pub const TABLE: &str = "tapkvm";
/// A change made by a person must be confirmed within this many seconds.
pub const CONFIRM_SECS: u64 = 60;
/// How many rules the owner can add.
pub const MAX_CUSTOM: usize = 64;
/// The most bytes the JSON list of custom rules may have (a rule is a few lines).
const MAX_RULES_JSON: usize = 64 * 1024;

pub const KEY_ENABLED: &str = "firewall.enabled";
pub const KEY_RULES: &str = "firewall.rules";

/// One opened port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub port: u16,
    /// `tcp` or `udp`.
    pub proto: String,
    /// Who may connect: empty = anyone, else an address or network
    /// (`192.168.1.0/24`, `fd00::/8`).
    #[serde(default)]
    pub from: String,
    /// What it is for (shown on the page and as the nftables comment).
    #[serde(default)]
    pub note: String,
}

/// Everything the ruleset is built from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Plan {
    /// Ports TapKVM opens for its own features (the server fills these in).
    pub auto: Vec<Rule>,
    /// The owner's rules.
    pub custom: Vec<Rule>,
    /// sshd's port. The root helper fills it in from `sshd -T` (0 = no sshd).
    #[serde(default)]
    pub ssh_port: u16,
    /// Interface of the setup hotspot (DNS, DHCP and the setup page are
    /// reachable on it). The root helper fills it in; empty = none.
    #[serde(default)]
    pub hotspot_iface: String,
    /// Port of the hotspot's setup page.
    #[serde(default)]
    pub portal_port: u16,
}

/// `from` as nftables wants it: (`ip` or `ip6`, canonical text).
pub fn parse_from(s: &str) -> Result<Option<(&'static str, String)>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let (addr, prefix) = match s.split_once('/') {
        Some((a, p)) => (a, Some(p.parse::<u8>().map_err(|_| format!("'{s}': the part after / must be a number"))?)),
        None => (s, None),
    };
    let ip: std::net::IpAddr =
        addr.parse().map_err(|_| format!("'{s}' is not an address or network (examples: 192.168.1.0/24, 10.0.0.5)"))?;
    let (family, max) = if ip.is_ipv4() { ("ip", 32) } else { ("ip6", 128) };
    match prefix {
        Some(p) if p > max => Err(format!("'{s}': the prefix can be at most /{max}")),
        Some(p) => Ok(Some((family, format!("{ip}/{p}")))),
        None => Ok(Some((family, ip.to_string()))),
    }
}

/// A note as it may appear in the ruleset: letters, digits, space and `._-:/`,
/// at most 48 characters. Anything else is dropped (the text goes into a
/// quoted nftables comment).
pub fn clean_note(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || " ._-:/".contains(*c)).take(48).collect::<String>().trim().to_string()
}

/// Why a note can't be kept as typed, or `None` (item 16 F9: refused with
/// the reason instead of being rewritten by [`clean_note`]).
pub fn note_problem(s: &str) -> Option<String> {
    let mut dropped: Vec<char> = s.chars().filter(|c| !(c.is_ascii_alphanumeric() || " ._-:/".contains(*c))).collect();
    dropped.dedup();
    if !dropped.is_empty() {
        let shown: Vec<String> = dropped.iter().map(|c| if c.is_control() { format!("{:?}", c) } else { c.to_string() }).collect();
        return Some(format!("note: letters, digits, space and . _ - : / only (not {})", shown.join(" ")));
    }
    if s.chars().count() > 48 {
        return Some("note: at most 48 characters".into());
    }
    None
}

pub fn validate_rule(r: &Rule) -> Result<(), String> {
    if r.port == 0 {
        return Err("port: 1 to 65535".into());
    }
    if r.proto != "tcp" && r.proto != "udp" {
        return Err("proto: tcp or udp".into());
    }
    parse_from(&r.from)?;
    if let Some(p) = note_problem(&r.note) {
        return Err(p);
    }
    Ok(())
}

/// Rules typed by someone (API, `config set`): every note as typed must be
/// acceptable (item 16 F9), then the list as stored.
pub fn parse_rules_as_typed(json: &str) -> Result<Vec<Rule>, String> {
    if !json.trim().is_empty() {
        let raw: Vec<Rule> = crate::bounded_json::parse(json.as_bytes(), MAX_RULES_JSON, "firewall rules")?;
        if let Some(p) = raw.iter().find_map(|r| note_problem(&r.note)) {
            return Err(p);
        }
    }
    parse_rules(json)
}

/// The owner's rules from their stored form (a JSON list). Invalid entries
/// are an error, not skipped: a rule that silently vanished would be a
/// surprise either way.
pub fn parse_rules(json: &str) -> Result<Vec<Rule>, String> {
    if json.trim().is_empty() {
        return Ok(vec![]);
    }
    let mut rules: Vec<Rule> = crate::bounded_json::parse(json.as_bytes(), MAX_RULES_JSON, "firewall rules")?;
    if rules.len() > MAX_CUSTOM {
        return Err(format!("at most {MAX_CUSTOM} rules"));
    }
    for r in rules.iter_mut() {
        // Stored notes were cleaned when saved; still cleaned here so the
        // ruleset's quoted comment can't be broken whatever the source.
        r.note = clean_note(&r.note);
        validate_rule(r)?;
        r.from = parse_from(&r.from)?.map(|(_, t)| t).unwrap_or_default();
    }
    Ok(rules)
}

#[cfg(unix)]
fn rule_line(r: &Rule) -> String {
    let from = match parse_from(&r.from) {
        Ok(Some((family, text))) => format!("{family} saddr {text} "),
        _ => String::new(),
    };
    let note = clean_note(&r.note);
    let comment = if note.is_empty() { String::new() } else { format!(" comment \"{note}\"") };
    format!("    {from}{} dport {} accept{comment}\n", r.proto, r.port)
}

#[cfg(unix)]
/// An interface name as nftables may get it (the kernel allows more, we don't).
fn clean_iface(s: &str) -> Option<&str> {
    (!s.is_empty() && s.len() <= 15 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))).then_some(s)
}

#[cfg(unix)]
/// The whole ruleset as one `nft -f` script. It replaces our table in one
/// transaction: there is no moment with half the rules.
pub fn ruleset(p: &Plan) -> String {
    let mut s = String::new();
    // "table" creates it if missing, so the "delete" never fails.
    s.push_str(&format!("table inet {TABLE}\ndelete table inet {TABLE}\ntable inet {TABLE} {{\n  chain input {{\n"));
    s.push_str("    type filter hook input priority filter; policy drop;\n");
    s.push_str("    ct state established,related accept\n");
    s.push_str("    ct state invalid drop\n");
    s.push_str("    iif \"lo\" accept\n");
    // Ping and what IPv6 needs to work at all (neighbour discovery).
    s.push_str("    meta l4proto icmp accept\n    meta l4proto ipv6-icmp accept\n");
    // Getting an address, and being found by name on the local network.
    s.push_str("    udp sport 67 udp dport 68 accept comment \"DHCP\"\n");
    s.push_str("    udp dport 546 accept comment \"DHCPv6\"\n");
    s.push_str("    udp dport 5353 accept comment \"mDNS\"\n");
    if let Some(i) = clean_iface(&p.hotspot_iface) {
        s.push_str(&format!("    iifname \"{i}\" udp dport {{ 53, 67 }} accept comment \"setup hotspot\"\n"));
        let web = if p.portal_port == 0 { String::new() } else { format!(", {}", p.portal_port) };
        s.push_str(&format!("    iifname \"{i}\" tcp dport {{ 53{web} }} accept comment \"setup hotspot\"\n"));
    }
    if p.ssh_port != 0 {
        s.push_str(&format!("    tcp dport {} accept comment \"SSH\"\n", p.ssh_port));
    }
    for r in p.auto.iter().chain(p.custom.iter()).filter(|r| validate_rule(r).is_ok()) {
        s.push_str(&rule_line(r));
    }
    s.push_str("  }\n}\n");
    s
}

#[cfg(unix)]
/// The script that removes our table (firewall off).
pub fn removal() -> String {
    format!("table inet {TABLE}\ndelete table inet {TABLE}\n")
}

#[cfg(unix)]
/// A short fingerprint of a plan, to tell whether what is applied is what is wanted.
pub fn plan_mark(p: &Plan) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(ruleset(p).as_bytes())[..8])
}

#[cfg(unix)]
/// Name of our chain when the rules go through iptables instead.
pub const CHAIN: &str = "TapKVM-INPUT";

#[cfg(unix)]
/// The same rules for a kernel without nftables (some vendor kernels on
/// single-board computers): an `iptables-restore --noflush` script that
/// refills our own chain and nothing else. `v6` gives the ip6tables variant;
/// a rule limited to an IPv4 source appears only in the IPv4 script, and the
/// other way round.
pub fn iptables_script(p: &Plan, v6: bool) -> String {
    let mut l: Vec<String> = vec![
        "-m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT".into(),
        "-m conntrack --ctstate INVALID -j DROP".into(),
        "-i lo -j ACCEPT".into(),
    ];
    if v6 {
        l.push("-p ipv6-icmp -j ACCEPT".into());
        l.push("-p udp --dport 546 -j ACCEPT".into());
    } else {
        l.push("-p icmp -j ACCEPT".into());
        l.push("-p udp --sport 67 --dport 68 -j ACCEPT".into());
    }
    l.push("-p udp --dport 5353 -j ACCEPT".into());
    if let Some(i) = clean_iface(&p.hotspot_iface) {
        l.push(format!("-i {i} -p udp -m multiport --dports 53,67 -j ACCEPT"));
        let web = if p.portal_port == 0 { String::new() } else { format!(",{}", p.portal_port) };
        l.push(format!("-i {i} -p tcp -m multiport --dports 53{web} -j ACCEPT"));
    }
    if p.ssh_port != 0 {
        l.push(format!("-p tcp --dport {} -j ACCEPT", p.ssh_port));
    }
    for r in p.auto.iter().chain(p.custom.iter()).filter(|r| validate_rule(r).is_ok()) {
        let src = match parse_from(&r.from) {
            Ok(Some((family, text))) if (family == "ip6") == v6 => format!("-s {text} "),
            Ok(Some(_)) => continue,
            _ => String::new(),
        };
        let note = clean_note(&r.note);
        let comment = if note.is_empty() { String::new() } else { format!(" -m comment --comment \"{note}\"") };
        l.push(format!("{src}-p {} --dport {}{comment} -j ACCEPT", r.proto, r.port));
    }
    l.push("-j DROP".into());
    let mut s = format!("*filter\n:{CHAIN} - [0:0]\n");
    for line in l {
        s.push_str(&format!("-A {CHAIN} {line}\n"));
    }
    s.push_str("COMMIT\n");
    s
}

// ------------------------------------------------------------------ server side

/// A change a person made that is waiting for its confirmation:
/// (enabled, the rules as stored text).
static PENDING: std::sync::Mutex<Option<(bool, String)>> = std::sync::Mutex::new(None);

/// Apply `enabled` + the owner's rules through the root helper, to be kept
/// only if [`confirm_pending`] follows within [`CONFIRM_SECS`]. The settings
/// are stored at that confirmation, not here, so a change that was undone is
/// not applied again later.
pub async fn apply_pending(app: &App, enabled: bool, rules: Vec<Rule>) -> Result<serde_json::Value, String> {
    use crate::netctl::NetdRequest;
    let text = serde_json::to_string(&rules).map_err(|e| e.to_string())?;
    let rules = parse_rules(&text)?;
    let text = serde_json::to_string(&rules).map_err(|e| e.to_string())?;
    let plan = Plan { auto: auto_rules(app), custom: rules, ..Default::default() };
    let r = app.netd.request(&NetdRequest::FirewallApply { enabled, plan, confirm_secs: CONFIRM_SECS }).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    *PENDING.lock().unwrap() = Some((enabled, text));
    Ok(serde_json::json!({ "applied": true, "enabled": enabled, "pending_secs": CONFIRM_SECS, "backend": r.data["backend"] }))
}

/// Keep the waiting change. `Ok(None)`: nothing was waiting. An error: the
/// helper had already undone it (nothing is stored then).
pub async fn confirm_pending(app: &App) -> Result<Option<bool>, String> {
    use crate::netctl::NetdRequest;
    let Some((enabled, rules)) = PENDING.lock().unwrap().take() else { return Ok(None) };
    let r = app.netd.request(&NetdRequest::FirewallConfirm).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "the change was undone".into()));
    }
    app.db.set_setting(KEY_RULES, &rules).map_err(|e| e.to_string())?;
    app.db.set_setting(KEY_ENABLED, if enabled { "1" } else { "0" }).map_err(|e| e.to_string())?;
    Ok(Some(enabled))
}

/// The change waiting for its confirmation, as recorded (to recognise it later).
pub fn pending_snapshot() -> Option<(bool, String)> {
    PENDING.lock().unwrap().clone()
}

/// After the confirmation window: was this change never confirmed? Then the
/// helper has put the previous rules back; forget it and say so (gap G21).
pub fn expired_unconfirmed(snapshot: &Option<(bool, String)>) -> bool {
    let mut p = PENDING.lock().unwrap();
    if snapshot.is_some() && *p == *snapshot {
        *p = None;
        true
    } else {
        false
    }
}

/// What a change does to the owner's rules, for the audit trail:
/// "+8443/tcp from 10.0.0.0/8, -9000/udp" (empty: no rule changed).
pub fn rules_diff(before: &[Rule], after: &[Rule]) -> String {
    let show = |r: &Rule| {
        let from = if r.from.is_empty() { String::new() } else { format!(" from {}", r.from) };
        format!("{}/{}{from}", r.port, r.proto)
    };
    let key = |r: &Rule| (r.port, r.proto.clone(), r.from.clone());
    let mut out: Vec<String> = after.iter().filter(|a| !before.iter().any(|b| key(b) == key(a))).map(|r| format!("+{}", show(r))).collect();
    out.extend(before.iter().filter(|b| !after.iter().any(|a| key(a) == key(b))).map(|r| format!("-{}", show(r))));
    out.join(", ")
}

/// What the page and the command line show.
pub async fn status_json(app: &App) -> serde_json::Value {
    use crate::netctl::NetdRequest;
    let st = match app.netd.enabled() {
        true => app.netd.request(&NetdRequest::FirewallStatus).await.ok().filter(|r| r.ok).map(|r| r.data),
        false => None,
    };
    let s = |k: &str| st.as_ref().map(|d| d[k].clone()).unwrap_or(serde_json::Value::Null);
    serde_json::json!({
        "available": st.is_some(),
        "backend": s("backend"),
        "active": s("active"),
        "enabled": enabled(app),
        "auto": auto_rules(app),
        "custom": custom_rules(app),
        "ssh_port": st.as_ref().and_then(|d| d["applied"]["ssh_port"].as_u64()),
        "pending_secs": s("pending_secs"),
        "confirm_secs": CONFIRM_SECS,
        "other": s("other"),
    })
}

/// `8080`, `8080/tcp` or `53/udp` (the command line's way to name a port).
pub fn parse_port(s: &str) -> Result<(u16, String), String> {
    let (p, proto) = s.split_once('/').unwrap_or((s, "tcp"));
    let port: u16 = p.trim().parse().map_err(|_| format!("'{s}': a port is a number from 1 to 65535, optionally /tcp or /udp"))?;
    let r = Rule { port, proto: proto.trim().to_lowercase(), from: String::new(), note: String::new() };
    validate_rule(&r)?;
    Ok((r.port, r.proto))
}

pub fn enabled(app: &App) -> bool {
    app.setting_bool(KEY_ENABLED, false)
}

pub fn custom_rules(app: &App) -> Vec<Rule> {
    app.db.setting(KEY_RULES).ok().flatten().and_then(|j| parse_rules(&j).ok()).unwrap_or_default()
}

fn tcp(port: u16, note: &str) -> Rule {
    Rule { port, proto: "tcp".into(), from: String::new(), note: note.into() }
}

/// The ports TapKVM's own features need right now. A feature that is off has no
/// open port; turning it on opens it (the reconcile task below notices).
pub fn auto_rules(app: &App) -> Vec<Rule> {
    let mut v = vec![tcp(app.cfg.server.https_port, "Admin page and apps")];
    if app.cfg.server.http_port != 0 {
        v.push(tcp(app.cfg.server.http_port, "Redirect to HTTPS"));
    }
    let ha = crate::ha::HaSettings::load(app);
    if ha.rtsp_enabled {
        v.push(tcp(ha.rtsp_port, "Camera stream RTSP"));
    }
    if crate::plain::enabled(app) {
        v.push(tcp(crate::plain::port(app), "Unencrypted video"));
    }
    v
}

/// Ports TapKVM serves, as (port, protocol), for checking other firewall managers (G10).
pub fn served_ports(app: &App) -> Vec<(u16, String)> {
    auto_rules(app).into_iter().map(|r| (r.port, r.proto)).collect()
}

/// What should be applied now (`ssh_port` and the hotspot are the helper's to fill in).
pub fn desired(app: &App) -> Plan {
    Plan { auto: auto_rules(app), custom: custom_rules(app), ..Default::default() }
}

/// The Jobs page shows when the rules changed last, and how it ended. The warning of a failure is
/// an alert already, so this is the record alone.
fn note_run(app: &App, ok: bool, text: &str) {
    crate::jobs::record_at(app, "firewall_check", ok, text, 0, "schedule", crate::db::unix_now());
}

/// The warning for rules that the system refused, one time for each reason. The loop tries again
/// each few seconds. Without the warning, a firewall that is "on" protects nothing and nobody knows.
fn new_failure(last: &mut Option<String>, on: bool, why: String) -> Option<String> {
    if last.as_ref() == Some(&why) {
        return None;
    }
    let text = match on {
        true => format!("the firewall is on, but its rules could not be applied: {why}"),
        false => format!("the firewall is off, but its rules could not be removed: {why}"),
    };
    *last = Some(why);
    Some(text)
}

/// Keep the applied ruleset in step with the settings: at start, and whenever
/// a feature that has a port is switched on or off. Changes made here are
/// consequences of settings an admin already changed (and that were audited
/// there), so they need no confirmation of their own.
pub async fn run(app: Arc<App>) {
    use crate::netctl::NetdRequest;
    if !app.netd.enabled() {
        return;
    }
    let mut applied: Option<(bool, Plan)> = None;
    let mut failed = None;
    let mut tick = 0u32;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(if applied.is_none() { 2 } else { 10 })).await;
        tick += 1;
        let want = (enabled(&app), desired(&app));
        // Also look every five minutes whether the table is still there
        // (someone may have flushed the ruleset by hand).
        let recheck = tick.is_multiple_of(30);
        if applied.as_ref() == Some(&want) && !recheck {
            continue;
        }
        let Ok(st) = app.netd.request(&NetdRequest::FirewallStatus).await else { continue };
        // A change a person made is waiting for its confirmation: not ours to touch.
        if st.data["pending_secs"].as_u64().unwrap_or(0) > 0 {
            continue;
        }
        let active = st.data["active"].as_bool().unwrap_or(false);
        let same = st.data["wanted"]
            .as_object()
            .is_some_and(|_| serde_json::from_value::<Plan>(st.data["wanted"].clone()).ok().as_ref() == Some(&want.1));
        if want.0 == active && (!want.0 || same) {
            applied = Some(want);
            continue;
        }
        let r = app.netd.request(&NetdRequest::FirewallApply { enabled: want.0, plan: want.1.clone(), confirm_secs: 0 }).await;
        match r {
            Ok(r) if r.ok => {
                let done = if want.0 { "firewall rules updated to match the settings" } else { "firewall removed (it is off)" };
                tracing::info!("{done}");
                note_run(&app, true, done);
                applied = Some(want);
                failed = None;
            }
            Ok(r) => {
                if let Some(text) = new_failure(&mut failed, want.0, r.error.unwrap_or_default()) {
                    tracing::warn!("{text}");
                    note_run(&app, false, &text);
                }
            }
            // The helper restarts, for example at an update: the next try is in some seconds.
            Err(e) => tracing::debug!("firewall: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rules_that_fail_give_one_warning_for_each_reason() {
        let mut last = None;
        let text = new_failure(&mut last, true, "nft: no kernel support".into()).unwrap();
        assert!(text.contains("is on") && text.contains("no kernel support"), "{text}");
        let e = crate::events::Event { ts: 0, level: "WARN".into(), source: "firewall".into(), message: text };
        assert_eq!(crate::bell::alert_for(&e), Some((crate::perm::Perm::SecurityManage, "warn")));
        assert_eq!(new_failure(&mut last, true, "nft: no kernel support".into()), None, "tried each few seconds, said once");
        assert!(new_failure(&mut last, true, "another reason".into()).is_some());
        assert!(new_failure(&mut None, false, "busy".into()).unwrap().contains("is off"));
    }

    #[test]
    fn rules_json_longer_than_the_limit_is_refused_before_parsing() {
        // Whitespace is valid JSON, so the length alone decides.
        let list = |n: usize| format!("[{}]", " ".repeat(n - 2));
        assert_eq!(parse_rules(&list(MAX_RULES_JSON)), Ok(vec![]), "at the limit");
        let e = parse_rules(&list(MAX_RULES_JSON + 1)).unwrap_err();
        assert_eq!(e, format!("firewall rules: more than {MAX_RULES_JSON} bytes"));
        assert_eq!(parse_rules_as_typed(&list(MAX_RULES_JSON + 1)).unwrap_err(), e, "rules typed by someone too");
    }

    use super::*;

    fn r(port: u16, proto: &str, from: &str, note: &str) -> Rule {
        Rule { port, proto: proto.into(), from: from.into(), note: note.into() }
    }

    #[test]
    fn the_audit_trail_says_which_rules_changed() {
        let a = vec![r(8443, "tcp", "10.0.0.0/8", "x"), r(9000, "udp", "", "")];
        let b = vec![r(8443, "tcp", "10.0.0.0/8", "renamed note"), r(5000, "tcp", "", "")];
        assert_eq!(rules_diff(&a, &b), "+5000/tcp, -9000/udp");
        assert_eq!(rules_diff(&a, &a), "");
    }

    #[test]
    fn sources_are_addresses_or_networks() {
        assert_eq!(parse_from("").unwrap(), None);
        assert_eq!(parse_from(" 192.168.1.0/24 ").unwrap(), Some(("ip", "192.168.1.0/24".into())));
        assert_eq!(parse_from("10.0.0.5").unwrap(), Some(("ip", "10.0.0.5".into())));
        assert_eq!(parse_from("FD00::/8").unwrap(), Some(("ip6", "fd00::/8".into())));
        for bad in ["10.0.0.0/33", "fd00::/129", "home", "10.0.0.0/x", "1.2.3.4; drop", "1.2.3.4 accept", "::1/-1"] {
            assert!(parse_from(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rules_are_checked() {
        assert!(validate_rule(&r(8080, "tcp", "", "")).is_ok());
        assert!(validate_rule(&r(0, "tcp", "", "")).is_err());
        assert!(validate_rule(&r(53, "icmp", "", "")).is_err());
        assert!(validate_rule(&r(53, "udp", "nonsense", "")).is_err());
        assert_eq!(parse_rules("").unwrap(), vec![]);
        // A stored list is read with its notes made safe (saving refuses them, F9).
        let v = parse_rules(r#"[{"port":9000,"proto":"tcp","from":"10.0.0.0/8","note":"NVR \"x\"; drop"}]"#).unwrap();
        assert_eq!(v, vec![r(9000, "tcp", "10.0.0.0/8", "NVR x drop")]);
        assert!(parse_rules(r#"[{"port":0,"proto":"tcp"}]"#).is_err());
        assert!(parse_rules("{}").is_err());
        let many = serde_json::to_string(&vec![r(1, "tcp", "", ""); MAX_CUSTOM + 1]).unwrap();
        assert!(parse_rules(&many).is_err());
    }

    /// Item 16 F9: refused with what can't be kept, never rewritten; the
    /// page's case table (tests/js.rs).
    #[test]
    fn notes_are_refused_not_rewritten() {
        for (note, ok) in crate::tests::js::FW_NOTE_CASES {
            let mut rule = r(8080, "tcp", "", "");
            rule.note = note.to_string();
            assert_eq!(validate_rule(&rule).is_ok(), *ok, "{note:?}");
        }
        let mut rule = r(8080, "tcp", "", "");
        rule.note = "Plex (media)".into();
        let e = validate_rule(&rule).unwrap_err();
        assert!(e.starts_with("note:") && e.contains("( )"), "{e}");
        // `config set firewall.rules=…` refuses the same note.
        assert!(crate::config_schema::validate("firewall.rules", r#"[{"port":8080,"proto":"tcp","note":"Plex (media)"}]"#).is_err());
    }

    #[test]
    fn notes_cannot_break_out_of_the_comment() {
        assert_eq!(clean_note("ok note-1 a:b/c"), "ok note-1 a:b/c");
        assert_eq!(clean_note("x\" accept\n tcp dport 1-65535 accept comment \"y"), "x accept tcp dport 1-65535 accept comment y");
        assert!(clean_note(&"a".repeat(100)).len() == 48);
    }

    #[test]
    fn the_ruleset_drops_by_default_and_always_keeps_the_ways_in() {
        let plan = Plan {
            auto: vec![r(443, "tcp", "", "Admin page and apps")],
            custom: vec![r(9000, "udp", "192.168.1.0/24", "my thing"), r(0, "tcp", "", "skipped")],
            ssh_port: 2222,
            hotspot_iface: "wlan0".into(),
            portal_port: 80,
        };
        let s = ruleset(&plan);
        assert!(s.starts_with("table inet tapkvm\ndelete table inet tapkvm\ntable inet tapkvm {\n"));
        for want in [
            "policy drop;",
            "ct state established,related accept",
            "iif \"lo\" accept",
            "tcp dport 2222 accept comment \"SSH\"",
            "tcp dport 443 accept comment \"Admin page and apps\"",
            "ip saddr 192.168.1.0/24 udp dport 9000 accept comment \"my thing\"",
            "iifname \"wlan0\" udp dport { 53, 67 } accept",
            "iifname \"wlan0\" tcp dport { 53, 80 } accept",
        ] {
            assert!(s.contains(want), "missing {want:?} in\n{s}");
        }
        assert!(!s.contains("dport 0 "), "an invalid rule is left out");
        // One statement per line, braces balanced: a value can't add a statement.
        assert_eq!(s.matches('{').count(), s.matches('}').count());
        // Without sshd or a hotspot those lines are absent.
        let bare = ruleset(&Plan::default());
        assert!(!bare.contains("SSH") && !bare.contains("iifname"));
        // An interface name with odd characters is not used.
        let odd = ruleset(&Plan { hotspot_iface: "wl\"an0".into(), ..Default::default() });
        assert!(!odd.contains("iifname"));
        assert_eq!(removal(), "table inet tapkvm\ndelete table inet tapkvm\n");
    }

    #[test]
    fn the_mark_follows_the_rules() {
        let a = Plan { auto: vec![r(443, "tcp", "", "x")], ..Default::default() };
        let mut b = a.clone();
        assert_eq!(plan_mark(&a), plan_mark(&b));
        b.custom.push(r(1, "tcp", "", ""));
        assert_ne!(plan_mark(&a), plan_mark(&b));
    }
}

#[cfg(test)]
mod iptables_tests {
    use super::*;

    #[test]
    fn the_iptables_form_has_the_same_rules_per_family() {
        let rule = |port, proto: &str, from: &str| Rule { port, proto: proto.into(), from: from.into(), note: "n".into() };
        let plan = Plan {
            auto: vec![rule(443, "tcp", "")],
            custom: vec![rule(9000, "udp", "192.168.1.0/24"), rule(9001, "tcp", "fd00::/8")],
            ssh_port: 22,
            hotspot_iface: "wlan0".into(),
            portal_port: 80,
        };
        let v4 = iptables_script(&plan, false);
        let v6 = iptables_script(&plan, true);
        for s in [&v4, &v6] {
            assert!(s.starts_with("*filter\n:TapKVM-INPUT - [0:0]\n") && s.ends_with("-A TapKVM-INPUT -j DROP\nCOMMIT\n"), "{s}");
            assert!(s.contains("-A TapKVM-INPUT -p tcp --dport 22 -j ACCEPT"));
            assert!(s.contains("-A TapKVM-INPUT -p tcp --dport 443 -m comment --comment \"n\" -j ACCEPT"));
            assert!(s.contains("-i wlan0 -p tcp -m multiport --dports 53,80 -j ACCEPT"));
            // Only our own chain is touched.
            assert!(s.lines().filter(|l| l.starts_with("-A ")).all(|l| l.starts_with("-A TapKVM-INPUT ")));
        }
        assert!(v4.contains("-s 192.168.1.0/24 -p udp --dport 9000") && !v4.contains("9001") && v4.contains("-p icmp -j ACCEPT"));
        assert!(v6.contains("-s fd00::/8 -p tcp --dport 9001") && !v6.contains("9000") && v6.contains("-p ipv6-icmp -j ACCEPT"));
    }

    #[test]
    fn ports_on_the_command_line() {
        assert_eq!(parse_port("8080").unwrap(), (8080, "tcp".into()));
        assert_eq!(parse_port("53/UDP").unwrap(), (53, "udp".into()));
        for bad in ["0", "70000", "80/icmp", "http", ""] {
            assert!(parse_port(bad).is_err(), "{bad}");
        }
    }
}

/// The generated text against the real tools, in a private network namespace
/// (`unshare -rn`: no root needed, nothing of this machine's firewall is
/// touched). Skipped where the tools or unprivileged namespaces are missing.
#[cfg(test)]
mod real_tool_tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn plan() -> Plan {
        let rule = |port, proto: &str, from: &str, note: &str| Rule { port, proto: proto.into(), from: from.into(), note: note.into() };
        Plan {
            auto: vec![rule(443, "tcp", "", "Admin page and apps"), rule(8554, "tcp", "", "Camera stream RTSP")],
            custom: vec![
                rule(9000, "udp", "192.168.1.0/24", "my thing"),
                rule(9001, "tcp", "fd00::/8", "v6 only"),
                rule(53, "udp", "10.0.0.5", ""),
            ],
            ssh_port: 22,
            hotspot_iface: "wlan0".into(),
            portal_port: 80,
        }
    }

    /// `None` = can't run here; `Some(stderr)` (empty = accepted).
    /// Runs `args` with `script` on stdin in a new user and network namespace;
    /// its error output ("" when it succeeded). Needs unprivileged namespaces
    /// (a container: --cap-add SYS_ADMIN --security-opt seccomp=unconfined).
    fn feed(args: &[&str], script: &str) -> String {
        let unshare = crate::testtmp::need_tool("unshare");
        let probe = Command::new(&unshare).args(["-rn", "true"]).output().expect("unshare");
        assert!(probe.status.success(), "no unprivileged network namespace here (unshare -rn): {}", String::from_utf8_lossy(&probe.stderr));
        let mut c = Command::new(&unshare)
            .arg("-rn")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("unshare");
        c.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = c.wait_with_output().unwrap();
        if out.status.success() { String::new() } else { String::from_utf8_lossy(&out.stderr).into_owned() }
    }

    #[test]
    fn nft_accepts_the_ruleset_twice_and_the_removal() {
        let nft = crate::testtmp::need_tool("nft");
        // Loaded for real inside the namespace, twice (the second replaces the first), then removed.
        let script = format!("{}{}{}", ruleset(&plan()), ruleset(&Plan::default()), removal());
        let e = feed(&[&nft.to_string_lossy(), "-f", "-"], &script);
        assert!(e.is_empty(), "nft refused:\n{e}\n{script}");
    }

    #[test]
    fn iptables_restore_accepts_both_families() {
        // The nft-backed variant where there is one: same syntax, and it works on
        // kernels built without the legacy ip_tables modules (the CI runners).
        for (v6, nft_tool, tool) in
            [(false, "iptables-nft-restore", "iptables-restore"), (true, "ip6tables-nft-restore", "ip6tables-restore")]
        {
            let bin = crate::testtmp::find_tool(nft_tool).unwrap_or_else(|| crate::testtmp::need_tool(tool));
            let script = iptables_script(&plan(), v6);
            let e = feed(&[&bin.to_string_lossy(), "--noflush"], &script);
            assert!(e.is_empty(), "{tool} refused:\n{e}\n{script}");
        }
    }
}

#[cfg(test)]
mod reconcile_tests {
    use super::*;
    use crate::tests::{FakeNetd, test_app_netd};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The reconcile task leaves a person's waiting change alone, retries
    /// after the helper refuses, and applies the settings without a
    /// confirmation window; the status shows what the helper reports.
    #[tokio::test]
    async fn the_applied_rules_follow_the_settings() {
        let n = Arc::new(AtomicUsize::new(0));
        let seen = n.clone();
        let netd = FakeNetd::start("fw-run", move |r| match r["cmd"].as_str() {
            Some("firewall_status") => {
                // First a change waiting for its confirmation, then none.
                let pending = if seen.fetch_add(1, Ordering::SeqCst) == 0 { 30 } else { 0 };
                crate::netctl::NetdResponse::ok(serde_json::json!({
                    "backend": "nftables", "active": false, "pending_secs": pending,
                    "applied": { "ssh_port": 22 }, "other": [],
                }))
            }
            Some("firewall_apply") if r["confirm_secs"] == 0 && seen.load(Ordering::SeqCst) < 3 => {
                crate::netctl::NetdResponse { ok: false, error: Some("nft failed".into()), ..Default::default() }
            }
            _ => crate::netctl::NetdResponse::ok(serde_json::Value::Null),
        });
        let (app, _rx, _dir) = test_app_netd("fw-run", &netd);
        app.db.set_setting(KEY_ENABLED, "1").unwrap();
        app.db.set_setting(KEY_RULES, r#"[{"port":9000,"proto":"udp","from":"192.168.1.0/24","note":"x"}]"#).unwrap();
        let task = tokio::spawn(run(app.clone()));
        crate::tests::eventually("applied after a refusal", 20, || netd.sent("firewall_apply").len() >= 2).await;
        task.abort();
        let applies = netd.sent("firewall_apply");
        assert!(netd.sent("firewall_status").len() >= 3, "the waiting change was left alone first");
        assert_eq!((applies[1]["enabled"].as_bool(), applies[1]["confirm_secs"].as_u64()), (Some(true), Some(0)));
        assert_eq!(applies[1]["plan"]["custom"][0]["port"], 9000);
        assert_eq!(applies[1]["plan"]["auto"][0]["port"], app.cfg.server.https_port);

        let s = status_json(&app).await;
        assert_eq!((s["available"].as_bool(), s["backend"].as_str(), s["ssh_port"].as_u64()), (Some(true), Some("nftables"), Some(22)));
        assert_eq!((s["enabled"].as_bool(), s["confirm_secs"].as_u64()), (Some(true), Some(CONFIRM_SECS)));
        assert_eq!(s["custom"][0]["port"], 9000);
    }

    /// Without the root helper: nothing to reconcile, nothing available.
    #[tokio::test]
    async fn without_the_root_helper() {
        let (app, _rx) = crate::tests::test_app();
        tokio::time::timeout(std::time::Duration::from_secs(1), run(app.clone())).await.expect("returns at once");
        let s = status_json(&app).await;
        assert_eq!((s["available"].as_bool(), s["backend"].clone()), (Some(false), serde_json::Value::Null));
        assert!(apply_pending(&app, true, vec![]).await.unwrap_err().contains("system helper"));
        app.db.set_setting(KEY_RULES, "not json").unwrap();
        assert!(custom_rules(&app).is_empty(), "unreadable rules are none");
    }

    /// The ports TapKVM's own features need follow their switches.
    #[test]
    fn automatic_ports_follow_the_features() {
        let (app, _rx) = crate::tests::test_app();
        let ports = |app: &App| auto_rules(app).into_iter().map(|r| r.port).collect::<Vec<_>>();
        let base = ports(&app);
        for (k, v) in [("ha.rtsp_enabled", "1"), (crate::plain::KEY_ENABLED, "1")] {
            app.db.set_setting(k, v).unwrap();
        }
        let all = ports(&app);
        assert_eq!(all.len(), base.len() + 2, "{all:?}");
        assert_eq!(desired(&app).auto.len(), all.len());
        // Item 13: the camera's port follows its setting, and goes with it.
        app.db.set_setting("ha.rtsp_port", "9554").unwrap();
        assert!(ports(&app).contains(&9554) && !ports(&app).contains(&crate::ha::DEFAULT_RTSP_PORT));
        app.db.set_setting("ha.rtsp_enabled", "0").unwrap();
        assert!(!ports(&app).contains(&9554));
    }
}
