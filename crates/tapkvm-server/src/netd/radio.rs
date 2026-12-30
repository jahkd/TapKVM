//! Wi-Fi and Bluetooth on and off (D220). Wi-Fi has a third choice: only for the
//! setup hotspot. The choice is `WIFI` in install.env, which the installer reads too.
//! Bluetooth has no file: systemd-rfkill keeps the state of the radio.
//!
//! Part of the root helper (`netd/mod.rs`).

use super::*;
use crate::netd_compliance::{WifiChoice, wifi_choice};
use crate::netd_tools::host;

/// The unit of the installer that unblocks Wi-Fi at each start.
const UNBLOCK_UNIT: &str = "tapkvm-rfkill-unblock.service";
/// A hotspot that nobody uses ends after this time, once the network cable is back.
pub(super) const IDLE_HOTSPOT: Duration = Duration::from_secs(600);

/// The state of the radios of one kind: `None` without such a radio, else "is it on".
pub(super) fn radio_on(kind: &str) -> Option<bool> {
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).map(|t| t.trim().to_string()).unwrap_or_default();
    let all = std::fs::read_dir(host::path("/sys/class/rfkill")).into_iter().flatten().flatten().map(|e| e.path());
    let blocked: Vec<bool> =
        all.filter(|p| read(p.join("type")) == kind).map(|p| read(p.join("soft")) == "1" || read(p.join("hard")) == "1").collect();
    (!blocked.is_empty()).then(|| blocked.iter().any(|b| !b))
}

/// Why there is no Bluetooth radio, for people: `None` if there is one. On a Raspberry Pi,
/// `--serial-adapter` gives the serial port of Bluetooth to the adapter (D195).
pub(super) fn bluetooth_unavailable() -> Option<&'static str> {
    if radio_on("bluetooth").is_some() {
        return None;
    }
    let read = |p: &str| std::fs::read_to_string(host::path(p)).ok();
    let config = crate::board::bootcfg::default_paths("rpi-config-txt").iter().find_map(|p| read(p)).unwrap_or_default();
    let off = crate::sysinfo::config_txt_lines(&config).any(|l| l == "dtoverlay=disable-bt");
    let adapter = read("/etc/tapkvm/install.env").is_some_and(|t| t.lines().any(|l| l.trim() == "SERIAL_ADAPTER=1"));
    Some(match (off, adapter) {
        (true, true) => "the serial port of Bluetooth is in use for the keyboard and mouse adapter",
        (true, false) => "config.txt turns Bluetooth off (dtoverlay=disable-bt)",
        _ => "this device has no Bluetooth",
    })
}

/// `text` with `WIFI` set. The other choices of the installer stay as they are.
fn with_choice(text: &str, choice: WifiChoice) -> String {
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.starts_with("WIFI=")).collect();
    let line = format!("WIFI={}", choice.saved());
    lines.push(&line);
    lines.join("\n") + "\n"
}

impl Netd {
    /// Turn the Wi-Fi radio on, and wait until NetworkManager can use it.
    pub(super) async fn wifi_radio_on(&self) {
        let _ = cmd("rfkill", &["unblock", "wifi"], 10).await;
        let _ = nmcli(&["radio", "wifi", "on"], 10).await;
        for _ in 0..10 {
            let list = nmcli(&["-t", "-f", "DEVICE,STATE", "device"], 10).await.unwrap_or_default();
            if !list.lines().any(|l| l == format!("{}:unavailable", self.iface())) {
                break;
            }
            self.pause(Duration::from_secs(1)).await;
        }
    }

    /// Off again after the hotspot, unless Wi-Fi is on by choice.
    pub(super) async fn wifi_radio_rest(&self) {
        if wifi_choice() != WifiChoice::On && radio_on("wlan") == Some(true) {
            let _ = nmcli(&["radio", "wifi", "off"], 10).await;
        }
    }

    /// End the hotspot of a box that does not use Wi-Fi for its network.
    pub(super) async fn hotspot_leave(&self, why: &str) {
        self.hotspot_down().await;
        {
            let mut st = self.st.lock().await;
            st.mode = Mode::Client;
            st.offline_since = None;
            st.hotspot_since = None;
        }
        self.wifi_radio_rest().await;
        self.event("info", format!("setup hotspot stopped ({why}). Wi-Fi is off again")).await;
    }

    /// The watchdog of a box where Wi-Fi is off, or only for the hotspot.
    /// Returns true if nothing more is to do.
    pub(super) async fn watch_without_wifi(&self, dev: &DevState) -> bool {
        let choice = wifi_choice();
        if choice == WifiChoice::On {
            return false;
        }
        let (mode, since) = {
            let st = self.st.lock().await;
            (st.mode, st.hotspot_since)
        };
        if mode == Mode::Hotspot {
            let idle = since.is_none_or(|t| t.elapsed() >= IDLE_HOTSPOT);
            if dev.ethernet_connected && idle && hotspot_clients(self.iface()).await == 0 {
                self.hotspot_leave("the network cable works").await;
            }
            return true;
        }
        // Off, but the radio is on: turned on by hand, and then used as always.
        if choice == WifiChoice::Off || dev.wifi_connected {
            return false;
        }
        if dev.ethernet_connected {
            self.st.lock().await.offline_since = None;
            self.wifi_radio_rest().await;
            return true;
        }
        let limit = self.cfg.network.offline_timeout_s;
        let known = self.st.lock().await.offline_since;
        let Some(since) = known else {
            self.st.lock().await.offline_since = Some(Instant::now());
            self.event("warn", format!("no network through the cable: the setup hotspot starts in {limit} s")).await;
            return true;
        };
        let secs = since.elapsed().as_secs();
        if secs >= limit
            && let Err(e) = self.hotspot_up(&format!("no network for {secs} s")).await
        {
            self.wifi_radio_rest().await;
            self.hotspot_failed("start", e).await;
        }
        true
    }

    /// Keep a choice for Wi-Fi: in install.env, and for the next start.
    pub(super) async fn keep_wifi_choice(&self, choice: WifiChoice) -> anyhow::Result<()> {
        use std::io::Write;
        let p = host::path("/etc/tapkvm/install.env");
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        let tmp = p.with_extension("env.new");
        let mut f = crate::db::create_with(&tmp, 0o644)?;
        f.write_all(with_choice(&text, choice).as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &p)?;
        // On a box without this unit (another installer), there is nothing to change.
        let act = if choice == WifiChoice::On { "enable" } else { "disable" };
        let _ = cmd("systemctl", &[act, UNBLOCK_UNIT], 20).await;
        Ok(())
    }

    pub(super) async fn set_wifi(&self, choice: WifiChoice) -> anyhow::Result<()> {
        anyhow::ensure!(radio_on("wlan").is_some(), "this device has no Wi-Fi");
        let _op = self.op.lock().await;
        if choice == WifiChoice::On {
            self.keep_wifi_choice(choice).await?;
            self.wifi_radio_on().await;
            anyhow::ensure!(radio_on("wlan") == Some(true), "Wi-Fi is still blocked: check for a hardware switch or the Wi-Fi country");
        } else {
            // Without a cable nobody could reach the box again.
            anyhow::ensure!(
                device_state(self.iface()).await.ethernet_connected,
                "connect a network cable first: without Wi-Fi, this device would have no network"
            );
            self.keep_wifi_choice(choice).await?;
            if self.st.lock().await.mode == Mode::Hotspot {
                self.hotspot_leave("Wi-Fi was turned off").await;
            } else {
                self.st.lock().await.offline_since = None;
                self.wifi_radio_rest().await;
            }
        }
        self.event("info", format!("Wi-Fi: {}", choice.label())).await;
        Ok(())
    }

    pub(super) async fn set_bluetooth(&self, on: bool) -> anyhow::Result<()> {
        if let Some(why) = bluetooth_unavailable() {
            anyhow::bail!("Bluetooth is not available: {why}");
        }
        cmd("rfkill", &[if on { "unblock" } else { "block" }, "bluetooth"], 10).await?;
        anyhow::ensure!(radio_on("bluetooth") == Some(on), "Bluetooth did not change: check for a hardware switch");
        self.event("info", format!("Bluetooth turned {}", if on { "on" } else { "off" })).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_changes_only_its_own_line() {
        let old = "USB_GADGET=0\nWIFI=1\nSERIAL_ADAPTER=1\n";
        assert_eq!(with_choice(old, WifiChoice::Hotspot), "USB_GADGET=0\nSERIAL_ADAPTER=1\nWIFI=hotspot\n");
        assert_eq!(with_choice("", WifiChoice::Off), "WIFI=0\n");
    }
}
