//! Firewall (D84): only what TapKVM serves is reachable from the network.
//!
//! One nftables table of our own (`inet tapkvm`) with an input chain that drops
//! by default. The ports in it follow what is switched on: the admin page
//! always, Remote Desktop, the camera (RTSP) and unencrypted video only while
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

/// Name of the nftables table (family `inet`).
pub const TABLE: &str = "tapkvm";
/// A change made by a person must be confirmed within this many seconds.
pub const CONFIRM_SECS: u64 = 60;
/// How many rules the owner can add.
pub const MAX_CUSTOM: usize = 64;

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

pub fn validate_rule(r: &Rule) -> Result<(), String> {
    if r.port == 0 {
        return Err("port: 1 to 65535".into());
    }
    if r.proto != "tcp" && r.proto != "udp" {
        return Err("proto: tcp or udp".into());
    }
    parse_from(&r.from)?;
    Ok(())
}

/// The owner's rules from their stored form (a JSON list). Invalid entries
/// are an error, not skipped: a rule that silently vanished would be a
/// surprise either way.
pub fn parse_rules(json: &str) -> Result<Vec<Rule>, String> {
    if json.trim().is_empty() {
        return Ok(vec![]);
    }
    let mut rules: Vec<Rule> = serde_json::from_str(json).map_err(|e| format!("firewall rules: {e}"))?;
    if rules.len() > MAX_CUSTOM {
        return Err(format!("at most {MAX_CUSTOM} rules"));
    }
    for r in rules.iter_mut() {
        validate_rule(r)?;
        r.note = clean_note(&r.note);
        r.from = parse_from(&r.from)?.map(|(_, t)| t).unwrap_or_default();
    }
    Ok(rules)
}

fn rule_line(r: &Rule) -> String {
    let from = match parse_from(&r.from) {
        Ok(Some((family, text))) => format!("{family} saddr {text} "),
        _ => String::new(),
    };
    let note = clean_note(&r.note);
    let comment = if note.is_empty() { String::new() } else { format!(" comment \"{note}\"") };
    format!("    {from}{} dport {} accept{comment}\n", r.proto, r.port)
}

/// An interface name as nftables may get it (the kernel allows more, we don't).
fn clean_iface(s: &str) -> Option<&str> {
    (!s.is_empty() && s.len() <= 15 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))).then_some(s)
}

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

/// The script that removes our table (firewall off).
pub fn removal() -> String {
    format!("table inet {TABLE}\ndelete table inet {TABLE}\n")
}

/// A short fingerprint of a plan, to tell whether what is applied is what is wanted.
pub fn plan_mark(p: &Plan) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(ruleset(p).as_bytes())[..8])
}

/// Name of our chain when the rules go through iptables instead.
pub const CHAIN: &str = "TapKVM-INPUT";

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
    if crate::rdp::enabled(app) {
        v.push(tcp(crate::rdp::port(app), "Remote Desktop"));
    }
    if crate::vnc::enabled(app) {
        v.push(tcp(crate::vnc::port(app), "VNC"));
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
                tracing::info!("{}", if want.0 { "firewall rules updated to match the settings" } else { "firewall removed (it is off)" });
                applied = Some(want);
            }
            Ok(r) => tracing::debug!("firewall: {}", r.error.unwrap_or_default()),
            Err(e) => tracing::debug!("firewall: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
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
        let v = parse_rules(r#"[{"port":9000,"proto":"tcp","from":"10.0.0.0/8","note":"NVR \"x\"; drop"}]"#).unwrap();
        assert_eq!(v, vec![r(9000, "tcp", "10.0.0.0/8", "NVR x drop")]);
        assert!(parse_rules(r#"[{"port":0,"proto":"tcp"}]"#).is_err());
        assert!(parse_rules("{}").is_err());
        let many = serde_json::to_string(&vec![r(1, "tcp", "", ""); MAX_CUSTOM + 1]).unwrap();
        assert!(parse_rules(&many).is_err());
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
    fn feed(args: &[&str], script: &str) -> Option<String> {
        let ok = Command::new("unshare").args(["-rn", "true"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        if !ok {
            return None;
        }
        let mut c = Command::new("unshare")
            .arg("-rn")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        c.stdin.take()?.write_all(script.as_bytes()).ok()?;
        let out = c.wait_with_output().ok()?;
        Some(if out.status.success() { String::new() } else { String::from_utf8_lossy(&out.stderr).into_owned() })
    }

    #[test]
    fn nft_accepts_the_ruleset_twice_and_the_removal() {
        let Some(nft) = ["/usr/sbin/nft", "/usr/bin/nft"].into_iter().find(|p| std::path::Path::new(p).exists()) else {
            eprintln!("skipped: nft is not installed");
            return;
        };
        // Loaded for real inside the namespace, twice (the second replaces the first), then removed.
        let script = format!("{}{}{}", ruleset(&plan()), ruleset(&Plan::default()), removal());
        match feed(&[nft, "-f", "-"], &script) {
            None => eprintln!("skipped: no unprivileged network namespaces here"),
            Some(e) if e.contains("Operation not permitted") || e.contains("not supported") => eprintln!("skipped: {e}"),
            Some(e) => assert!(e.is_empty(), "nft refused:\n{e}\n{script}"),
        }
    }

    #[test]
    fn iptables_restore_accepts_both_families() {
        for (v6, tool) in [(false, "iptables-restore"), (true, "ip6tables-restore")] {
            let Some(bin) =
                ["/usr/sbin", "/usr/bin", "/sbin"].iter().map(|d| format!("{d}/{tool}")).find(|p| std::path::Path::new(p).exists())
            else {
                eprintln!("skipped: {tool} is not installed");
                continue;
            };
            let script = iptables_script(&plan(), v6);
            match feed(&[&bin, "--noflush"], &script) {
                None => eprintln!("skipped: no unprivileged network namespaces here"),
                Some(e)
                    if e.contains("Permission denied")
                        || e.contains("not permitted")
                        || e.contains("does not exist")
                        || e.contains("can't initialize") =>
                {
                    eprintln!("skipped ({tool}): {e}")
                }
                Some(e) => assert!(e.is_empty(), "{tool} refused:\n{e}\n{script}"),
            }
        }
    }
}
