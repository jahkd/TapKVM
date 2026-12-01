//! Find TapKVM servers on the local network via mDNS/DNS-SD (`_tapkvm._tcp.local.`).
//! Only works on the same LAN segment; over a VPN (e.g. Tailscale subnet
//! routes) add servers by address instead (DECISIONS.md D26).

use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    /// `ip:port` (first IPv4 if available).
    pub address: String,
    /// Certificate fingerprint advertised in the TXT record (hint for pinning).
    pub fingerprint: String,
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
                    out.push(Found { name, address, fingerprint });
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = mdns.shutdown();
    Ok(out)
}
