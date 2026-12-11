//! Does this machine have Wi-Fi, and can that Wi-Fi act as an access point?
//!
//! The setup hotspot (D11) needs both. Boards without Wi-Fi (PCs, Ethernet-only
//! boards) and adapters that can't do AP mode (some USB sticks) must not offer
//! it, must not try to start it when the network is down, and must say so on
//! the Wi-Fi page and in the Security checks instead of failing every two minutes.
//! Probed on the device, never assumed from the board (D69: probe first).

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct WifiCap {
    /// The configured interface exists and is a Wi-Fi interface.
    pub present: bool,
    /// It lists `AP` among its supported modes. `None` = couldn't ask (`iw` missing).
    pub ap_mode: Option<bool>,
    /// Why the hotspot is unavailable; `None` = it is available.
    pub hotspot_unavailable: Option<String>,
}

impl WifiCap {
    pub fn hotspot_ok(&self) -> bool {
        self.hotspot_unavailable.is_none()
    }
}

/// Is `iface` a Wi-Fi interface? (`/sys/class/net/<iface>/phy80211` or `/wireless`.)
pub fn present_in(root: &str, iface: &str) -> bool {
    let d = std::path::Path::new(root).join(iface);
    d.join("phy80211").exists() || d.join("wireless").exists()
}

/// The radio behind an interface (`phy0`), for `iw phy <name> info`.
pub fn phy_in(root: &str, iface: &str) -> Option<String> {
    std::fs::read_to_string(std::path::Path::new(root).join(iface).join("phy80211/name"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Does `iw phy … info` / `iw list` output list AP among "Supported interface modes"?
pub fn supports_ap(iw: &str) -> bool {
    let mut in_modes = false;
    for l in iw.lines() {
        let t = l.trim();
        if t.starts_with("Supported interface modes") {
            in_modes = true;
        } else if in_modes {
            match t.strip_prefix("* ") {
                Some("AP") => return true,
                Some(_) => {}
                None => in_modes = false, // next section
            }
        }
    }
    false
}

/// Put the pieces together (pure, for tests). `iw` = the command's output, or
/// `None` when it couldn't be run.
pub fn judge(iface: &str, present: bool, iw: Option<&str>) -> WifiCap {
    if !present {
        return WifiCap {
            present: false,
            ap_mode: None,
            hotspot_unavailable: Some(format!(
                "this device has no Wi-Fi interface ({iface}); use Ethernet, or add a Wi-Fi adapter and set its name in the config"
            )),
        };
    }
    let ap = iw.map(supports_ap);
    WifiCap {
        present: true,
        ap_mode: ap,
        hotspot_unavailable: (ap == Some(false))
            .then(|| format!("the Wi-Fi adapter ({iface}) can't act as an access point, so the setup hotspot is not available")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZERO_W: &str = "Wiphy phy0\n\tmax # scan SSIDs: 10\n\tSupported interface modes:\n\t\t * IBSS\n\t\t * managed\n\t\t * AP\n\t\t * P2P-client\n\t\t * P2P-GO\n\t\t * P2P-device\n\tBand 1:\n\t\tCapabilities: 0x1020\n";
    const CLIENT_ONLY: &str = "Wiphy phy1\n\tSupported interface modes:\n\t\t * managed\n\t\t * monitor\n\tBand 1:\n\t\t * AP\n";

    #[test]
    fn access_point_mode_is_read_from_the_modes_list_only() {
        assert!(supports_ap(ZERO_W));
        assert!(!supports_ap(CLIENT_ONLY), "an '* AP' line outside the modes list doesn't count");
        assert!(!supports_ap(""));
        assert!(!supports_ap("Supported interface modes:\n\t\t * AP/VLAN\n"), "AP/VLAN alone is not AP");
    }

    #[test]
    fn hotspot_availability() {
        let none = judge("wlan0", false, None);
        assert!(!none.present && !none.hotspot_ok() && none.hotspot_unavailable.unwrap().contains("no Wi-Fi interface (wlan0)"));
        let ok = judge("wlan0", true, Some(ZERO_W));
        assert!(ok.present && ok.ap_mode == Some(true) && ok.hotspot_ok());
        let no_ap = judge("wlx00", true, Some(CLIENT_ONLY));
        assert!(no_ap.present && !no_ap.hotspot_ok() && no_ap.hotspot_unavailable.unwrap().contains("access point"));
        // `iw` missing: don't block a hotspot that would probably work.
        let unknown = judge("wlan0", true, None);
        assert!(unknown.ap_mode.is_none() && unknown.hotspot_ok());
    }

    #[test]
    fn wifi_interfaces_are_recognised_in_sysfs() {
        let d = std::env::temp_dir().join(format!("tapkvm-wificap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("wlan0/phy80211")).unwrap();
        std::fs::write(d.join("wlan0/phy80211/name"), "phy0\n").unwrap();
        std::fs::create_dir_all(d.join("eth0")).unwrap();
        let root = d.to_str().unwrap();
        assert!(present_in(root, "wlan0") && !present_in(root, "eth0") && !present_in(root, "wlan9"));
        assert_eq!(phy_in(root, "wlan0").as_deref(), Some("phy0"));
        assert_eq!(phy_in(root, "eth0"), None);
        std::fs::remove_dir_all(d).unwrap();
    }
}
