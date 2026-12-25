//! Find TapKVM servers on the local network via mDNS/DNS-SD (`_tapkvm._tcp.local.`).
//! Only works on the same LAN segment; over a VPN (e.g. Tailscale subnet
//! routes) add servers by address instead (DECISIONS.md D26).

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub name: String,
    /// `ip:port` (first IPv4 if available).
    pub address: String,
    /// Certificate fingerprint advertised in the TXT record (hint for pinning).
    pub fingerprint: String,
    /// Every address the box announces (it can be on Wi-Fi and on a cable), without a port.
    pub ips: Vec<std::net::IpAddr>,
}

/// A saved box, as [`unsaved`] compares it.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub address: &'a str,
    pub fingerprint: &'a str,
}

/// The boxes found that are not saved yet. A box is the same one at another address or under a
/// name, so its certificate counts: the saved entry finds it at its new address (D192).
pub fn unsaved<'a>(found: &[Found], saved: impl Iterator<Item = Known<'a>> + Clone) -> Vec<Found> {
    let hex = |f: &str| f.replace(':', "").to_ascii_lowercase();
    found
        .iter()
        .filter(|f| {
            !saved.clone().any(|k| {
                let address = tapkvm_proto::normalize_address(k.address);
                if address == tapkvm_proto::normalize_address(&f.address) {
                    return true;
                }
                !f.fingerprint.is_empty() && hex(k.fingerprint) == hex(&f.fingerprint)
            })
        })
        .cloned()
        .collect()
}

/// Adds what one answer says. A box answers once for each network it is on: one entry, all addresses.
fn add(out: &mut Vec<Found>, f: Found) {
    let same = |o: &&mut Found| o.address == f.address || (!f.fingerprint.is_empty() && o.fingerprint == f.fingerprint);
    match out.iter_mut().find(same) {
        Some(o) => {
            // The answer over IPv6 can come first, with an address that no one can use without its
            // network: the IPv4 address takes its place.
            if o.address.starts_with('[') && !f.address.starts_with('[') {
                o.address = f.address.clone();
            }
            o.ips.extend(f.ips.iter().filter(|i| !o.ips.contains(i)).copied().collect::<Vec<_>>());
        }
        None => out.push(f),
    }
}

/// Browse for `timeout`, returning each server once.
pub fn browse(timeout: Duration) -> anyhow::Result<Vec<Found>> {
    let mut out: Vec<Found> = Vec::new();
    listen(timeout, |f, _| {
        add(&mut out, f);
        false
    })?;
    Ok(out)
}

/// Every address (`ip:port`) that announces the box with this certificate, for
/// `tapkvm_reach::route::set_finder` (D192). Anyone can announce it, so the search goes on
/// for a moment after the first answer (`full`: for its whole time), and the caller checks
/// each address.
pub fn find(fp: &str, full: bool) -> anyhow::Result<Vec<String>> {
    let mut answers: Vec<Vec<String>> = Vec::new();
    listen(Duration::from_millis(2500), |f, port| {
        answers.extend(claims(&f, port, fp));
        !full && !answers.is_empty()
    })?;
    Ok(in_turn(answers))
}

/// The addresses of one answer, when it is about the certificate `fp`.
fn claims(f: &Found, port: u16, fp: &str) -> Option<Vec<String>> {
    let same = !f.fingerprint.is_empty() && f.fingerprint.replace(':', "").to_ascii_lowercase() == fp;
    same.then(|| f.ips.iter().map(|ip| std::net::SocketAddr::new(*ip, port).to_string()).collect())
}

/// The first address of each answer, then the second of each: one device with many addresses
/// does not come before the others.
fn in_turn(answers: Vec<Vec<String>>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in 0..answers.iter().map(Vec::len).max().unwrap_or(0) {
        for a in answers.iter().filter_map(|v| v.get(n)) {
            if !out.contains(a) {
                out.push(a.clone());
            }
        }
    }
    out
}

/// Give each answer and its port to `got`. After it says `true`, listen 400 ms more at most.
fn listen(timeout: Duration, mut got: impl FnMut(Found, u16) -> bool) -> anyhow::Result<()> {
    let mdns = mdns_sd::ServiceDaemon::new()?;
    let rx = mdns.browse(tapkvm_proto::MDNS_SERVICE)?;
    let mut deadline = Instant::now() + timeout;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                let addrs: Vec<std::net::IpAddr> = info.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                let ip = addrs.iter().find(|a| a.is_ipv4()).or(addrs.first());
                let Some(ip) = ip else { continue };
                let address = match ip {
                    std::net::IpAddr::V6(v6) => format!("[{v6}]:{}", info.get_port()),
                    v4 => format!("{v4}:{}", info.get_port()),
                };
                let name = info.get_property_val_str("name").unwrap_or(info.get_fullname()).to_string();
                let fingerprint = info.get_property_val_str("fp").unwrap_or("").to_string();
                if got(Found { name, address, fingerprint, ips: addrs }, info.get_port()) {
                    deadline = deadline.min(Instant::now() + Duration::from_millis(400));
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = mdns.shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, ips: &[&str], fp: &str) -> Found {
        Found {
            name: name.into(),
            address: format!("{}:443", ips[0]),
            fingerprint: fp.into(),
            ips: ips.iter().map(|i| i.parse().unwrap()).collect(),
        }
    }

    fn names(found: &[Found], saved: &[(&str, &str)]) -> Vec<String> {
        let known = saved.iter().map(|(address, fingerprint)| Known { address, fingerprint });
        unsaved(found, known).into_iter().map(|f| f.name).collect()
    }

    /// 1.3.0: a saved box was listed again as a new one when it was saved by its name, or when
    /// it has a second address.
    #[test]
    fn a_saved_box_is_not_listed_again() {
        let f = [found("rack", &["192.168.1.20", "192.168.1.21"], "abcd"), found("lab", &["192.168.1.30"], "ef01")];
        assert_eq!(names(&f, &[]), ["rack", "lab"]);
        for saved in ["192.168.1.20", "192.168.1.20:443", "192.168.1.21:443", "rack.local", "100.64.0.9:443", "kvm.example.com"] {
            assert_eq!(names(&f, &[(saved, "AB:CD")]), ["lab"], "{saved}");
        }
    }

    #[test]
    fn another_box_stays_in_the_list() {
        let f = [found("rack", &["192.168.1.20"], "abcd"), found("old", &["192.168.1.40"], "")];
        assert_eq!(names(&f, &[("192.168.1.99", "1234"), ("rack2.local", "")]), ["rack", "old"], "no certificate is not the same one");
        assert_eq!(names(&f, &[("192.168.1.40", "9999")]), ["rack"], "the same address is the same entry");
    }

    /// The router gave the box another address: the saved entry finds it there (D192), so it is
    /// not a new box. Before, it was listed again and saved twice.
    #[test]
    fn a_box_that_moved_is_still_the_saved_one() {
        let f = [found("rack", &["192.168.1.55"], "abcd")];
        assert_eq!(names(&f, &[("192.168.1.20:443", "abcd")]), Vec::<String>::new());
        assert_eq!(names(&f, &[("192.168.1.20:443", "ef01")]), ["rack"]);
    }

    /// The search for one box: each address and port that announces its certificate, once.
    #[test]
    fn the_search_takes_only_the_certificate_it_looks_for() {
        let ask = |f: Found| claims(&f, 8443, "abcd");
        let rack = ask(found("rack", &["192.168.1.55", "fd00::5"], "AB:CD")).unwrap();
        assert_eq!(rack, ["192.168.1.55:8443", "[fd00::5]:8443"]);
        assert_eq!(ask(found("other", &["192.168.1.56"], "ef01")), None);
        assert_eq!(ask(found("old", &["192.168.1.57"], "")), None);
        let many = vec!["192.168.1.1:1".to_string(), "192.168.1.2:1".into(), "192.168.1.55:8443".into()];
        assert_eq!(in_turn(vec![many, rack]), ["192.168.1.1:1", "192.168.1.55:8443", "192.168.1.2:1", "[fd00::5]:8443"]);
    }

    /// Saved over a VPN, or at the box's cable while this computer is on Wi-Fi: the box announces
    /// only the address of the network it is asked on, and it is still the saved one.
    #[test]
    fn a_box_saved_at_an_address_of_another_network_is_not_new() {
        let f = [found("rack", &["192.168.1.20"], "abcd")];
        for saved in ["10.8.0.2:443", "10.0.0.5", "172.16.4.4:8443", "[fd00::5]:443"] {
            assert_eq!(names(&f, &[(saved, "abcd")]), Vec::<String>::new(), "{saved}");
        }
    }

    #[test]
    fn a_box_on_two_networks_is_one_entry_with_all_its_addresses() {
        let mut out = vec![];
        add(&mut out, found("rack", &["192.168.1.20"], "abcd"));
        add(&mut out, found("rack", &["10.0.0.5"], "abcd"));
        add(&mut out, found("old", &["192.168.1.40"], ""));
        add(&mut out, found("older", &["192.168.1.41"], ""));
        assert_eq!(out.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["rack", "old", "older"]);
        assert_eq!(out[0].ips.len(), 2);
    }

    #[test]
    fn the_ipv4_address_counts_whatever_answer_comes_first() {
        let v6 = Found { address: "[fe80::1]:443".into(), ..found("rack", &["fe80::1"], "abcd") };
        for order in [[v6.clone(), found("rack", &["192.168.1.20"], "abcd")], [found("rack", &["192.168.1.20"], "abcd"), v6]] {
            let mut out = vec![];
            order.into_iter().for_each(|f| add(&mut out, f));
            assert_eq!((out.len(), out[0].address.as_str(), out[0].ips.len()), (1, "192.168.1.20:443", 2));
        }
    }
}
