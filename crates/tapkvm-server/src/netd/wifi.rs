//! The Wi-Fi state machine: client mode, the setup hotspot, the watchdog that
//! falls back to it and returns, joining a network (D11, D70).
//!
//! Part of the root helper (`netd/mod.rs`).

use super::*;

impl Netd {
    /// Does this machine have Wi-Fi, and can it be an access point? Probed
    /// (sysfs + `iw`), cached for five minutes: a USB adapter can be plugged in.
    pub(super) async fn wifi_cap(&self) -> crate::wifi_cap::WifiCap {
        if let Some((at, c)) = &self.st.lock().await.cap
            && at.elapsed() < Duration::from_secs(300)
        {
            return c.clone();
        }
        let iface = self.iface().to_string();
        let present = crate::wifi_cap::present_in(&self.host.net_root, &iface);
        let iw = if present {
            match crate::wifi_cap::phy_in(&self.host.net_root, &iface) {
                Some(phy) => cmd("iw", &["phy", &phy, "info"], 5).await.ok(),
                None => cmd("iw", &["list"], 5).await.ok(),
            }
        } else {
            None
        };
        let c = crate::wifi_cap::judge(&iface, present, iw.as_deref());
        self.st.lock().await.cap = Some((Instant::now(), c.clone()));
        c
    }

    /// A failed automatic hotspot start. "Can't exist here" is said once, as a
    /// note; real failures are errors every time.
    pub(super) async fn hotspot_failed(&self, what: &str, e: anyhow::Error) {
        let msg = e.to_string();
        match msg.strip_prefix(NO_HOTSPOT) {
            Some(why) => {
                let first = !std::mem::replace(&mut self.st.lock().await.cap_noted, true);
                if first {
                    self.event("warn", format!("setup hotspot not available: {why}")).await;
                }
            }
            None => self.event("error", format!("could not {what} hotspot: {msg}")).await,
        }
    }

    pub(super) async fn hotspot_up(&self, reason: &str) -> anyhow::Result<()> {
        if let Some(why) = self.wifi_cap().await.hotspot_unavailable {
            anyhow::bail!("{NO_HOTSPOT}{why}");
        }
        let iface = self.iface().to_string();
        // Off, or only for the hotspot (D220): the radio goes on for it.
        if crate::netd_compliance::wifi_not_wanted() {
            self.wifi_radio_on().await;
        }
        // Cache a scan first: with one radio we cannot scan while the AP is up.
        let saved = saved_wifi().await;
        if let Ok(n) = scan(&iface, &saved).await {
            self.st.lock().await.networks = n;
        }
        let _ = nmcli(&["connection", "delete", "id", HOTSPOT_CON], 15).await;
        let ssid = self.hotspot_ssid();
        let psk = self.hotspot_password();
        // The password goes to NetworkManager in a root-only file, not on
        // nmcli's command line (D81).
        let uuid = new_uuid();
        match load_profile(&self.host.profile_dir, &uuid, &hotspot_keyfile(&uuid, &ssid, &iface, &psk)).await {
            Ok(()) => {
                if let Err(e) = nmcli(&["-w", "30", "connection", "up", "uuid", &uuid, "ifname", &iface], 40).await {
                    delete_profile_uuid(&self.host.profile_dir, &uuid).await;
                    return Err(e);
                }
            }
            Err(e) => {
                // Without the hotspot a headless device can't be set up at
                // all, so fall back to nmcli's own hotspot command and say so.
                self.event(
                    "warn",
                    format!("NetworkManager did not take the hotspot profile as a file ({e}): starting it with the nmcli hotspot command"),
                )
                .await;
                nmcli(
                    &[
                        "device",
                        "wifi",
                        "hotspot",
                        "ifname",
                        &iface,
                        "con-name",
                        HOTSPOT_CON,
                        "ssid",
                        &ssid,
                        "band",
                        "bg",
                        "password",
                        &psk,
                    ],
                    40,
                )
                .await?;
                let _ = nmcli(&["connection", "modify", HOTSPOT_CON, "connection.autoconnect", "no"], 10).await;
            }
        }
        {
            let mut st = self.st.lock().await;
            st.mode = Mode::Hotspot;
            st.hotspot_since = Some(Instant::now());
            st.last_retry = Some(Instant::now());
        }
        self.event(
            "warn",
            format!("setup hotspot '{ssid}' started ({reason}). Join it: the setup page opens by itself, or open http://tapkvm.setup"),
        )
        .await;
        Ok(())
    }

    pub(super) async fn hotspot_down(&self) {
        let _ = nmcli(&["connection", "down", "id", HOTSPOT_CON], 20).await;
    }

    /// Try saved networks. Returns true if Wi-Fi is now connected.
    pub(super) async fn try_saved(&self) -> bool {
        let iface = self.iface().to_string();
        let _ = nmcli(&["-w", "40", "device", "connect", &iface], 50).await;
        device_state(&iface).await.wifi_connected
    }

    pub(super) async fn enter_client_mode(&self, ssid: Option<String>) {
        let mut st = self.st.lock().await;
        st.mode = Mode::Client;
        st.offline_since = None;
        st.tried_reconnect = false;
        st.tried_radio = false;
        st.hotspot_since = None;
        drop(st);
        self.event("info", format!("Wi-Fi connected{}", ssid.map(|s| format!(" to '{s}'")).unwrap_or_default())).await;
    }

    pub(super) async fn watchdog_tick(&self) {
        let Ok(_op) = self.op.try_lock() else { return };
        let iface = self.iface().to_string();
        let dev = device_state(&iface).await;
        if self.watch_without_wifi(&dev).await {
            return;
        }
        let (mode, first) = {
            let mut st = self.st.lock().await;
            let f = st.first_check;
            st.first_check = false;
            (st.mode, f)
        };
        match mode {
            Mode::Client => {
                if dev.wifi_connected {
                    let was_offline = self.st.lock().await.offline_since.is_some();
                    if was_offline {
                        self.enter_client_mode(dev.wifi_connection).await;
                    }
                    return;
                }
                if dev.ethernet_connected || crate::netd_compliance::wifi_kept_off() {
                    self.st.lock().await.offline_since = None;
                    return;
                }
                if first && saved_wifi().await.is_empty() {
                    if let Err(e) = self.hotspot_up("no saved Wi-Fi networks").await {
                        self.hotspot_failed("start", e).await;
                    }
                    return;
                }
                let (offline, tried_reconnect, tried_radio) = {
                    let mut st = self.st.lock().await;
                    if st.offline_since.is_none() {
                        drop(st);
                        self.event("warn", "Wi-Fi disconnected".into()).await;
                        st = self.st.lock().await;
                        st.offline_since = Some(Instant::now());
                    }
                    (st.offline_since.unwrap().elapsed(), st.tried_reconnect, st.tried_radio)
                };
                if offline >= Duration::from_secs(self.cfg.network.offline_timeout_s) {
                    if let Err(e) = self.hotspot_up(&format!("no Wi-Fi for {} s", offline.as_secs())).await {
                        self.hotspot_failed("start", e).await;
                    }
                } else if offline >= Duration::from_secs(60) && !tried_radio && !crate::netd_compliance::wifi_not_wanted() {
                    self.st.lock().await.tried_radio = true;
                    self.audited("info", "wifi.radio_restart", "Wi-Fi still down after 60 s: restarting the radio".into()).await;
                    let _ = nmcli(&["radio", "wifi", "off"], 10).await;
                    self.pause(Duration::from_secs(2)).await;
                    let _ = nmcli(&["radio", "wifi", "on"], 10).await;
                    let _ = cmd("iw", &["dev", &iface, "set", "power_save", "off"], 5).await;
                } else if offline >= Duration::from_secs(30) && !tried_reconnect {
                    self.st.lock().await.tried_reconnect = true;
                    self.audited("info", "wifi.reconnect", "Wi-Fi down for 30 s: asking NetworkManager to reconnect".into()).await;
                    let _ = nmcli(&["-w", "20", "device", "connect", &iface], 30).await;
                }
            }
            Mode::Hotspot => {
                let due = {
                    let st = self.st.lock().await;
                    st.last_retry.map(|t| t.elapsed() >= Duration::from_secs(self.cfg.network.hotspot_retry_s)).unwrap_or(true)
                };
                if !due {
                    return;
                }
                self.st.lock().await.last_retry = Some(Instant::now());
                if hotspot_clients(&iface).await > 0 || saved_wifi().await.is_empty() {
                    return;
                }
                self.event("info", "hotspot idle: retrying saved Wi-Fi networks".into()).await;
                self.hotspot_down().await;
                if self.try_saved().await {
                    let d = device_state(&iface).await;
                    self.enter_client_mode(d.wifi_connection).await;
                } else if let Err(e) = self.hotspot_up("saved networks still unreachable").await {
                    self.hotspot_failed("restart", e).await;
                }
            }
        }
    }

    /// What nmcli says for the status, read again after an event or [`STATUS_FOR`].
    async fn seen(&self, iface: &str) -> Seen {
        let seq = {
            let st = self.st.lock().await;
            if let Some(s) = &st.seen
                && s.seq == st.seq
                && s.at.elapsed() < STATUS_FOR
            {
                return s.clone();
            }
            st.seq
        };
        let dev = device_state(iface).await;
        let (ssid, signal, ip) = active_wifi_info(iface).await;
        let saved = saved_wifi().await;
        let s = Seen { at: Instant::now(), seq, dev, ssid, signal, ip, saved };
        self.st.lock().await.seen = Some(s.clone());
        s
    }

    pub(super) async fn status(&self) -> serde_json::Value {
        let iface = self.iface().to_string();
        self.wifi_cap().await;
        let Seen { dev, ssid, signal, ip, saved, .. } = self.seen(&iface).await;
        let st = self.st.lock().await;
        let clients = if st.mode == Mode::Hotspot { Some(hotspot_clients(&iface).await) } else { None };
        let cap = st.cap.as_ref().map(|(_, c)| c.clone());
        json!({
            "wifi_present": cap.as_ref().map(|c| c.present),
            "hotspot_available": cap.as_ref().map(|c| c.hotspot_ok()),
            "hotspot_unavailable": cap.as_ref().and_then(|c| c.hotspot_unavailable.clone()),
            "mode": if st.mode == Mode::Hotspot { "hotspot" } else { "client" },
            "wifi_choice": crate::netd_compliance::wifi_choice(),
            "bluetooth": super::radio::radio_on("bluetooth"),
            "bluetooth_unavailable": super::radio::bluetooth_unavailable(),
            "connected": dev.wifi_connected,
            "ethernet": dev.ethernet_connected,
            "ethernet_link": dev.ethernet_link,
            "ssid": if dev.wifi_connected { ssid } else { None },
            "signal": if dev.wifi_connected { signal } else { None },
            "ip": ip,
            "offline_secs": st.offline_since.map(|t| t.elapsed().as_secs()),
            "hotspot_ssid": self.hotspot_ssid(),
            "hotspot_clients": clients,
            "connecting": st.connecting,
            "last_error": st.last_error,
            "networks": st.networks,
            "saved": saved,
            "events": st.events,
        })
    }

    pub(super) async fn connect(self: Arc<Self>, ssid: String, password: Option<String>, hidden: bool) {
        let _op = self.op.lock().await;
        self.st.lock().await.connecting = Some(ssid.clone());
        let iface = self.iface().to_string();
        let was_hotspot = self.st.lock().await.mode == Mode::Hotspot;
        if was_hotspot {
            self.hotspot_down().await;
            self.pause(Duration::from_secs(1)).await;
        }
        self.event("info", format!("connecting to Wi-Fi '{ssid}'")).await;
        // Who joins a network wants Wi-Fi: it stays on if that works (D220).
        let not_used = crate::netd_compliance::wifi_not_wanted();
        if not_used {
            self.wifi_radio_on().await;
        }
        let security = self.st.lock().await.networks.iter().find(|n| n.ssid == ssid).map(|n| n.security.clone());
        // `ours` = the profile this join created from a file (D81); on failure
        // only that one is removed, never an older working profile of the
        // same name.
        let mut ours: Option<String> = None;
        // The profiles of that name from before: nmcli's own join uses one of
        // them, or makes a new one.
        let profiles = async || {
            let l = nmcli(&["-t", "-f", "UUID,NAME,TYPE", "connection", "show"], 10).await;
            l.map(|l| wifi_profile_uuids(&l, &ssid))
        };
        let before = profiles().await;
        let res = match password.as_deref().filter(|p| !p.is_empty()) {
            None => nmcli(&join_argv(&ssid, &iface, None, hidden), 60).await,
            Some(p) => {
                let uuid = new_uuid();
                let loaded = match key_mgmt_for(security.as_deref()) {
                    Some(km) => load_profile(&self.host.profile_dir, &uuid, &wifi_keyfile(&uuid, &ssid, &iface, p, km, hidden)).await,
                    None => Err(anyhow::anyhow!("this kind of network ({}) is joined by nmcli itself", security.as_deref().unwrap_or("?"))),
                };
                match loaded {
                    Ok(()) => {
                        ours = Some(uuid.clone());
                        nmcli(&["-w", "45", "connection", "up", "uuid", &uuid, "ifname", iface.as_str()], 60).await
                    }
                    Err(e) => {
                        // Joining matters more than how the password is handed
                        // over: use nmcli's own command, and say so.
                        self.event("warn", format!("Wi-Fi password handed to NetworkManager on the command line ({e})")).await;
                        nmcli(&join_argv(&ssid, &iface, Some(p), hidden), 60).await
                    }
                }
            }
        };
        self.st.lock().await.connecting = None;
        match res {
            Ok(_) if device_state(&iface).await.wifi_connected => {
                // The new profile works: older ones of the same name go.
                if let Some(keep) = &ours
                    && let Ok(listing) = nmcli(&["-t", "-f", "UUID,NAME,TYPE", "connection", "show"], 10).await
                {
                    for old in wifi_profile_uuids(&listing, &ssid).into_iter().filter(|u| u != keep) {
                        let _ = nmcli(&["connection", "delete", "uuid", &old], 15).await;
                    }
                }
                self.st.lock().await.last_error = None;
                if not_used && let Err(e) = self.keep_wifi_choice(crate::netd_compliance::WifiChoice::On).await {
                    self.event("warn", format!("Wi-Fi is on, but not for the next start: {e}")).await;
                }
                self.enter_client_mode(Some(ssid)).await;
            }
            other => {
                let err = match other {
                    Err(e) => e.to_string(),
                    Ok(_) => "not connected after joining".into(),
                };
                // Don't leave a broken profile behind (it would be retried forever).
                match &ours {
                    Some(uuid) => delete_profile_uuid(&self.host.profile_dir, uuid).await,
                    None => {
                        if let (Ok(before), Ok(now)) = (&before, profiles().await) {
                            for new in now.iter().filter(|u| !before.contains(u)) {
                                let _ = nmcli(&["connection", "delete", "uuid", new], 15).await;
                            }
                        }
                    }
                }
                self.st.lock().await.last_error = Some(format!("could not join '{ssid}': {err}"));
                self.event("warn", format!("could not join Wi-Fi '{ssid}': {err}")).await;
                let dev = device_state(&iface).await;
                if !dev.wifi_connected
                    && !dev.ethernet_connected
                    && !self.try_saved().await
                    && let Err(e) = self.hotspot_up("joining the chosen network failed").await
                {
                    self.hotspot_failed("restart", e).await;
                }
                if self.st.lock().await.mode != Mode::Hotspot {
                    self.wifi_radio_rest().await;
                }
            }
        }
    }
}
