//! Root helper: apply the firewall (D84).
//!
//! `firewall.rs` builds the ruleset text; this file hands it to `nft`, keeps
//! what was applied (in memory and in [`SAVED`], so it is back after a
//! restart before the server asks), and undoes a change that nobody confirmed.
//!
//! The ruleset reaches `nft` on standard input (`nft -f -`): no temp file, no
//! shell, and every value in it was validated in `firewall.rs` first.

use crate::firewall::{Plan, removal, ruleset};
use crate::netd_admin::{Res, run};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What is applied, kept across restarts of the helper and reboots.
pub const SAVED: &str = "/etc/tapkvm/firewall.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Applied {
    pub enabled: bool,
    /// The plan as the server asked for it (without what the helper adds).
    pub wanted: Plan,
    /// The plan as applied (with the SSH port and the hotspot interface).
    pub full: Plan,
}

#[derive(Default)]
struct State {
    now: Option<Applied>,
    /// Waiting for a confirmation: when it runs out, and what to go back to.
    pending: Option<(Instant, Applied)>,
    /// Counts changes, so an old timer doesn't undo a newer change.
    generation: u64,
}

static STATE: Mutex<State> = Mutex::new(State { now: None, pending: None, generation: 0 });

/// How the rules reach the kernel on this system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// nftables: the choice wherever the kernel has it (every supported distribution).
    Nft,
    /// iptables: for vendor kernels built without nftables.
    Iptables,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Backend::Nft => "nftables",
            Backend::Iptables => "iptables",
        }
    }
}

fn bin(name: &str) -> Option<String> {
    ["/usr/sbin", "/usr/bin", "/sbin", "/bin"].iter().map(|d| format!("{d}/{name}")).find(|p| std::path::Path::new(p).exists())
}

/// Pick by what works, not by distribution name: nftables if the tool is
/// there and the kernel answers it, else iptables if that answers, else none
/// (the Security checks page then offers to install nftables).
pub async fn backend() -> Option<Backend> {
    if let Some(nft) = bin("nft")
        && run(&nft, &["list", "tables"], 10).await.is_ok()
    {
        return Some(Backend::Nft);
    }
    if let Some(ipt) = bin("iptables")
        && bin("iptables-restore").is_some()
        && run(&ipt, &["-w", "-S", "INPUT"], 10).await.is_ok()
    {
        return Some(Backend::Iptables);
    }
    None
}

/// Run `prog` with a script on standard input (no temp file, no shell).
async fn pipe(prog: &str, args: &[&str], script: &str) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut c = tokio::process::Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    c.stdin.take().expect("piped").write_all(script.as_bytes()).await?;
    let out =
        tokio::time::timeout(Duration::from_secs(20), c.wait_with_output()).await.map_err(|_| anyhow::anyhow!("{prog} timed out"))??;
    anyhow::ensure!(out.status.success(), "{prog} refused the rules: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

async fn put(a: &Applied) -> anyhow::Result<()> {
    let chain = crate::firewall::CHAIN;
    match backend().await {
        Some(Backend::Nft) => {
            pipe(&bin("nft").unwrap_or_default(), &["-f", "-"], &if a.enabled { ruleset(&a.full) } else { removal() }).await
        }
        Some(Backend::Iptables) => {
            // IPv4 always; IPv6 where ip6tables exists and the kernel has it.
            for (v6, tool) in [(false, "iptables"), (true, "ip6tables")] {
                let (Some(ipt), Some(restore)) = (bin(tool), bin(&format!("{tool}-restore"))) else { continue };
                if v6 && run(&ipt, &["-w", "-S", "INPUT"], 10).await.is_err() {
                    continue;
                }
                if a.enabled {
                    // Fill the chain first, hook it into INPUT after: never a half-filled filter.
                    pipe(&restore, &["-w", "--noflush"], &crate::firewall::iptables_script(&a.full, v6)).await?;
                    if run(&ipt, &["-w", "-C", "INPUT", "-j", chain], 10).await.is_err() {
                        run(&ipt, &["-w", "-I", "INPUT", "1", "-j", chain], 10).await?;
                    }
                } else {
                    let _ = run(&ipt, &["-w", "-D", "INPUT", "-j", chain], 10).await;
                    let _ = run(&ipt, &["-w", "-F", chain], 10).await;
                    let _ = run(&ipt, &["-w", "-X", chain], 10).await;
                }
            }
            Ok(())
        }
        None if !a.enabled => Ok(()),
        None => anyhow::bail!("no firewall tool on this system (Security checks → Firewall → Fix installs nftables)"),
    }
}

fn save(a: &Applied) {
    let _ = std::fs::create_dir_all("/etc/tapkvm");
    if let Ok(text) = serde_json::to_string_pretty(a) {
        let _ = std::fs::write(SAVED, text);
    }
}

/// Is our table in the kernel right now?
pub async fn active() -> bool {
    match backend().await {
        Some(Backend::Nft) => run(&bin("nft").unwrap_or_default(), &["list", "table", "inet", crate::firewall::TABLE], 10).await.is_ok(),
        Some(Backend::Iptables) => {
            run(&bin("iptables").unwrap_or_default(), &["-w", "-C", "INPUT", "-j", crate::firewall::CHAIN], 10).await.is_ok()
        }
        None => false,
    }
}

/// Apply `enabled` + plan. `confirm_secs > 0`: go back to what was there
/// unless [`confirm`] is called in time (a person changed it and must still
/// be able to reach the device). `0`: keep it (the server following settings).
pub async fn apply(enabled: bool, wanted: Plan, full: Plan, confirm_secs: u64) -> Res {
    let next = Applied { enabled, wanted, full };
    let before = {
        let st = STATE.lock().unwrap();
        // Still inside an earlier change's window: its "before" stays the place to go back to.
        st.pending.as_ref().map(|(_, b)| b.clone()).or_else(|| st.now.clone()).unwrap_or_default()
    };
    put(&next).await?;
    let generation = {
        let mut st = STATE.lock().unwrap();
        st.generation += 1;
        st.now = Some(next.clone());
        st.pending = (confirm_secs > 0).then(|| (Instant::now() + Duration::from_secs(confirm_secs), before.clone()));
        st.generation
    };
    if confirm_secs == 0 {
        save(&next);
    } else {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(confirm_secs)).await;
            let back = {
                let mut st = STATE.lock().unwrap();
                if st.generation != generation || st.pending.is_none() {
                    return;
                }
                st.pending = None;
                st.now = Some(before.clone());
                before
            };
            match put(&back).await {
                Ok(()) => tracing::warn!("firewall: the change was not confirmed in {confirm_secs} s and was undone"),
                Err(e) => tracing::error!("firewall: could not undo an unconfirmed change: {e}"),
            }
        });
    }
    Ok(json!({ "applied": true, "enabled": enabled, "confirm_secs": confirm_secs, "mark": crate::firewall::plan_mark(&next.full) }))
}

/// Keep the change that is waiting. An error if nothing is waiting (it was
/// already undone: the caller must not record it as in force).
pub fn confirm() -> Res {
    let mut st = STATE.lock().unwrap();
    anyhow::ensure!(
        st.pending.take().is_some(),
        "nothing to confirm (the change was already undone after {} s)",
        crate::firewall::CONFIRM_SECS
    );
    st.generation += 1;
    if let Some(a) = &st.now {
        save(a);
    }
    Ok(json!({ "confirmed": true }))
}

/// Other firewall managers that are running (their rules apply as well as ours).
async fn others() -> Vec<&'static str> {
    let mut v = Vec::new();
    for unit in ["firewalld", "ufw"] {
        if run("systemctl", &["is-active", unit], 10).await.is_ok_and(|s| s.trim() == "active") {
            v.push(unit);
        }
    }
    v
}

// ---------------------------------------------- other firewall managers (G10)

/// Does `ufw status verbose` let `port/proto` in? Pure, for tests.
/// Inactive ufw or a default "allow (incoming)" lets everything in.
pub fn ufw_allows(status: &str, port: u16, proto: &str) -> bool {
    if status.lines().any(|l| l.trim() == "Status: inactive") {
        return true;
    }
    if status.lines().any(|l| l.starts_with("Default:") && l.contains("allow (incoming)")) {
        return true;
    }
    status.lines().any(|l| {
        let mut w = l.split_whitespace();
        let (Some(to), Some(action)) = (w.next(), w.next()) else { return false };
        // "443/tcp", "443", "22,443/tcp" or "OpenSSH" (application profiles are not resolved).
        let (ports, p) = to.split_once('/').unwrap_or((to, ""));
        (p.is_empty() || p == proto) && action == "ALLOW" && ports.split(',').any(|x| x.parse() == Ok(port))
    })
}

/// firewalld service names for ports TapKVM may use.
fn firewalld_service(port: u16) -> Option<&'static str> {
    match port {
        22 => Some("ssh"),
        80 => Some("http"),
        443 => Some("https"),
        554 => Some("rtsp"),
        3389 => Some("rdp"),
        5900 => Some("vnc-server"),
        _ => None,
    }
}

/// Which of `ports` (port, proto) another running firewall manager blocks:
/// `{manager, blocked: [{port, proto}]}`, or `{manager: null}` without one.
pub async fn others_blocking(ports: &[(u16, String)]) -> Res {
    let other = others().await;
    let mut blocked = vec![];
    let manager = other.first().copied();
    match manager {
        Some("firewalld") => {
            for (p, proto) in ports {
                let by_port = run("firewall-cmd", &["--query-port", &format!("{p}/{proto}")], 10).await.is_ok_and(|s| s.trim() == "yes");
                let by_service = match firewalld_service(*p) {
                    Some(s) => run("firewall-cmd", &["--query-service", s], 10).await.is_ok_and(|o| o.trim() == "yes"),
                    None => false,
                };
                if !by_port && !by_service {
                    blocked.push(json!({ "port": p, "proto": proto }));
                }
            }
        }
        Some("ufw") => {
            let st = run("ufw", &["status", "verbose"], 10).await.unwrap_or_default();
            for (p, proto) in ports {
                if !ufw_allows(&st, *p, proto) {
                    blocked.push(json!({ "port": p, "proto": proto }));
                }
            }
        }
        _ => {}
    }
    Ok(json!({ "manager": manager, "blocked": blocked }))
}

/// Open `ports` in the other firewall manager (the security check's Fix).
pub async fn others_open(ports: &[(u16, String)]) -> Res {
    let other = others().await;
    let mut done = vec![];
    for (p, proto) in ports {
        anyhow::ensure!(*p > 0 && (proto == "tcp" || proto == "udp"), "bad port {p}/{proto}");
        let spec = format!("{p}/{proto}");
        match other.first().copied() {
            Some("firewalld") => {
                run("firewall-cmd", &["--permanent", "--add-port", &spec], 20).await?;
                done.push(spec);
            }
            Some("ufw") => {
                run("ufw", &["allow", &spec], 20).await?;
                done.push(spec);
            }
            _ => anyhow::bail!("no other firewall manager is running"),
        }
    }
    if other.first() == Some(&"firewalld") {
        run("firewall-cmd", &["--reload"], 30).await?;
    }
    Ok(json!({ "message": format!("opened in {}: {}", other.first().copied().unwrap_or("?"), done.join(", ")) }))
}

/// What is in force, when no change is waiting for its confirmation.
pub fn settled() -> Option<Applied> {
    let st = STATE.lock().unwrap();
    if st.pending.is_some() { None } else { st.now.clone() }
}

/// Does the plan as applied still match what it would be now? The helper adds
/// sshd's port and the hotspot interface itself, so a changed SSH port only
/// shows here, never in the server's settings (gap G9).
pub fn needs_refresh(now: &Applied, full_now: &Plan) -> bool {
    now.enabled && &now.full != full_now
}

pub async fn status() -> Res {
    let is_active = active().await;
    let other = others().await;
    let backend = backend().await.map(Backend::name);
    let st = STATE.lock().unwrap();
    let pending = st.pending.as_ref().map(|(t, _)| t.saturating_duration_since(Instant::now()).as_secs().max(1)).unwrap_or(0);
    Ok(json!({
        "backend": backend,
        "active": is_active,
        "enabled": st.now.as_ref().is_some_and(|a| a.enabled),
        "wanted": st.now.as_ref().map(|a| &a.wanted),
        "applied": st.now.as_ref().map(|a| &a.full),
        "pending_secs": pending,
        "other": other,
    }))
}

/// What was in force before the helper stopped (`None`: never set up).
pub fn saved() -> Option<Applied> {
    serde_json::from_str(&std::fs::read_to_string(SAVED).ok()?).ok()
}

/// At helper start: put the saved ruleset back, so the device is not open
/// between boot and the server's first look. `complete` refreshes what the
/// helper adds (the SSH port may have changed meanwhile).
pub async fn restore(complete: impl AsyncFnOnce(Plan) -> Plan) {
    let Some(mut a) = saved() else { return };
    if !a.enabled {
        return;
    }
    a.full = complete(a.wanted.clone()).await;
    match put(&a).await {
        Ok(()) => {
            tracing::info!("firewall: rules restored");
            STATE.lock().unwrap().now = Some(a);
        }
        Err(e) => tracing::warn!("firewall: could not restore the rules: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_ssh_port_refreshes_the_rules() {
        let wanted = Plan::default();
        let full = Plan { ssh_port: 22, ..Default::default() };
        let now = Applied { enabled: true, wanted: wanted.clone(), full: full.clone() };
        assert!(!needs_refresh(&now, &full), "nothing changed");
        assert!(needs_refresh(&now, &Plan { ssh_port: 2222, ..Default::default() }), "sshd moved to 2222");
        let off = Applied { enabled: false, wanted, full };
        assert!(!needs_refresh(&off, &Plan { ssh_port: 2222, ..Default::default() }), "off: nothing to refresh");
    }

    #[test]
    fn what_is_saved_reads_back() {
        let a = Applied {
            enabled: true,
            wanted: Plan {
                auto: vec![crate::firewall::Rule { port: 443, proto: "tcp".into(), from: String::new(), note: "x".into() }],
                ..Default::default()
            },
            full: Plan { ssh_port: 22, ..Default::default() },
        };
        let back: Applied = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(back, a);
        // An older or damaged file is "never set up", not an error.
        assert!(serde_json::from_str::<Applied>("{").is_err());
    }

    /// Without anything waiting, a confirmation is refused: the server then
    /// knows not to store the change as in force.
    #[test]
    fn confirming_nothing_is_an_error() {
        assert!(confirm().is_err());
    }
}

#[cfg(test)]
mod others_tests {
    use super::ufw_allows;

    #[test]
    fn ufw_rules_are_read_per_port_and_protocol() {
        let st = "Status: active\nLogging: on (low)\nDefault: deny (incoming), allow (outgoing), disabled (routed)\n\nTo                         Action      From\n--                         ------      ----\n22/tcp                     ALLOW IN    Anywhere\n443                        ALLOW IN    Anywhere\n5000,5001/tcp              ALLOW IN    Anywhere\n";
        assert!(ufw_allows(st, 22, "tcp"));
        assert!(!ufw_allows(st, 22, "udp"));
        assert!(ufw_allows(st, 443, "tcp"), "no protocol = both");
        assert!(ufw_allows(st, 5001, "tcp"));
        assert!(!ufw_allows(st, 3389, "tcp"));
        assert!(ufw_allows("Status: inactive\n", 3389, "tcp"));
        assert!(ufw_allows("Status: active\nDefault: allow (incoming), allow (outgoing)\n", 3389, "tcp"));
    }
}
