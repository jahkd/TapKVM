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

/// The boxes found that are not saved yet; `saved`: the address and the certificate of each saved
/// box. A box is the same one at another address or under a name, so its certificate counts. Only a
/// saved address of this network that the box no longer has (the router gave it another one) leaves
/// it in the list: the saved entry cannot reach it.
pub fn unsaved<'a>(found: &[Found], saved: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Vec<Found> {
    let hex = |f: &str| f.replace(':', "").to_ascii_lowercase();
    found
        .iter()
        .filter(|f| {
            !saved.clone().any(|(address, fingerprint)| {
                let address = tapkvm_proto::normalize_address(address);
                if address == tapkvm_proto::normalize_address(&f.address) {
                    return true;
                }
                let moved = address.parse::<std::net::SocketAddr>().is_ok_and(|a| {
                    let here = match a.ip() {
                        std::net::IpAddr::V4(v4) => v4.is_private(),
                        std::net::IpAddr::V6(v6) => v6.is_unique_local(),
                    };
                    here && !f.ips.contains(&a.ip())
                });
                !f.fingerprint.is_empty() && hex(fingerprint) == hex(&f.fingerprint) && !moved
            })
        })
        .cloned()
        .collect()
}

/// Browse for `timeout`, returning each server once.
pub fn browse(timeout: Duration) -> anyhow::Result<Vec<Found>> {
    let mdns = mdns_sd::ServiceDaemon::new()?;
    let rx = mdns.browse(tapkvm_proto::MDNS_SERVICE)?;
    let deadline = Instant::now() + timeout;
    let mut out: Vec<Found> = Vec::new();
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
                if !out.iter().any(|f| f.address == address) {
                    out.push(Found { name, address, fingerprint, ips: addrs });
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = mdns.shutdown();
    Ok(out)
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
        unsaved(found, saved.iter().copied()).into_iter().map(|f| f.name).collect()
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

    /// The router gave the box another address: the saved entry cannot reach it, so it can be added.
    #[test]
    fn a_box_that_moved_can_be_added_again() {
        let f = [found("rack", &["192.168.1.55"], "abcd")];
        assert_eq!(names(&f, &[("192.168.1.20:443", "abcd")]), ["rack"]);
        assert_eq!(names(&f, &[("192.168.1.20:443", "abcd"), ("192.168.1.55:443", "abcd")]), Vec::<String>::new());
    }
}
