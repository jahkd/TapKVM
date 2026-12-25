//! mDNS/DNS-SD advertisement (`_tapkvm._tcp.local.`) so clients find the server
//! without typing an IP. TXT records: `v` protocol version, `fp` TLS
//! certificate fingerprint (for pinning), `name` display name.

use crate::app::App;
use mdns_sd::{ServiceDaemon, ServiceInfo};
use tapkvm_proto::{MDNS_SERVICE, PROTOCOL_VERSION};

fn service(name: &str, host: &str, port: u16, fingerprint: &str) -> anyhow::Result<ServiceInfo> {
    let host_name = format!("{host}.local.");
    let props = [("v", PROTOCOL_VERSION.to_string()), ("fp", fingerprint.to_string()), ("name", name.to_string())];
    Ok(ServiceInfo::new(MDNS_SERVICE, name, &host_name, "", port, &props[..])?.enable_addr_auto())
}

/// The announcement of this server, which can get another name (D193).
pub struct Announced {
    daemon: Option<ServiceDaemon>,
    /// The full name of what is announced now.
    now: Option<String>,
}

impl Announced {
    pub fn new(app: &App, host: &str) -> Self {
        let daemon = ServiceDaemon::new().inspect_err(|e| tracing::warn!("mDNS advertisement failed: {e}")).ok();
        let mut a = Self { daemon, now: None };
        a.rename(app, host);
        a
    }

    /// Announce the server with its name of now, and take back the old announcement.
    pub fn rename(&mut self, app: &App, host: &str) {
        let Some(daemon) = &self.daemon else { return };
        let r = service(&app.server_name(), host, app.cfg.server.https_port, &app.tls_fingerprint).and_then(|info| {
            let full = info.get_fullname().to_string();
            // The same full name (a fixed `[server] name`): registering replaces it.
            if let Some(old) = self.now.take_if(|old| *old != full) {
                let _ = daemon.unregister(&old);
            }
            daemon.register(info)?;
            Ok(full)
        });
        match r {
            Ok(full) => self.now = Some(full),
            Err(e) => tracing::warn!("mDNS advertisement failed: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_announcement_has_the_name_the_host_and_the_certificate() {
        let i = service("rack", "newbox", 8443, "ab").unwrap();
        assert_eq!((i.get_fullname(), i.get_hostname(), i.get_port()), ("rack._tapkvm._tcp.local.", "newbox.local.", 8443));
        assert_eq!(i.get_property_val_str("fp"), Some("ab"));
        assert_eq!(i.get_property_val_str("name"), Some("rack"));
    }
}
