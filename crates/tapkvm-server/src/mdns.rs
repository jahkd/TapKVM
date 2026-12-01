//! mDNS/DNS-SD advertisement (`_tapkvm._tcp.local.`) so clients find the server
//! without typing an IP. TXT records: `v` protocol version, `fp` TLS
//! certificate fingerprint (for pinning), `name` display name.

use mdns_sd::{ServiceDaemon, ServiceInfo};
use tapkvm_proto::{MDNS_SERVICE, PROTOCOL_VERSION};

pub fn advertise(name: &str, host: &str, port: u16, fingerprint: &str) -> anyhow::Result<ServiceDaemon> {
    let daemon = ServiceDaemon::new()?;
    let host_name = format!("{host}.local.");
    let props = [("v", PROTOCOL_VERSION.to_string()), ("fp", fingerprint.to_string()), ("name", name.to_string())];
    let info = ServiceInfo::new(MDNS_SERVICE, name, &host_name, "", port, &props[..])?.enable_addr_auto();
    daemon.register(info)?;
    Ok(daemon)
}
