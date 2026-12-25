//! Notices when the network gives the box another address (D192).
//!
//! [`run`] reads the interface addresses every [`POLL`] and compares them with the
//! last set, which the settings keep across a restart. On a change it:
//! * wakes the connections that the old address held open ([`Addresses::moved`]):
//!   MQTT, audit forwarding and syslog,
//! * gives the signed-in apps the new list ([`Addresses::list`]),
//! * writes an audit entry, a log event and an alert in the bell. The outgoing
//!   alert is optional (`alerts.address_change`, off by default).
//!
//! mDNS announces the new address by itself, and cloudflared connects from the box.

use crate::app::App;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tracing::info;

/// Source of the log event: the last part of this module's path.
pub const SOURCE: &str = "addrwatch";
/// The last set, to find a change across a restart.
const KEY_LAST: &str = "network.last_addresses";
const POLL: Duration = Duration::from_secs(5);
/// A new address counts when the next poll finds it too.
const NEW_POLLS: u32 = 2;
/// An address that only went away counts after a minute: a cable or Wi-Fi often comes back.
const LOST_POLLS: u32 = 12;
/// The most addresses an app gets.
const MAX_SENT: usize = 8;
/// The box's own address on its setup hotspot (`netd`).
const HOTSPOT: Ipv4Addr = Ipv4Addr::new(10, 42, 0, 1);

/// What the other tasks follow.
pub struct Addresses {
    /// `ip:port` of each private address where the apps can reach the box. Only for
    /// signed-in apps on TLS, never for `/api/info`.
    pub list: watch::Sender<Vec<String>>,
    /// Counts the address changes. A waiting task connects again at once.
    pub moved: watch::Sender<u64>,
}

impl Default for Addresses {
    fn default() -> Self {
        Self { list: watch::Sender::new(vec![]), moved: watch::Sender::new(0) }
    }
}

/// The addresses to watch: private IPv4, VPN (100.64/10) and unique-local IPv6, in that
/// order. Not those of containers and virtual machines, of the setup hotspot
/// (`hotspot`: its interface while it is on), or in `skip`.
pub fn private(addrs: &[(String, String)], hotspot: Option<&str>, skip: &[Ipv6Addr]) -> Vec<IpAddr> {
    let mut out: Vec<(u8, IpAddr)> = vec![];
    for (iface, addr) in addrs {
        if ["docker", "br-", "veth", "virbr"].iter().any(|p| iface.starts_with(p)) || hotspot == Some(iface.as_str()) {
            continue;
        }
        let Ok(ip) = addr.split('/').next().unwrap_or_default().parse::<IpAddr>() else { continue };
        let order = match ip {
            IpAddr::V4(HOTSPOT) => continue,
            IpAddr::V4(v) if v.is_private() => 0,
            IpAddr::V4(v) if v.octets()[0] == 100 && v.octets()[1] & 0xc0 == 64 => 1,
            IpAddr::V6(v) if v.is_unique_local() && !skip.contains(&v) => 2,
            _ => continue,
        };
        out.push((order, ip));
    }
    out.sort();
    out.dedup();
    out.into_iter().map(|(_, ip)| ip).collect()
}

/// The IPv6 addresses in `/proc/net/if_inet6` that do not last: temporary (privacy)
/// addresses change every day, and old or unchecked ones are not in use.
pub fn passing(if_inet6: &str) -> Vec<Ipv6Addr> {
    // IFA_F_TEMPORARY, IFA_F_DADFAILED, IFA_F_DEPRECATED, IFA_F_TENTATIVE (linux/if_addr.h).
    const FLAGS: u32 = 0x01 | 0x08 | 0x20 | 0x40;
    if_inet6
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let addr = u128::from_str_radix(f.next()?, 16).ok()?;
            let flags = u32::from_str_radix(f.nth(3)?, 16).ok()?;
            (flags & FLAGS != 0).then(|| addr.into())
        })
        .collect()
}

/// `ip:port` for the apps, for the addresses that the HTTPS listener on `bind` serves.
pub fn served(bind: &str, port: u16, addrs: &[IpAddr]) -> Vec<String> {
    let Ok(bind) = bind.trim_matches(['[', ']']).parse::<IpAddr>() else { return vec![] };
    let serves = |ip: &IpAddr| bind == *ip || (bind.is_unspecified() && (bind.is_ipv6() || ip.is_ipv4()));
    addrs.iter().filter(|ip| serves(ip)).take(MAX_SENT).map(|ip| SocketAddr::new(*ip, port).to_string()).collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    Nothing,
    /// The first set of a box that has no saved one.
    First,
    Changed {
        before: Vec<IpAddr>,
    },
}

/// Compares each poll with the known set.
pub struct Watch {
    known: Vec<IpAddr>,
    /// A different set, and how many polls in a row found it.
    next: (Vec<IpAddr>, u32),
}

impl Watch {
    pub fn new(known: Vec<IpAddr>) -> Self {
        Self { known, next: (vec![], 0) }
    }

    /// No address at all is never a change: the box is offline.
    pub fn poll(&mut self, now: &[IpAddr]) -> Seen {
        if now.is_empty() || now == self.known {
            self.next = (vec![], 0);
            return Seen::Nothing;
        }
        if self.next.0 != now {
            self.next = (now.to_vec(), 0);
        }
        self.next.1 += 1;
        let only_lost = now.iter().all(|a| self.known.contains(a));
        if self.next.1 < if only_lost { LOST_POLLS } else { NEW_POLLS } {
            return Seen::Nothing;
        }
        self.next = (vec![], 0);
        let before = std::mem::replace(&mut self.known, now.to_vec());
        if before.is_empty() { Seen::First } else { Seen::Changed { before } }
    }
}

fn text(a: &[IpAddr]) -> String {
    a.iter().map(IpAddr::to_string).collect::<Vec<_>>().join(", ")
}

/// The set that the last run saved.
pub fn load(app: &App) -> Watch {
    let saved = app.db.setting(KEY_LAST).ok().flatten().unwrap_or_default();
    Watch::new(saved.split(',').filter_map(|a| a.trim().parse().ok()).collect())
}

/// One poll: compare, tell the apps, report a change.
pub fn step(app: &App, w: &mut Watch, now: &[IpAddr]) {
    let seen = w.poll(now);
    // Until a change counts, the apps keep the last list. At the start they get what is there.
    if !now.is_empty() && (now == w.known || app.addresses.list.borrow().is_empty()) {
        let list = served(&app.cfg.server.bind, app.cfg.server.https_port, now);
        app.addresses.list.send_if_modified(|l| {
            let new = *l != list;
            *l = list;
            new
        });
    }
    if seen == Seen::Nothing {
        return;
    }
    let _ = app.db.set_setting_quiet(KEY_LAST, &text(now));
    let Seen::Changed { before } = seen else { return };
    // First, so that the entries below already go out on new connections.
    app.addresses.moved.send_modify(|n| *n += 1);
    let (from, to) = (text(&before), text(now));
    crate::api::audit(app, "system", "-", "system.address_changed", &format!("{from} -> {to}"), "ok");
    info!("the network address changed from {from} to {to}");
    // For the people who can see and change the network settings.
    let title = format!("The network address changed from {from} to {to}");
    let _ = app.db.notice_alert(crate::perm::Perm::NetworkManage.key(), "warn", &title, "network address");
}

/// Background task.
pub async fn run(app: Arc<App>) {
    let mut w = load(&app);
    loop {
        let hotspot = app.wifi.lock().unwrap()["mode"] == "hotspot";
        let skip = passing(&std::fs::read_to_string("/proc/net/if_inet6").unwrap_or_default());
        let now = private(&crate::hwinfo::addresses(), hotspot.then_some(app.cfg.network.wifi_iface.as_str()), &skip);
        step(&app, &mut w, &now);
        tokio::time::sleep(POLL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::test_app;

    fn ips(a: &[&str]) -> Vec<IpAddr> {
        a.iter().map(|x| x.parse().unwrap()).collect()
    }
    fn on(a: &[(&str, &str)]) -> Vec<(String, String)> {
        a.iter().map(|(i, x)| (i.to_string(), x.to_string())).collect()
    }

    #[test]
    fn only_private_addresses_of_real_interfaces_count() {
        let all = on(&[
            ("lo", "127.0.0.1/8"),
            ("lo", "::1/128"),
            ("eth0", "fd00::20/64"),
            ("tailscale0", "100.64.0.7/32"),
            ("wlan0", "192.168.1.20/24"),
            ("eth0", "10.0.0.5/8"),
            ("eth0", "169.254.3.4/16"),
            ("eth0", "fe80::1/64"),
            ("eth0", "192.0.2.7/24"),
            ("eth0", "2001:db8::7/64"),
            ("docker0", "172.17.0.1/16"),
            ("br-12ab", "172.18.0.1/16"),
            ("veth9", "172.19.0.1/16"),
            ("virbr0", "192.168.122.1/24"),
            // The same address on two interfaces is one address.
            ("eth1", "10.0.0.5/8"),
            // A bridge that a person made is a real interface.
            ("br0", "192.168.7.2/24"),
        ]);
        assert_eq!(private(&all, None, &[]), ips(&["10.0.0.5", "192.168.1.20", "192.168.7.2", "100.64.0.7", "fd00::20"]));
        assert_eq!(private(&all, None, &["fd00::20".parse().unwrap()]).len(), 4, "a passing address is left out");
    }

    #[test]
    fn the_setup_hotspot_is_not_an_address_of_the_box() {
        let all = on(&[("wlan0", "10.42.0.1/24"), ("eth0", "192.168.1.20/24")]);
        assert_eq!(private(&all, None, &[]), ips(&["192.168.1.20"]), "also before the helper reports the hotspot");
        let other = on(&[("wlan0", "10.42.1.1/24"), ("eth0", "192.168.1.20/24")]);
        assert_eq!(private(&other, Some("wlan0"), &[]), ips(&["192.168.1.20"]));
        assert_eq!(private(&other, None, &[]).len(), 2);
    }

    #[test]
    fn temporary_ipv6_addresses_are_passing() {
        let t = "fd000000000000000000000000000020 02 40 00 80 eth0\n\
                 fd000000000000000000000000000021 02 40 00 01 eth0\n\
                 fd000000000000000000000000000022 02 40 00 20 eth0\n\
                 fd000000000000000000000000000023 02 40 00 40 eth0\n\
                 not a line\n";
        assert_eq!(passing(t), ["fd00::21", "fd00::22", "fd00::23"].map(|a| a.parse::<Ipv6Addr>().unwrap()));
    }

    #[test]
    fn apps_get_only_addresses_that_the_server_listens_on() {
        let a = ips(&["192.168.1.20", "100.64.0.7", "fd00::20"]);
        assert_eq!(served("0.0.0.0", 443, &a), ["192.168.1.20:443", "100.64.0.7:443"]);
        assert_eq!(served("[::]", 8443, &a), ["192.168.1.20:8443", "100.64.0.7:8443", "[fd00::20]:8443"]);
        assert_eq!(served("192.168.1.20", 443, &a), ["192.168.1.20:443"]);
        assert!(served("127.0.0.1", 443, &a).is_empty());
        let many: Vec<IpAddr> = (1..20).map(|i| IpAddr::from([10, 0, 0, i])).collect();
        assert_eq!(served("0.0.0.0", 443, &many).len(), 8);
    }

    #[test]
    fn a_new_address_counts_when_the_next_poll_finds_it_too() {
        let (a, b, c) = (ips(&["192.168.1.20"]), ips(&["192.168.1.35"]), ips(&["192.168.1.36"]));
        let mut w = Watch::new(a.clone());
        assert_eq!(w.poll(&a), Seen::Nothing);
        assert_eq!(w.poll(&b), Seen::Nothing, "seen once");
        assert_eq!(w.poll(&c), Seen::Nothing, "another one: the count starts again");
        assert_eq!(w.poll(&b), Seen::Nothing);
        assert_eq!(w.poll(&b), Seen::Changed { before: a });
        assert_eq!(w.poll(&b), Seen::Nothing, "reported once");
    }

    #[test]
    fn a_loss_and_the_same_address_again_is_no_change() {
        let a = ips(&["192.168.1.20"]);
        let mut w = Watch::new(a.clone());
        for _ in 0..100 {
            assert_eq!(w.poll(&[]), Seen::Nothing, "offline");
        }
        assert_eq!(w.poll(&a), Seen::Nothing);
        assert_eq!(w.poll(&a), Seen::Nothing);
        // After the loss another address: a change.
        w.poll(&[]);
        w.poll(&ips(&["192.168.1.35"]));
        assert_eq!(w.poll(&ips(&["192.168.1.35"])), Seen::Changed { before: a });
    }

    #[test]
    fn with_two_interfaces_a_short_loss_of_one_is_no_change() {
        let (both, eth) = (ips(&["10.0.0.5", "192.168.1.20"]), ips(&["10.0.0.5"]));
        let mut w = Watch::new(both.clone());
        for _ in 0..LOST_POLLS - 1 {
            assert_eq!(w.poll(&eth), Seen::Nothing);
        }
        assert_eq!(w.poll(&both), Seen::Nothing, "Wi-Fi is back");
        for _ in 0..LOST_POLLS - 1 {
            assert_eq!(w.poll(&eth), Seen::Nothing, "the count started again");
        }
        assert_eq!(w.poll(&eth), Seen::Changed { before: both.clone() }, "gone for a minute");
        assert_eq!(w.poll(&both), Seen::Nothing);
        assert_eq!(w.poll(&both), Seen::Changed { before: eth }, "an added interface");
    }

    #[test]
    fn the_first_set_is_recorded_without_a_report() {
        let a = ips(&["192.168.1.20"]);
        let mut w = Watch::new(vec![]);
        assert_eq!(w.poll(&[]), Seen::Nothing);
        assert_eq!(w.poll(&a), Seen::Nothing);
        assert_eq!(w.poll(&a), Seen::First);
        assert_eq!(w.poll(&a), Seen::Nothing);
    }

    fn reports(app: &App) -> Vec<String> {
        app.db.audit_list(0, None, "system.address_changed").unwrap().into_iter().map(|r| format!("{} {}", r.actor, r.target)).collect()
    }

    #[test]
    fn a_change_is_reported_once_and_the_apps_get_the_list() {
        let (app, _rx) = test_app();
        let mut w = load(&app);
        let (a, b) = (ips(&["192.168.1.20"]), ips(&["192.168.1.35"]));
        step(&app, &mut w, &a);
        assert_eq!(*app.addresses.list.borrow(), ["192.168.1.20:443"], "known to the apps at once");
        step(&app, &mut w, &a);
        assert!(reports(&app).is_empty() && *app.addresses.moved.borrow() == 0, "the first set is silent");
        for _ in 0..3 {
            step(&app, &mut w, &b);
        }
        assert_eq!(reports(&app), ["system 192.168.1.20 -> 192.168.1.35"]);
        assert_eq!(*app.addresses.moved.borrow(), 1);
        assert_eq!(*app.addresses.list.borrow(), ["192.168.1.35:443"]);
        let n = app.db.notices_all().unwrap();
        assert_eq!((n.len(), n[0].title.as_str()), (1, "The network address changed from 192.168.1.20 to 192.168.1.35"));
        // The next change counts up the same alert.
        for _ in 0..2 {
            step(&app, &mut w, &a);
        }
        assert_eq!((app.db.notices_all().unwrap().len(), reports(&app).len()), (1, 2));
    }

    #[test]
    fn a_change_across_a_restart_is_reported() {
        let (app, _rx) = test_app();
        let (a, b) = (ips(&["10.0.0.5", "192.168.1.20"]), ips(&["10.0.0.5", "192.168.1.35"]));
        let mut w = load(&app);
        step(&app, &mut w, &a);
        step(&app, &mut w, &a);
        // The same addresses after a restart: nothing to report.
        let mut w = load(&app);
        step(&app, &mut w, &a);
        step(&app, &mut w, &a);
        assert!(reports(&app).is_empty());
        let mut w = load(&app);
        step(&app, &mut w, &b);
        step(&app, &mut w, &b);
        assert_eq!(reports(&app), ["system 10.0.0.5, 192.168.1.20 -> 10.0.0.5, 192.168.1.35"]);
        let mut w = load(&app);
        step(&app, &mut w, &b);
        step(&app, &mut w, &b);
        assert_eq!(reports(&app).len(), 1, "the new set is saved");
    }

    /// At start one interface can be late. The apps get what is there, then the full list.
    #[test]
    fn the_list_follows_an_interface_that_comes_up_late() {
        let (app, _rx) = test_app();
        app.db.set_setting(KEY_LAST, "10.0.0.5,192.168.1.20").unwrap();
        let mut w = load(&app);
        step(&app, &mut w, &ips(&["10.0.0.5"]));
        assert_eq!(*app.addresses.list.borrow(), ["10.0.0.5:443"]);
        step(&app, &mut w, &ips(&["10.0.0.5", "192.168.1.20"]));
        assert_eq!(app.addresses.list.borrow().len(), 2);
        assert!(reports(&app).is_empty());
    }

    /// The alert setting finds the event by its source.
    #[test]
    fn the_event_source_is_this_module() {
        assert_eq!(module_path!().rsplit("::").nth(1), Some(SOURCE));
    }
}
