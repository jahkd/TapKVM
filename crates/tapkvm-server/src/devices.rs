//! "Connected devices" card (DECISIONS.md D54): what is plugged into or talking
//! to the box right now.
//!
//! * **USB devices** from sysfs (`/sys/bus/usb/devices`): readable without root.
//! * **USB keyboard/mouse link** (when the box acts as a keyboard and mouse for
//!   the HDMI source, D44): the USB device controller's state, e.g. `configured`
//!   once the host has accepted it.
//! * **HDMI source**: the capture input's state and the mode it sends.
//! * **Network neighbours**: devices the box exchanged traffic with recently
//!   (the kernel's ARP table, `/proc/net/arp`), e.g. the DVR and the router.
//!   Hardware addresses are shown only to people who manage the network.
//!
//! All parsing is pure (paths are parameters) so it's tested without hardware.

use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UsbDevice {
    /// Bus position, e.g. `1-1.2`.
    pub port: String,
    pub vendor_id: String,
    pub product_id: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    /// Link speed in Mbit/s as the kernel reports it (1.5, 12, 480, 5000 …).
    pub speed: Option<String>,
    /// USB class of the device (`09` = hub, `00` = see interfaces).
    pub class: Option<String>,
}

fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// USB devices under `root` (normally `/sys/bus/usb/devices`). Interfaces
/// (`1-1:1.0`) and root hubs (`usb1`) are skipped.
pub fn usb_devices(root: &Path) -> Vec<UsbDevice> {
    let Ok(d) = std::fs::read_dir(root) else { return vec![] };
    let mut v: Vec<UsbDevice> = d
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.contains(':') || name.starts_with("usb") {
                return None;
            }
            let p = e.path();
            Some(UsbDevice {
                port: name,
                vendor_id: read_trim(&p.join("idVendor"))?,
                product_id: read_trim(&p.join("idProduct"))?,
                manufacturer: read_trim(&p.join("manufacturer")),
                product: read_trim(&p.join("product")),
                speed: read_trim(&p.join("speed")),
                class: read_trim(&p.join("bDeviceClass")),
            })
        })
        .collect();
    v.sort_by(|a, b| a.port.cmp(&b.port));
    v
}

/// State of each USB device controller (`/sys/class/udc/*/state`): present only
/// on boards that can act as a USB device (Pi Zero, many SBCs' OTG port).
pub fn usb_gadget_links(root: &Path) -> Vec<(String, String, Option<String>)> {
    let Ok(d) = std::fs::read_dir(root) else { return vec![] };
    let mut v: Vec<_> = d
        .flatten()
        .map(|e| {
            let p = e.path();
            (
                e.file_name().to_string_lossy().into_owned(),
                read_trim(&p.join("state")).unwrap_or_else(|| "unknown".into()),
                read_trim(&p.join("current_speed")),
            )
        })
        .collect();
    v.sort();
    v
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Neighbour {
    pub ip: String,
    /// `None` unless the viewer may see hardware addresses.
    pub mac: Option<String>,
    pub interface: String,
}

/// Parse `/proc/net/arp`. Incomplete entries (flags 0x0, all-zero address) are
/// skipped. `show_mac` hides hardware addresses from people who don't manage
/// the network.
pub fn arp_neighbours(text: &str, show_mac: bool) -> Vec<Neighbour> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 6 || f[2] == "0x0" || f[3] == "00:00:00:00:00:00" {
                return None;
            }
            Some(Neighbour { ip: f[0].to_string(), mac: show_mac.then(|| f[3].to_string()), interface: f[5].to_string() })
        })
        .collect()
}

/// Friendly words for the USB device controller state.
pub fn gadget_state_words(state: &str) -> &'static str {
    match state {
        "configured" => "connected: the host is using the keyboard and mouse",
        "not attached" => "no host: the cable is unplugged, the host is off, or the host switched its port off (replug the cable)",
        "powered" | "default" | "addressed" => "connecting…",
        "suspended" => "host asleep",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_devices_skip_interfaces_and_root_hubs() {
        let root = crate::testtmp::dir("usb");
        let _ = std::fs::remove_dir_all(&root);
        for (dir, files) in [
            (
                "1-1",
                vec![
                    ("idVendor", "046d"),
                    ("idProduct", "c52b"),
                    ("manufacturer", "Logitech"),
                    ("product", "USB Receiver"),
                    ("speed", "12"),
                ],
            ),
            ("1-1:1.0", vec![("bInterfaceClass", "03")]),
            ("usb1", vec![("idVendor", "1d6b"), ("idProduct", "0002")]),
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            for (f, c) in files {
                std::fs::write(root.join(dir).join(f), format!("{c}\n")).unwrap();
            }
        }
        let v = usb_devices(&root);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].product.as_deref(), Some("USB Receiver"));
        assert_eq!(v[0].speed.as_deref(), Some("12"));
        assert!(usb_devices(Path::new("/nonexistent")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn arp_hides_incomplete_entries_and_optionally_macs() {
        let t = "IP address       HW type     Flags       HW address            Mask     Device\n\
                 10.10.0.1        0x1         0x2         58:9c:fc:10:9c:b3     *        wlan0\n\
                 10.10.0.9        0x1         0x0         00:00:00:00:00:00     *        wlan0\n";
        let v = arp_neighbours(t, false);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].mac, None);
        assert_eq!(arp_neighbours(t, true)[0].mac.as_deref(), Some("58:9c:fc:10:9c:b3"));
    }

    #[test]
    fn gadget_words() {
        assert!(gadget_state_words("configured").starts_with("connected"));
        assert!(gadget_state_words("not attached").contains("unplugged"));
    }
}
