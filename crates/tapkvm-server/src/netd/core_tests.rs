//! The root helper's Wi-Fi state machine, watchdog, self-repair and request
//! table, run against scripted system tools (`nm::script`, D142) and a
//! temporary folder in place of `/etc`, `/sys` and `/proc` ([`Host`]). Same
//! answers on any machine, root or not, with or without NetworkManager.

use super::nm::script::Script;
use super::*;
use crate::wifi_cap::WifiCap;
use std::path::{Path, PathBuf};

const DEV: &str = "nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device";
const DEV_UP: &str = "wlan0:wifi:connected:Home\nlo:loopback:unmanaged:\n";
const DEV_DOWN: &str = "wlan0:wifi:disconnected:\n";
const SAVED: &str = "nmcli -t -f NAME,TYPE connection show";
const SAVED_HOME: &str = "Home:802-11-wireless\ntapkvm-hotspot:802-11-wireless\nWired connection 1:802-3-ethernet\n";
const SCAN: &str = "nmcli -t -f SSID,SIGNAL,SECURITY device wifi list ifname wlan0";
const PROFILES: &str = "nmcli -t -f UUID,NAME,TYPE connection show";
const HOTSPOT_UP: &str = "nmcli -w 30 connection up uuid";
const JOIN_UP: &str = "nmcli -w 45 connection up uuid";
const STATIONS: &str = "iw dev wlan0 station dump";

/// A helper whose files live in a fresh temporary folder; `wifi` = it has a
/// Wi-Fi adapter that can be an access point (no probing).
fn raw(tag: &str, wifi: bool) -> (Netd, PathBuf) {
    let d = crate::testtmp::dir(&format!("netd-core-{tag}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("nm")).unwrap();
    std::fs::create_dir_all(d.join("net/wlan0")).unwrap();
    let mut cfg = Config::default();
    cfg.network.wifi_iface = "wlan0".into();
    cfg.network.hotspot_ssid_prefix = "TapKVM".into();
    cfg.network.hotspot_password_file = d.join("hotspot.psk").to_string_lossy().into_owned();
    cfg.server.data_dir = d.join("data");
    let mut n = Netd::new(cfg);
    n.host = Host {
        ssid_file: d.join("hotspot.ssid"),
        profile_dir: d.join("nm"),
        net_root: d.join("net").to_string_lossy().into_owned(),
        reboot_log: d.join("repair/netd-reboots"),
        journal_dropin: d.join("journald/tapkvm.conf"),
        journal_persistent_dir: d.join("var-log-journal"),
        proc_modules: d.join("modules"),
        wait: false,
    };
    if wifi {
        n.st.get_mut().cap = Some((Instant::now(), WifiCap { present: true, ap_mode: Some(true), hotspot_unavailable: None }));
    }
    (n, d)
}

fn setup(tag: &str, wifi: bool) -> (Arc<Netd>, PathBuf) {
    let (n, d) = raw(tag, wifi);
    (Arc::new(n), d)
}

/// A device with a saved network "Home" that is out of reach.
fn base() -> Arc<Script> {
    Script::new(&[
        (DEV, Ok(DEV_DOWN)),
        (SAVED, Ok(SAVED_HOME)),
        (SCAN, Ok("Home:70:WPA2\nHome:82:WPA2\nCafe:40:\n:30:WPA2\nOffice\\:5G:55:WPA3\nshort\n")),
        ("nmcli connection load", Ok("")),
        ("nmcli -g connection.uuid connection show uuid", Ok("x\n")),
        (HOTSPOT_UP, Ok("")),
        ("nmcli connection delete", Ok("")),
        ("nmcli connection down id tapkvm-hotspot", Ok("")),
        ("nmcli -w 40 device connect wlan0", Ok("")),
        (STATIONS, Ok("")),
    ])
}

async fn with<F: std::future::Future>(s: &Arc<Script>, f: F) -> F::Output {
    nm::with_runner(s.clone(), f).await
}

async fn events(n: &Netd) -> Vec<serde_json::Value> {
    n.st.lock().await.events.iter().cloned().collect()
}

async fn last_event(n: &Netd) -> serde_json::Value {
    n.st.lock().await.events.back().cloned().unwrap_or_default()
}

async fn said(n: &Netd, part: &str) -> bool {
    events(n).await.iter().any(|e| e["message"].as_str().unwrap_or("").contains(part))
}

fn files_in(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

fn mode_of(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

fn ago(secs: u64) -> Instant {
    Instant::now().checked_sub(Duration::from_secs(secs)).unwrap()
}

// ------------------------------------------------------------------ status

#[tokio::test]
async fn status_reads_the_device_the_network_and_the_hotspot_name() {
    let (n, d) = setup("status", true);
    std::fs::write(d.join("net/wlan0/address"), "b8:27:eb:12:ab:cd\n").unwrap();
    let s = base();
    s.set(DEV, Ok("wlan0:wifi:connected:Home\neth0:ethernet:connected:Wired connection 1\neth1:ethernet:connected:DVR\nbad line\n"));
    s.set("nmcli -g IP4.GATEWAY,IP6.GATEWAY device show eth0", Ok("192.168.1.1\n\n"));
    s.set("nmcli -g IP4.GATEWAY,IP6.GATEWAY device show eth1", Ok("--\n--\n"));
    s.set("nmcli -t -f ACTIVE,SSID,SIGNAL", Ok("no:Other:20\nyes:Home:67\n"));
    s.set("nmcli -g IP4.ADDRESS device show wlan0", Ok("192.168.1.50/24\n"));
    let st = with(&s, n.status()).await;
    assert_eq!(st["mode"], "client");
    assert_eq!((st["connected"].as_bool(), st["ethernet"].as_bool(), st["ethernet_link"].as_bool()), (Some(true), Some(true), Some(true)));
    assert_eq!((st["ssid"].as_str(), st["signal"].as_u64(), st["ip"].as_str()), (Some("Home"), Some(67), Some("192.168.1.50")));
    assert_eq!(st["saved"], json!(["Home"]), "the hotspot and wired profiles are not Wi-Fi networks to offer");
    assert_eq!(st["hotspot_ssid"], "TapKVM-ABCD", "named after the end of the MAC address");
    assert!(st["hotspot_clients"].is_null(), "only counted in hotspot mode");
    assert_eq!((st["wifi_present"].as_bool(), st["hotspot_available"].as_bool()), (Some(true), Some(true)));

    // A name the admin chose wins; an empty file doesn't count.
    std::fs::write(d.join("hotspot.ssid"), "  My Setup \n").unwrap();
    assert_eq!(n.hotspot_ssid(), "My Setup");
    std::fs::write(d.join("hotspot.ssid"), "\n").unwrap();
    assert_eq!(n.hotspot_ssid(), "TapKVM-ABCD");

    // Hotspot mode (its start is an event): phones on it are counted; not connected: no SSID or signal.
    n.st.lock().await.mode = Mode::Hotspot;
    n.event("warn", "setup hotspot started".into()).await;
    s.set(DEV, Ok(DEV_DOWN));
    s.set(STATIONS, Ok("Station aa:bb:cc:dd:ee:01 (on wlan0)\n\tinactive time: 10 ms\nStation aa:bb:cc:dd:ee:02 (on wlan0)\n"));
    let st = with(&s, n.status()).await;
    assert_eq!(st["mode"], "hotspot");
    assert_eq!(st["hotspot_clients"], 2);
    assert!(st["ssid"].is_null() && st["signal"].is_null());
    assert_eq!(st["connected"], false);
    // Without `iw` nobody can tell: assume someone is there (never cut a user off mid-setup).
    s.set(STATIONS, Err("iw: command not found"));
    assert_eq!(with(&s, n.status()).await["hotspot_clients"], 1);
    // nmcli not answering at all: nothing connected, nothing saved.
    let quiet = Script::new(&[]);
    n.event("info", "something changed".into()).await;
    let st = with(&quiet, n.status()).await;
    assert_eq!((st["connected"].as_bool(), st["saved"].clone()), (Some(false), json!([])));
    assert!(st["ip"].is_null());
}

/// The server asks every 5 s, day and night: NetworkManager is asked again
/// only after an event (every change of network is one) or 30 s.
#[tokio::test]
async fn repeated_status_requests_do_not_run_nmcli_again() {
    let (n, _d) = setup("status-poll", true);
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    s.set("nmcli -t -f ACTIVE,SSID,SIGNAL", Ok("yes:Home:67\n"));
    s.set("nmcli -g IP4.ADDRESS device show wlan0", Ok("192.168.1.50/24\n"));
    s.set(PROFILES, Ok("u-1:Home:802-11-wireless\n"));
    let first = with(&s, n.status()).await;
    let runs = s.count("nmcli");
    assert_eq!(with(&s, n.status()).await, first);
    assert_eq!(s.count("nmcli"), runs, "{:?}", s.calls());
    // Without an event it is read again after 30 s.
    n.st.lock().await.seen.as_mut().unwrap().at = ago(31);
    with(&s, n.status()).await;
    assert_eq!(s.count("nmcli"), 2 * runs);
    let runs = 2 * runs;
    // What does not come from nmcli is live.
    n.st.lock().await.connecting = Some("Cafe".into());
    assert_eq!(with(&s, n.status()).await["connecting"], "Cafe");
    assert_eq!(s.count("nmcli"), runs);
    // A forgotten network is gone from the next answer.
    s.set(SAVED, Ok(""));
    assert!(with(&s, n.clone().serve(NetdRequest::Forget { ssid: "Home".into() })).await.ok);
    assert_eq!(with(&s, n.status()).await["saved"], json!([]));
}

// ------------------------------------------------------------------ scan

#[tokio::test]
async fn a_scan_lists_each_network_once_strongest_first() {
    let (n, _d) = setup("scan", true);
    let s = base();
    let r = with(&s, n.clone().serve(NetdRequest::Scan)).await;
    assert!(r.ok, "{:?}", r.error);
    let nets: Vec<WifiNetwork> = serde_json::from_value(r.data["networks"].clone()).unwrap();
    let seen: Vec<(&str, u8, &str, bool)> = nets.iter().map(|n| (n.ssid.as_str(), n.signal, n.security.as_str(), n.saved)).collect();
    assert_eq!(seen, [("Home", 82, "WPA2", true), ("Office:5G", 55, "WPA3", false), ("Cafe", 40, "open", false)]);
    assert_eq!(n.st.lock().await.networks.len(), 3, "kept for the next join");
    assert_eq!(s.count("nmcli connection down"), 0, "client mode: the hotspot isn't touched");

    s.set(SCAN, Err("Wi-Fi is disabled"));
    let r = with(&s, n.clone().serve(NetdRequest::Scan)).await;
    assert!(!r.ok && r.error.unwrap().contains("Wi-Fi is disabled"));
}

/// One radio can't scan while it is an access point: the hotspot goes down
/// for the scan and comes back after it.
#[tokio::test]
async fn a_scan_in_hotspot_mode_takes_the_hotspot_down_and_back_up() {
    let (n, _d) = setup("scan-hs", true);
    n.st.lock().await.mode = Mode::Hotspot;
    let s = base();
    let r = with(&s, n.clone().serve(NetdRequest::Scan)).await;
    assert!(r.ok, "{:?}", r.error);
    let calls = s.calls();
    let down = calls.iter().position(|c| c == "nmcli connection down id tapkvm-hotspot").expect("taken down");
    let up = calls.iter().position(|c| c.starts_with(HOTSPOT_UP)).expect("brought back");
    assert!(down < up, "{calls:?}");
    assert!(said(&n, "started (rescan finished)").await);

    s.set(HOTSPOT_UP, Err("no AP mode"));
    let r = with(&s, n.clone().serve(NetdRequest::Scan)).await;
    assert_eq!(r.error.as_deref(), Some("hotspot restart failed: no AP mode"));
}

// ------------------------------------------------------------------ hotspot

#[tokio::test]
async fn the_hotspot_password_goes_in_a_private_file_never_on_a_command_line() {
    let (n, d) = setup("hs-file", true);
    let s = base();
    with(&s, n.hotspot_up("test")).await.unwrap();
    // None was stored: a random one is made and kept (0600), never a built-in default.
    let psk = std::fs::read_to_string(d.join("hotspot.psk")).unwrap().trim().to_string();
    assert!((8..=63).contains(&psk.len()), "{psk}");
    assert_eq!(mode_of(&d.join("hotspot.psk")), 0o600);
    let profiles = files_in(&d.join("nm"));
    assert_eq!(profiles.len(), 1);
    assert_eq!(mode_of(&profiles[0]), 0o600);
    let text = std::fs::read_to_string(&profiles[0]).unwrap();
    assert!(text.contains("mode=ap\n") && text.contains(&format!("psk={}\n", keyfile_escape(&psk))), "{text}");
    let calls = s.calls();
    assert!(calls.iter().all(|c| !c.contains(&psk)), "password on a command line: {calls:?}");
    assert!(calls.contains(&format!("nmcli connection load {}", profiles[0].display())), "{calls:?}");
    let old = calls.iter().position(|c| c == "nmcli connection delete id tapkvm-hotspot").unwrap();
    let up = calls.iter().position(|c| c.starts_with(HOTSPOT_UP) && c.ends_with("ifname wlan0")).unwrap();
    assert!(old < up, "an old hotspot profile goes first: {calls:?}");
    {
        let st = n.st.lock().await;
        assert_eq!(st.mode, Mode::Hotspot);
        assert!(st.hotspot_since.is_some() && st.last_retry.is_some());
        assert_eq!(st.networks.len(), 3, "a scan is cached before the radio becomes an access point");
    }
    let e = last_event(&n).await;
    assert_eq!(e["level"], "warn");
    assert!(e["message"].as_str().unwrap().contains("setup hotspot 'TapKVM-") && e["message"].as_str().unwrap().contains("(test)"), "{e}");

    // The stored password is used again, not replaced.
    with(&s, n.hotspot_up("again")).await.unwrap();
    assert_eq!(std::fs::read_to_string(d.join("hotspot.psk")).unwrap().trim(), psk);
}

#[tokio::test]
async fn a_hotspot_that_does_not_come_up_leaves_no_profile_behind() {
    let (n, d) = setup("hs-fail", true);
    let s = base();
    s.set(HOTSPOT_UP, Err("802.1X supplicant took too long"));
    let e = with(&s, n.hotspot_up("test")).await.unwrap_err().to_string();
    assert!(e.contains("supplicant"), "{e}");
    assert!(files_in(&d.join("nm")).is_empty(), "the profile file is removed");
    assert_eq!(s.count("nmcli connection delete uuid"), 1);
    assert_ne!(n.st.lock().await.mode, Mode::Hotspot);
}

/// NetworkManager refusing the file must not leave a headless device without
/// its setup hotspot: nmcli's own command is used, and the event says so.
#[tokio::test]
async fn without_the_profile_file_the_hotspot_starts_the_old_way() {
    let (n, d) = setup("hs-old", true);
    std::fs::write(d.join("hotspot.psk"), "a stored password\n").unwrap();
    let s = base();
    s.set("nmcli connection load", Err("keyfile plugin not loaded"));
    s.set("nmcli device wifi hotspot", Ok(""));
    s.set("nmcli connection modify tapkvm-hotspot connection.autoconnect no", Ok(""));
    with(&s, n.hotspot_up("test")).await.unwrap();
    assert!(said(&n, "did not take the hotspot profile as a file (keyfile plugin not loaded)").await);
    assert!(files_in(&d.join("nm")).is_empty(), "the file NetworkManager didn't take is removed");
    assert_eq!(s.count("nmcli device wifi hotspot ifname wlan0 con-name tapkvm-hotspot ssid "), 1);
    assert_eq!(s.count("nmcli connection modify tapkvm-hotspot connection.autoconnect no"), 1, "never started by itself");
    assert_eq!(n.st.lock().await.mode, Mode::Hotspot);

    s.set("nmcli device wifi hotspot", Err("no suitable device"));
    let e = with(&s, n.hotspot_up("test")).await.unwrap_err().to_string();
    assert_eq!(e, "no suitable device");
}

#[test]
fn an_unusable_stored_password_is_replaced_and_an_unwritable_one_still_works() {
    let (n, d) = raw("hs-psk", true);
    std::fs::write(d.join("hotspot.psk"), "short\n").unwrap();
    let p = n.hotspot_password();
    assert!(p.len() >= 8 && p != "short");
    assert_eq!(std::fs::read_to_string(d.join("hotspot.psk")).unwrap().trim(), p);
    // The folder is missing: this start gets a random one all the same.
    let mut cfg = Config::default();
    cfg.network.hotspot_password_file = d.join("no/such/dir/hotspot.psk").to_string_lossy().into_owned();
    let p = Netd::new(cfg).hotspot_password();
    assert!((8..=63).contains(&p.len()));
    assert!(!d.join("no").exists());
}

#[tokio::test]
async fn a_hotspot_this_adapter_cannot_run_is_refused_with_the_reason() {
    let (n, _d) = raw("hs-none", false);
    n.st.lock().await.cap =
        Some((Instant::now(), crate::wifi_cap::judge("wlan0", true, Some("Supported interface modes:\n\t * managed\n"))));
    let n = Arc::new(n);
    let s = base();
    let e = with(&s, n.hotspot_up("x")).await.unwrap_err().to_string();
    assert!(e.starts_with(NO_HOTSPOT), "{e}");
    let r = with(&s, n.clone().serve(NetdRequest::StartHotspot)).await;
    let why = r.error.unwrap();
    assert!(why.starts_with("the Wi-Fi adapter (wlan0) cannot act as an access point"), "the prefix is dropped: {why}");
    assert!(s.calls().is_empty(), "nothing was tried: {:?}", s.calls());
    // Real failures are errors every time.
    n.hotspot_failed("start", anyhow::anyhow!("boom")).await;
    n.hotspot_failed("start", anyhow::anyhow!("boom")).await;
    let ev = events(&n).await;
    assert_eq!(ev.iter().filter(|e| e["message"] == "could not start hotspot: boom" && e["level"] == "error").count(), 2);
}

#[tokio::test]
async fn the_wifi_adapter_is_probed_once_and_then_remembered() {
    // A radio named in sysfs is asked directly.
    let (n, d) = setup("cap-phy", false);
    std::fs::create_dir_all(d.join("net/wlan0/phy80211")).unwrap();
    std::fs::write(d.join("net/wlan0/phy80211/name"), "phy0\n").unwrap();
    let s = Script::new(&[("iw phy phy0 info", Ok("Wiphy phy0\n\tSupported interface modes:\n\t\t * managed\n\t\t * AP\n\tBand 1:\n"))]);
    let c = with(&s, n.wifi_cap()).await;
    assert!(c.present && c.hotspot_ok() && c.ap_mode == Some(true), "{c:?}");
    with(&s, n.wifi_cap()).await;
    assert_eq!(s.calls(), ["iw phy phy0 info"], "cached");

    // Only `wireless` in sysfs: `iw list`; without `iw` the hotspot is still tried.
    let (n, d) = setup("cap-list", false);
    std::fs::create_dir_all(d.join("net/wlan0/wireless")).unwrap();
    let s = Script::new(&[("iw list", Err("iw: command not found"))]);
    let c = with(&s, n.wifi_cap()).await;
    assert!(c.present && c.ap_mode.is_none() && c.hotspot_ok(), "{c:?}");
    assert_eq!(s.calls(), ["iw list"]);

    // No such interface: nothing is run.
    let (n, _d) = setup("cap-none", false);
    let s = Script::new(&[]);
    let c = with(&s, n.wifi_cap()).await;
    assert!(!c.present && !c.hotspot_ok());
    assert!(s.calls().is_empty());
}

#[tokio::test]
async fn hotspot_settings_are_stored_privately_and_a_running_hotspot_takes_them() {
    let (n, d) = setup("hs-set", true);
    let s = base();
    let r = with(
        &s,
        n.clone().serve(NetdRequest::SetHotspot { password: Some("new secret 1".into()), ssid: Some("Lab".into()), reset_ssid: false }),
    )
    .await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(std::fs::read_to_string(d.join("hotspot.psk")).unwrap(), "new secret 1\n");
    assert_eq!(std::fs::read_to_string(d.join("hotspot.ssid")).unwrap(), "Lab\n");
    assert_eq!((mode_of(&d.join("hotspot.psk")), mode_of(&d.join("hotspot.ssid"))), (0o600, 0o600));
    assert!(s.calls().is_empty(), "client mode: nothing restarts");
    assert_eq!(last_event(&n).await["message"], "hotspot settings changed");

    n.st.lock().await.mode = Mode::Hotspot;
    let r = with(&s, n.clone().serve(NetdRequest::SetHotspot { password: None, ssid: Some("Lab 2".into()), reset_ssid: false })).await;
    assert!(r.ok);
    let p = files_in(&d.join("nm"));
    assert_eq!(p.len(), 1);
    let text = std::fs::read_to_string(&p[0]).unwrap();
    assert!(text.contains(&format!("ssid={}\n", keyfile_ssid("Lab 2"))) && text.contains("psk=new\\ssecret\\s1\n"), "{text}");

    // P-C10: back to the default name; the saved one is gone.
    n.st.lock().await.mode = Mode::Client;
    let r = with(&s, n.clone().serve(NetdRequest::SetHotspot { password: None, ssid: None, reset_ssid: true })).await;
    assert!(r.ok, "{:?}", r.error);
    assert!(!d.join("hotspot.ssid").exists(), "the saved name is removed");
    assert!(n.hotspot_ssid().starts_with(&n.cfg.network.hotspot_ssid_prefix), "{}", n.hotspot_ssid());
    let r = with(&s, n.clone().serve(NetdRequest::SetHotspot { password: None, ssid: None, reset_ssid: true })).await;
    assert!(r.ok, "nothing saved: still fine");
    n.st.lock().await.mode = Mode::Hotspot;

    s.set(HOTSPOT_UP, Err("busy"));
    let r = with(&s, n.clone().serve(NetdRequest::SetHotspot { password: None, ssid: None, reset_ssid: false })).await;
    assert_eq!(r.error.as_deref(), Some("busy"));

    // A place that can't be written: refused, with the reason.
    let (mut n2, d2) = raw("hs-set-ro", true);
    n2.host.ssid_file = d2.join("missing/hotspot.ssid");
    let r = Arc::new(n2).serve(NetdRequest::SetHotspot { password: None, ssid: Some("X".into()), reset_ssid: false }).await;
    assert!(!r.ok && !d2.join("missing").exists());
    let mut cfg = Config::default();
    cfg.network.hotspot_password_file = d2.join("missing/psk").to_string_lossy().into_owned();
    let r =
        Arc::new(Netd::new(cfg)).serve(NetdRequest::SetHotspot { password: Some("12345678".into()), ssid: None, reset_ssid: false }).await;
    assert!(!r.ok);
}

#[tokio::test]
async fn stopping_the_hotspot_joins_a_saved_network_or_brings_it_back() {
    let (n, _d) = setup("hs-stop", true);
    n.st.lock().await.mode = Mode::Hotspot;
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    let r = with(&s, n.clone().serve(NetdRequest::StopHotspot)).await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(n.st.lock().await.mode, Mode::Client);
    assert_eq!(last_event(&n).await["message"], "Wi-Fi connected to 'Home'");
    assert_eq!(s.count("nmcli connection down id tapkvm-hotspot"), 1);

    n.st.lock().await.mode = Mode::Hotspot;
    s.set(DEV, Ok(DEV_DOWN));
    s.clear();
    let r = with(&s, n.clone().serve(NetdRequest::StopHotspot)).await;
    assert_eq!(r.error.as_deref(), Some("no saved network is reachable, so the hotspot started again"));
    assert_eq!(s.count(HOTSPOT_UP), 1);
    assert_eq!(n.st.lock().await.mode, Mode::Hotspot);
}

// ------------------------------------------------------------------ joining a network

#[tokio::test]
async fn joining_an_open_network_leaves_hotspot_mode() {
    let (n, _d) = setup("join-open2", true);
    n.st.lock().await.mode = Mode::Hotspot;
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    s.set("nmcli -w 45 device wifi connect Cafe ifname wlan0", Ok(""));
    with(&s, n.clone().connect("Cafe".into(), Some(String::new()), false)).await;
    let st = n.st.lock().await;
    assert_eq!((st.mode, st.connecting.clone(), st.last_error.clone()), (Mode::Client, None, None));
    assert!(st.offline_since.is_none());
    drop(st);
    assert_eq!(last_event(&n).await["message"], "Wi-Fi connected to 'Cafe'");
    let calls = s.calls();
    assert_eq!(calls.first().map(String::as_str), Some("nmcli connection down id tapkvm-hotspot"), "{calls:?}");
    assert!(calls.iter().all(|c| !c.contains(" password ")), "an empty password is no password");
}

/// D81: a password is handed over in a root-only keyfile; once the join
/// works, older profiles of that name go (never one of another type).
#[tokio::test]
async fn joining_with_a_password_uses_a_keyfile_and_replaces_older_profiles() {
    let (n, d) = setup("join-psk", true);
    n.st.lock().await.networks = vec![WifiNetwork { ssid: "Home".into(), signal: 80, security: "WPA2".into(), saved: true }];
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    s.set(JOIN_UP, Ok(""));
    s.set(PROFILES, Ok("old-1:Home:802-11-wireless\nw-1:Home:802-3-ethernet\n"));
    with(&s, n.clone().connect("Home".into(), Some("correct horse".into()), false)).await;
    let calls = s.calls();
    assert!(calls.iter().all(|c| !c.contains("correct horse")), "{calls:?}");
    let p = files_in(&d.join("nm"));
    assert_eq!(p.len(), 1);
    let text = std::fs::read_to_string(&p[0]).unwrap();
    assert!(text.contains("key-mgmt=wpa-psk\npsk=correct\\shorse\n") && text.contains("interface-name=wlan0\n"), "{text}");
    assert!(calls.contains(&"nmcli connection delete uuid old-1".to_string()), "{calls:?}");
    assert!(!calls.iter().any(|c| c.contains("w-1")), "the wired profile stays");
    assert_eq!(n.st.lock().await.last_error, None);
    assert_eq!(n.st.lock().await.mode, Mode::Client);
}

/// P-C18: a hidden network is joined by name: nmcli is told `hidden yes`
/// for an open one, and the keyfile says `hidden=true` for one with a password.
#[tokio::test]
async fn hidden_networks_are_joined_by_name() {
    let (n, d) = setup("join-hidden", true);
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    s.set(JOIN_UP, Ok(""));
    s.set("nmcli -w 45 device wifi connect Attic ifname wlan0 hidden yes", Ok(""));
    with(&s, n.clone().connect("Attic".into(), None, true)).await;
    assert!(s.calls().contains(&"nmcli -w 45 device wifi connect Attic ifname wlan0 hidden yes".to_string()), "{:?}", s.calls());
    with(&s, n.clone().connect("Attic".into(), Some("long enough".into()), true)).await;
    let p = files_in(&d.join("nm"));
    assert_eq!(p.len(), 1);
    let text = std::fs::read_to_string(&p[0]).unwrap();
    assert!(text.contains(&format!("[wifi]\nmode=infrastructure\nssid={}\nhidden=true\n", keyfile_ssid("Attic"))), "{text}");
    assert_eq!(
        join_argv("Corp", "wlan0", Some("pw"), true),
        ["-w", "45", "device", "wifi", "connect", "Corp", "password", "pw", "ifname", "wlan0", "hidden", "yes"]
    );
    assert_eq!(join_argv("Cafe", "wlan0", None, false), ["-w", "45", "device", "wifi", "connect", "Cafe", "ifname", "wlan0"]);
    assert!(!wifi_keyfile("u", "Home", "wlan0", "secret12", "wpa-psk", false).contains("hidden"), "a visible network");
}

#[tokio::test]
async fn an_enterprise_network_is_joined_by_nmcli_itself_and_the_event_says_so() {
    let (n, d) = setup("join-ent", true);
    n.st.lock().await.networks = vec![WifiNetwork { ssid: "Corp".into(), signal: 60, security: "WPA2 802.1X".into(), saved: false }];
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    s.set("nmcli -w 45 device wifi connect Corp password longenough ifname wlan0", Ok(""));
    with(&s, n.clone().connect("Corp".into(), Some("longenough".into()), false)).await;
    assert!(said(&n, "Wi-Fi password handed to NetworkManager on the command line (this kind of network (WPA2 802.1X)").await);
    assert!(files_in(&d.join("nm")).is_empty());
    assert_eq!(n.st.lock().await.last_error, None);
}

/// A failed join removes only the profile it made, tries the saved networks
/// and falls back to the setup hotspot.
#[tokio::test]
async fn a_failed_join_cleans_up_and_falls_back_to_the_hotspot() {
    let (n, d) = setup("join-fail", true);
    n.st.lock().await.networks = vec![WifiNetwork { ssid: "Home".into(), signal: 80, security: "WPA3".into(), saved: true }];
    let s = base();
    s.set(JOIN_UP, Err("Secrets were required, but not provided"));
    with(&s, n.clone().connect("Home".into(), Some("wrong password".into()), false)).await;
    let calls = s.calls();
    let ours = calls.iter().find(|c| c.starts_with(JOIN_UP)).unwrap().split_whitespace().nth(6).unwrap().to_string();
    assert!(calls.contains(&format!("nmcli connection delete uuid {ours}")), "{calls:?}");
    assert!(!d.join("nm").join(format!("tapkvm-{ours}.nmconnection")).exists(), "the join's profile file is gone");
    assert_eq!(s.count("nmcli -w 40 device connect wlan0"), 1, "the saved networks were tried");
    let st = n.st.lock().await;
    assert_eq!(st.last_error.as_deref(), Some("could not join 'Home': Secrets were required, but not provided"));
    assert_eq!(st.mode, Mode::Hotspot, "nothing reachable: back to the setup hotspot");
    drop(st);
    assert!(said(&n, "could not join Wi-Fi 'Home'").await);
}

#[tokio::test]
async fn an_open_join_that_never_connects_forgets_that_network() {
    let (n, _d) = setup("join-none", true);
    let s = base();
    s.set("nmcli -w 45 device wifi connect Cafe ifname wlan0", Ok(""));
    // The join itself makes the profile.
    s.once(PROFILES, Ok("h-1:Home:802-11-wireless\n"));
    s.set(PROFILES, Ok("h-1:Home:802-11-wireless\nc-1:Cafe:802-11-wireless\n"));
    s.set(HOTSPOT_UP, Err("no AP"));
    with(&s, n.clone().connect("Cafe".into(), None, false)).await;
    assert!(s.calls().contains(&"nmcli connection delete uuid c-1".to_string()), "{:?}", s.calls());
    assert_eq!(n.st.lock().await.last_error.as_deref(), Some("could not join 'Cafe': not connected after joining"));
    assert!(said(&n, "could not restart hotspot: no AP").await);
    // Ethernet is up: no hotspot is started for a failed join.
    let (n, _d) = setup("join-eth", true);
    s.set(DEV, Ok("wlan0:wifi:disconnected:\neth0:ethernet:connected:Wired\n"));
    s.set("nmcli -g IP4.GATEWAY,IP6.GATEWAY device show eth0", Ok("10.0.0.1\n"));
    s.clear();
    with(&s, n.clone().connect("Cafe".into(), None, false)).await;
    assert_eq!(s.count("nmcli -w 40 device connect"), 0);
    assert_eq!(s.count(HOTSPOT_UP), 0);
}

/// A saved network joined again without a password (it is out of range now)
/// stays saved: only a profile that this join made is removed.
#[tokio::test]
async fn a_failed_join_keeps_a_network_that_was_saved_before() {
    let (n, _d) = setup("join-saved", true);
    let s = base();
    s.set("nmcli -w 45 device wifi connect Cafe ifname wlan0", Err("No network with SSID 'Cafe' found."));
    s.set(PROFILES, Ok("c-1:Cafe:802-11-wireless\n"));
    with(&s, n.clone().connect("Cafe".into(), None, false)).await;
    assert!(n.st.lock().await.last_error.is_some());
    assert_eq!(s.count("nmcli connection delete uuid c-1"), 0, "{:?}", s.calls());
    // A second profile that the join made goes, the older one stays.
    s.clear();
    s.once(PROFILES, Ok("c-1:Cafe:802-11-wireless\n"));
    s.set(PROFILES, Ok("c-1:Cafe:802-11-wireless\nc-2:Cafe:802-11-wireless\n"));
    with(&s, n.clone().connect("Cafe".into(), None, false)).await;
    assert_eq!((s.count("nmcli connection delete uuid c-1"), s.count("nmcli connection delete uuid c-2")), (0, 1), "{:?}", s.calls());
    // Nobody can tell which profiles are older: nothing is removed.
    s.clear();
    s.once(PROFILES, Err("timed out"));
    with(&s, n.clone().connect("Cafe".into(), None, false)).await;
    assert_eq!(s.count("nmcli connection delete uuid"), 0, "{:?}", s.calls());
}

#[tokio::test]
async fn a_join_request_answers_at_once_and_joins_in_the_background() {
    let (n, _d) = setup("join-bg", true);
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    s.set("nmcli -w 45 device wifi connect Cafe ifname wlan0", Ok(""));
    with(&s, async {
        let r = n.clone().serve(NetdRequest::Connect { ssid: "Cafe".into(), password: None, hidden: false }).await;
        assert!(r.ok && r.data["started"] == true);
        for _ in 0..200 {
            if said(&n, "Wi-Fi connected to 'Cafe'").await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(said(&n, "Wi-Fi connected to 'Cafe'").await, "the spawned join used the same scripted tools");
}

#[tokio::test]
async fn forgetting_a_network_is_logged_and_an_unknown_one_is_refused() {
    let (n, _d) = setup("forget", true);
    let s = base();
    s.set(PROFILES, Ok("u-1:Home:802-11-wireless\n"));
    let r = with(&s, n.clone().serve(NetdRequest::Forget { ssid: "Home".into() })).await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(last_event(&n).await["message"], "forgot Wi-Fi 'Home'");
    let r = with(&s, n.clone().serve(NetdRequest::Forget { ssid: "Nope".into() })).await;
    assert!(r.error.unwrap().contains("no saved Wi-Fi network called 'Nope'"));
}

// ------------------------------------------------------------------ watchdog

#[tokio::test]
async fn the_watchdog_climbs_the_ladder_then_starts_the_hotspot() {
    let (n, _d) = setup("wd-ladder", true);
    let s = base();
    // First look: the drop is noticed, nothing is done yet.
    with(&s, n.watchdog_tick()).await;
    assert!(n.st.lock().await.offline_since.is_some());
    assert_eq!(last_event(&n).await["message"], "Wi-Fi disconnected");
    assert_eq!(s.count("nmcli -w 20 device connect"), 0);
    // 30 s: ask NetworkManager to reconnect, once.
    n.st.lock().await.offline_since = Some(ago(31));
    with(&s, n.watchdog_tick()).await;
    with(&s, n.watchdog_tick()).await;
    assert_eq!(s.count("nmcli -w 20 device connect wlan0"), 1);
    assert_eq!(last_event(&n).await["audit"], "wifi.reconnect");
    // 60 s: restart the radio, once.
    n.st.lock().await.offline_since = Some(ago(61));
    with(&s, n.watchdog_tick()).await;
    with(&s, n.watchdog_tick()).await;
    assert_eq!((s.count("nmcli radio wifi off"), s.count("nmcli radio wifi on")), (1, 1));
    assert_eq!(s.count("iw dev wlan0 set power_save off"), 1);
    assert_eq!(last_event(&n).await["audit"], "wifi.radio_restart");
    // offline_timeout_s: the setup hotspot.
    n.st.lock().await.offline_since = Some(ago(n.cfg.network.offline_timeout_s + 1));
    with(&s, n.watchdog_tick()).await;
    assert_eq!(n.st.lock().await.mode, Mode::Hotspot);
    assert!(said(&n, "(no Wi-Fi for 12").await);
}

/// `setup-pi.sh --no-wifi`: without the network cable, the repair must not turn
/// the radio on again. A radio that is on is repaired as always.
#[tokio::test]
async fn the_watchdog_leaves_wifi_off_that_the_owner_turned_off() {
    use crate::netd_tools::host::script::{Script as HostScript, machine, put};
    let (fk, _, root) = machine("wd-no-wifi", HostScript::new());
    put(&root, "/etc/tapkvm/install.env", "USB_GADGET=1\nWIFI=0\n");
    put(&root, "/sys/class/rfkill/rfkill0/type", "wlan\n");
    put(&root, "/sys/class/rfkill/rfkill0/soft", "1\n");
    let (n, _d) = setup("wd-no-wifi", true);
    let s = base();
    n.st.lock().await.first_check = false;
    n.st.lock().await.offline_since = Some(ago(n.cfg.network.offline_timeout_s + 1));
    crate::netd_tools::host::with(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert!(n.st.lock().await.offline_since.is_none());
    assert_eq!((s.count("nmcli radio wifi on"), s.count("nmcli -w 20 device connect")), (0, 0));
    assert_eq!(n.st.lock().await.mode, Mode::Client, "no hotspot");
    put(&root, "/sys/class/rfkill/rfkill0/soft", "0\n");
    n.st.lock().await.offline_since = Some(ago(61));
    crate::netd_tools::host::with(fk.clone(), with(&s, n.watchdog_tick())).await;
    // On, although the choice was "off": it still repairs the connection. It does not switch
    // the radio off for that, because a block that stays would look like the owner's.
    assert_eq!(s.count("nmcli radio wifi off"), 0);
    n.st.lock().await.offline_since = Some(ago(31));
    crate::netd_tools::host::with(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert_eq!(s.count("nmcli -w 20 device connect"), 1);
    n.st.lock().await.offline_since = Some(ago(n.cfg.network.offline_timeout_s + 1));
    crate::netd_tools::host::with(fk, with(&s, n.watchdog_tick())).await;
    assert_eq!(n.st.lock().await.mode, Mode::Hotspot);
}

/// A box whose Wi-Fi is off, or only for the hotspot (D220). `cable`: with a network.
fn radio_box(tag: &str, choice: &str, cable: bool) -> (Arc<Netd>, Arc<Script>, crate::netd_tools::host::Fake, PathBuf) {
    use crate::netd_tools::host::script::{Script as HostScript, machine, put};
    let (fk, _, root) = machine(tag, HostScript::new());
    put(&root, "/etc/tapkvm/install.env", &format!("SERIAL_ADAPTER=1\nWIFI={choice}\n"));
    for (n, kind) in ["wlan", "bluetooth"].iter().enumerate() {
        put(&root, &format!("/sys/class/rfkill/rfkill{n}/type"), &format!("{kind}\n"));
        put(&root, &format!("/sys/class/rfkill/rfkill{n}/soft"), "0\n");
    }
    let (n, _d) = setup(tag, true);
    let s = base();
    if cable {
        s.set(DEV, Ok("wlan0:wifi:unavailable:\neth0:ethernet:connected:Wired\n"));
        s.set("nmcli -g IP4.GATEWAY,IP6.GATEWAY device show eth0", Ok("10.0.0.1\n"));
    }
    (n, s, fk, root)
}

/// Only for the hotspot: with the cable the radio is off, and without a network
/// the hotspot starts. After the return of the cable it ends when nobody uses it.
#[tokio::test]
async fn wifi_only_for_the_hotspot_turns_the_radio_on_and_off() {
    use crate::netd_tools::host::with as on;
    let (n, s, fk, _root) = radio_box("radio-hotspot", "hotspot", true);
    on(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert_eq!((s.count("nmcli radio wifi off"), s.count("nmcli radio wifi on")), (1, 0));
    // The cable goes: a warning, then the hotspot. No search for a Wi-Fi network.
    s.set(DEV, Ok(DEV_DOWN));
    on(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert!(said(&n, "the setup hotspot starts in").await);
    n.st.lock().await.offline_since = Some(ago(61));
    on(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert_eq!((n.st.lock().await.mode, s.count("nmcli -w 20 device connect")), (Mode::Client, 0));
    n.st.lock().await.offline_since = Some(ago(n.cfg.network.offline_timeout_s + 1));
    on(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert_eq!((n.st.lock().await.mode, s.count("rfkill unblock wifi"), s.count("nmcli radio wifi on")), (Mode::Hotspot, 1, 1));
    // The cable is back, but the hotspot has just started: it stays.
    s.set(DEV, Ok("wlan0:wifi:connected:tapkvm-hotspot\neth0:ethernet:connected:Wired\n"));
    on(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert_eq!(n.st.lock().await.mode, Mode::Hotspot);
    // A phone uses it: it stays. The phone goes: it ends, and the radio is off.
    n.st.lock().await.hotspot_since = Some(ago(601));
    s.set(STATIONS, Ok("Station 02:00:00:00:00:01 (on wlan0)\n"));
    on(fk.clone(), with(&s, n.watchdog_tick())).await;
    assert_eq!(n.st.lock().await.mode, Mode::Hotspot);
    s.set(STATIONS, Ok(""));
    on(fk, with(&s, n.watchdog_tick())).await;
    assert_eq!((n.st.lock().await.mode, s.count("nmcli radio wifi off")), (Mode::Client, 2));
    assert_eq!(s.count("nmcli -w 40 device connect"), 0, "it joins no saved network");
}

/// The administrator starts and stops the hotspot, also on a box with Wi-Fi off.
#[tokio::test]
async fn the_hotspot_by_hand_works_with_wifi_off() {
    use crate::netd_tools::host::with as on;
    let (n, s, fk, _root) = radio_box("radio-by-hand", "0", true);
    let r = on(fk.clone(), with(&s, n.clone().serve(NetdRequest::StartHotspot))).await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!((n.st.lock().await.mode, s.count("nmcli radio wifi on")), (Mode::Hotspot, 1));
    let r = on(fk, with(&s, n.clone().serve(NetdRequest::StopHotspot))).await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!((n.st.lock().await.mode, s.count("nmcli radio wifi off")), (Mode::Client, 1));
}

#[tokio::test]
async fn the_radio_choice_is_kept_and_never_cuts_the_box_off() {
    use crate::netd_compliance::WifiChoice::*;
    use crate::netd_tools::host::with as on;
    let env = |root: &Path| std::fs::read_to_string(root.join("etc/tapkvm/install.env")).unwrap();
    let set = |w, b| NetdRequest::SetRadio { wifi: w, bluetooth: b };
    // No cable: Wi-Fi is the only network, so it stays on.
    let (n, s, fk, root) = radio_box("radio-no-cable", "1", false);
    let r = on(fk, with(&s, n.clone().serve(set(Some(Hotspot), None)))).await;
    assert!(r.error.unwrap().contains("connect a network cable first"));
    assert_eq!((env(&root).as_str(), s.count("nmcli radio wifi off")), ("SERIAL_ADAPTER=1\nWIFI=1\n", 0));

    let (n, s, fk, root) = radio_box("radio-keep", "1", true);
    for (choice, saved, unit) in [(Hotspot, "hotspot", "disable"), (Off, "0", "disable"), (On, "1", "enable")] {
        s.clear();
        let r = on(fk.clone(), with(&s, n.clone().serve(set(Some(choice), None)))).await;
        assert!(r.ok, "{choice:?}: {:?}", r.error);
        assert_eq!(env(&root), format!("SERIAL_ADAPTER=1\nWIFI={saved}\n"));
        assert_eq!(s.count(&format!("systemctl {unit} tapkvm-rfkill-unblock.service")), 1, "{:?}", s.calls());
        assert_eq!(s.count("nmcli radio wifi on") == 1, choice == On);
        assert_eq!(s.count("nmcli radio wifi off") == 1, choice != On);
    }
    // Bluetooth: the state is read again, so a switch that does nothing is an error.
    s.set("rfkill block bluetooth", Ok(""));
    let r = on(fk.clone(), with(&s, n.clone().serve(set(None, Some(false))))).await;
    assert!(r.error.unwrap().contains("did not change"));
    std::fs::write(root.join("sys/class/rfkill/rfkill1/soft"), "1\n").unwrap();
    assert!(on(fk.clone(), with(&s, n.clone().serve(set(None, Some(false))))).await.ok);
    assert_eq!(s.count("rfkill block bluetooth"), 2);
    let st = on(fk.clone(), with(&s, n.status())).await;
    assert_eq!((st["bluetooth"].clone(), st["wifi_choice"].clone()), (json!(false), json!("on")));
    std::fs::remove_dir_all(root.join("sys/class/rfkill/rfkill1")).unwrap();
    assert!(on(fk, with(&s, n.clone().serve(set(None, Some(true))))).await.error.unwrap().contains("no Bluetooth"));
}

/// Without a Bluetooth radio, the status and the error give the one reason that applies.
#[tokio::test]
async fn a_missing_bluetooth_has_its_real_reason() {
    use crate::netd_tools::host::{script::put, with as on};
    let (n, s, fk, root) = radio_box("radio-bt-reason", "1", true);
    let why = async || on(fk.clone(), with(&s, n.status())).await["bluetooth_unavailable"].clone();
    assert_eq!(why().await, json!(null), "there is a radio");
    std::fs::remove_dir_all(root.join("sys/class/rfkill/rfkill1")).unwrap();
    assert_eq!(why().await, json!("this device has no Bluetooth"));
    // The line of --serial-adapter. A comment and a filter for another model do not count.
    for text in ["#dtoverlay=disable-bt\n", "[pi4]\ndtoverlay=disable-bt\n"] {
        put(&root, "/boot/firmware/config.txt", text);
        assert_eq!(why().await, json!("this device has no Bluetooth"), "{text}");
    }
    put(&root, "/boot/firmware/config.txt", "[pi4]\nx=1\n[all]\ndtoverlay=disable-bt\r\n");
    assert_eq!(why().await, json!("the serial port of Bluetooth is in use for the keyboard and mouse adapter"));
    let r = on(fk.clone(), with(&s, n.clone().serve(NetdRequest::SetRadio { wifi: None, bluetooth: Some(true) }))).await;
    assert!(r.error.unwrap().contains("in use for the keyboard and mouse adapter"));
    put(&root, "/etc/tapkvm/install.env", "SERIAL_ADAPTER=0\n");
    assert_eq!(why().await, json!("config.txt turns Bluetooth off (dtoverlay=disable-bt)"));
}

/// A network that cannot be joined: Wi-Fi stays on if the owner chose "On".
/// With "only for the hotspot", the radio goes off again.
#[tokio::test]
async fn a_failed_join_turns_wifi_off_only_if_the_owner_does_not_use_it() {
    for (choice, off) in [("1", 0), ("hotspot", 1)] {
        let (n, s, fk, _root) = radio_box(&format!("radio-join-fails-{choice}"), choice, true);
        s.set("nmcli -w 45 device wifi connect Cafe ifname wlan0", Err("wrong password"));
        crate::netd_tools::host::with(fk, with(&s, n.clone().connect("Cafe".into(), None, false))).await;
        assert!(said(&n, "could not join Wi-Fi 'Cafe'").await);
        assert_eq!(s.count("nmcli radio wifi off"), off, "WIFI={choice}: {:?}", s.calls());
    }
}

/// Joining a network from the hotspot: Wi-Fi is then on, also after a restart.
#[tokio::test]
async fn joining_a_network_turns_wifi_on_for_good() {
    let (n, s, fk, root) = radio_box("radio-join", "hotspot", false);
    s.set("nmcli -w 45 device wifi connect Cafe ifname wlan0", Ok(""));
    s.set(DEV, Ok(DEV_UP));
    crate::netd_tools::host::with(fk, with(&s, n.clone().connect("Cafe".into(), None, false))).await;
    assert_eq!(std::fs::read_to_string(root.join("etc/tapkvm/install.env")).unwrap(), "SERIAL_ADAPTER=1\nWIFI=1\n");
    assert_eq!((s.count("nmcli radio wifi on"), s.count("nmcli radio wifi off")), (1, 0));
}

#[tokio::test]
async fn the_watchdog_notices_a_return_ethernet_and_a_device_with_no_networks() {
    // Back online after a drop.
    let (n, _d) = setup("wd-back", true);
    let s = base();
    s.set(DEV, Ok(DEV_UP));
    n.st.lock().await.offline_since = Some(ago(40));
    n.st.lock().await.first_check = false;
    with(&s, n.watchdog_tick()).await;
    assert!(n.st.lock().await.offline_since.is_none());
    assert_eq!(last_event(&n).await["message"], "Wi-Fi connected to 'Home'");
    let before = events(&n).await.len();
    with(&s, n.watchdog_tick()).await;
    assert_eq!(events(&n).await.len(), before, "connected all along: nothing to say");

    // Ethernet with a gateway counts as online.
    s.set(DEV, Ok("wlan0:wifi:disconnected:\neth0:ethernet:connected:Wired\n"));
    s.set("nmcli -g IP4.GATEWAY,IP6.GATEWAY device show eth0", Ok("10.0.0.1\n"));
    n.st.lock().await.offline_since = Some(ago(500));
    with(&s, n.watchdog_tick()).await;
    assert!(n.st.lock().await.offline_since.is_none());
    assert_ne!(n.st.lock().await.mode, Mode::Hotspot);

    // A new device without saved networks: the hotspot at once.
    let (n, _d) = setup("wd-new", true);
    s.set(DEV, Ok(DEV_DOWN));
    s.set(SAVED, Ok("Wired connection 1:802-3-ethernet\n"));
    with(&s, n.watchdog_tick()).await;
    assert_eq!(n.st.lock().await.mode, Mode::Hotspot);
    assert!(said(&n, "(no saved Wi-Fi networks)").await);

    // ... unless it can't have one: said once, as a note.
    let (n, _d) = raw("wd-nohs", false);
    let n = Arc::new(n);
    with(&s, n.watchdog_tick()).await;
    assert!(said(&n, "setup hotspot not available").await);

    // A Wi-Fi operation in progress: the watchdog waits its turn.
    let (n, _d) = setup("wd-busy", true);
    s.clear();
    let held = n.op.lock().await;
    with(&s, n.watchdog_tick()).await;
    assert!(s.calls().is_empty());
    drop(held);
}

#[tokio::test]
async fn in_hotspot_mode_the_watchdog_retries_saved_networks_when_nobody_is_on_it() {
    let (n, _d) = setup("wd-hs", true);
    let s = base();
    {
        let mut st = n.st.lock().await;
        st.mode = Mode::Hotspot;
        st.first_check = false;
        st.last_retry = Some(Instant::now());
    }
    with(&s, n.watchdog_tick()).await;
    assert_eq!(s.calls(), [DEV], "not due yet");

    // Due, but a phone is on the hotspot: leave it.
    n.st.lock().await.last_retry = None;
    s.set(STATIONS, Ok("Station aa:bb:cc:dd:ee:ff (on wlan0)\n"));
    with(&s, n.watchdog_tick()).await;
    assert_eq!(s.count("nmcli connection down"), 0);
    // Due, nobody on it, saved networks unreachable: the hotspot comes back.
    n.st.lock().await.last_retry = None;
    s.set(STATIONS, Ok(""));
    with(&s, n.watchdog_tick()).await;
    assert_eq!(s.count("nmcli connection down id tapkvm-hotspot"), 1);
    assert_eq!(s.count(HOTSPOT_UP), 1);
    assert!(said(&n, "hotspot idle: retrying saved Wi-Fi networks").await);
    assert!(said(&n, "(saved networks still unreachable)").await);
    // ... and if it can't, that is an error.
    n.st.lock().await.last_retry = None;
    s.set(HOTSPOT_UP, Err("radio gone"));
    with(&s, n.watchdog_tick()).await;
    assert!(said(&n, "could not restart hotspot: radio gone").await);
    // A saved network is back: client mode.
    n.st.lock().await.last_retry = None;
    n.st.lock().await.mode = Mode::Hotspot;
    s.set(DEV, Ok(DEV_UP));
    // (the first device look of the tick still sees the hotspot)
    s.once(DEV, Ok(DEV_DOWN));
    with(&s, n.watchdog_tick()).await;
    assert_eq!(n.st.lock().await.mode, Mode::Client);
    // No saved networks at all: nothing to retry.
    n.st.lock().await.mode = Mode::Hotspot;
    n.st.lock().await.last_retry = None;
    s.set(SAVED, Ok(""));
    s.clear();
    with(&s, n.watchdog_tick()).await;
    assert_eq!(s.count("nmcli connection down"), 0);
}

// ------------------------------------------------------------------ self-repair (D61)

fn repair_script(chip_ok: bool) -> Arc<Script> {
    let s = base();
    s.set("iw dev wlan0 info", if chip_ok { Ok("Interface wlan0\n") } else { Err("No such device") });
    s.set("ip -4 route show default", Ok("default via 192.168.1.1 dev wlan0 proto dhcp\n"));
    s.set("ping -c 1 -W 3 -I wlan0 192.168.1.1", Ok("1 received"));
    s.set("modprobe", Ok(""));
    s.set("systemctl reboot", Ok(""));
    s
}

fn driver_link(d: &Path, module: &str) {
    std::fs::create_dir_all(d.join("net/wlan0/device/driver")).unwrap();
    std::fs::create_dir_all(d.join("mods").join(module)).unwrap();
    std::os::unix::fs::symlink(d.join("mods").join(module), d.join("net/wlan0/device/driver/module")).unwrap();
}

#[tokio::test]
async fn a_healthy_link_is_checked_every_30_s_and_nothing_else_happens() {
    let (n, _d) = setup("repair-ok", true);
    let s = repair_script(true);
    s.set(DEV, Ok(DEV_UP));
    with(&s, n.repair_tick()).await;
    assert!(s.calls().contains(&"ping -c 1 -W 3 -I wlan0 192.168.1.1".to_string()), "{:?}", s.calls());
    assert!(n.st.lock().await.repair.link_seen);
    assert!(events(&n).await.is_empty());
    s.clear();
    with(&s, n.repair_tick()).await;
    assert!(s.calls().is_empty(), "not due again yet");
    // No default route: nothing to ping.
    n.st.lock().await.repair.last_check = None;
    s.set("ip -4 route show default", Ok(""));
    s.clear();
    with(&s, n.repair_tick()).await;
    assert_eq!(s.count("ping"), 0);
}

#[tokio::test]
async fn a_silent_wifi_chip_gets_its_own_driver_reloaded() {
    let (n, d) = setup("repair-reload", true);
    wifi_worked_before(&d);
    driver_link(&d, "rtw88_8821cu");
    let s = repair_script(false);
    n.st.lock().await.repair.broken_since = Some(ago(40));
    with(&s, n.repair_tick()).await;
    let calls = s.calls();
    let rm = calls.iter().position(|c| c == "modprobe -r -- rtw88_8821cu").expect("removed");
    let add = calls.iter().position(|c| c == "modprobe -- rtw88_8821cu").expect("loaded again");
    assert!(rm < add && calls.last().unwrap() == "iw dev wlan0 set power_save off", "{calls:?}");
    let e = last_event(&n).await;
    assert_eq!(e["audit"], "wifi.driver_reload");
    assert!(e["message"].as_str().unwrap().contains("(chip silent, router n/a)"), "{e}");
    assert_eq!(s.count("ping"), 0, "not connected: no gateway check");

    // The reload itself fails: said as an error.
    let (n, d) = setup("repair-reload-fail", true);
    wifi_worked_before(&d);
    driver_link(&d, "brcmfmac");
    let s = repair_script(false);
    s.set("modprobe -- brcmfmac", Err("Module brcmfmac not found"));
    n.st.lock().await.repair.broken_since = Some(ago(40));
    with(&s, n.repair_tick()).await;
    assert!(said(&n, "Wi-Fi driver reload failed: Module brcmfmac not found").await);
}

#[tokio::test]
async fn without_a_known_driver_the_reload_is_skipped_or_uses_the_board_profile() {
    let (n, d) = setup("repair-nodrv", true);
    wifi_worked_before(&d);
    let s = repair_script(false);
    n.st.lock().await.repair.broken_since = Some(ago(40));
    with(&s, n.repair_tick()).await;
    let board = crate::board::current().wifi.driver.clone();
    if crate::modules::valid_name(&board) {
        assert_eq!(s.count(&format!("modprobe -- {board}")), 1, "the board profile names it");
    } else {
        assert!(said(&n, "Wi-Fi driver reload skipped").await);
        assert_eq!(s.count("modprobe"), 0, "never a guess");
    }
}

#[tokio::test]
async fn a_wifi_that_stays_broken_reboots_at_most_three_times_a_day() {
    let now = crate::db::unix_now();
    let (n, d) = setup("repair-reboot", true);
    wifi_worked_before(&d);
    std::fs::create_dir_all(d.join("repair")).unwrap();
    std::fs::write(d.join("repair/netd-reboots"), format!("{}\n{}\n", now - 200_000, now - 3600)).unwrap();
    let s = repair_script(false);
    {
        let mut st = n.st.lock().await;
        st.repair.broken_since = Some(ago(301));
        st.repair.reloaded = true;
    }
    with(&s, n.repair_tick()).await;
    let e = last_event(&n).await;
    assert_eq!(e["audit"], "system.auto_reboot");
    assert!(e["message"].as_str().unwrap().contains("(2 of 3 allowed per day)"), "{e}");
    assert_eq!(s.count("systemctl reboot"), 1);
    // D142: the system log (in RAM here) and the disks are saved before it.
    let calls = s.calls();
    let at = |p: &str| calls.iter().position(|c| c.starts_with(p)).unwrap_or_else(|| panic!("{p} not run: {calls:?}"));
    assert!(at("journalctl -b") < at("sync") && at("sync") < at("systemctl reboot"), "{calls:?}");
    let log = std::fs::read_to_string(d.join("repair/netd-reboots")).unwrap();
    let kept: Vec<i64> = log.lines().map(|l| l.parse().unwrap()).collect();
    assert_eq!(kept.len(), 2, "the day-old entry is dropped, this one added: {log}");
    assert_eq!(kept[0], now - 3600);
    assert!(kept[1] >= now);

    // Three in 24 h already: refused once, said, and no reboot.
    let (n, d) = setup("repair-refused", true);
    wifi_worked_before(&d);
    std::fs::create_dir_all(d.join("repair")).unwrap();
    std::fs::write(d.join("repair/netd-reboots"), format!("{}\n{}\n{}\n", now - 30, now - 60, now - 90)).unwrap();
    let s = repair_script(false);
    {
        let mut st = n.st.lock().await;
        st.repair.broken_since = Some(ago(301));
        st.repair.reloaded = true;
    }
    with(&s, n.repair_tick()).await;
    assert_eq!(last_event(&n).await["audit"], "system.auto_reboot_refused");
    assert_eq!(s.count("systemctl reboot"), 0);
}

/// The Wi-Fi of this box worked before (D242).
fn wifi_worked_before(d: &Path) {
    std::fs::create_dir_all(d.join("repair")).unwrap();
    std::fs::write(d.join("repair/netd-wifi-seen"), "").unwrap();
}

#[tokio::test]
async fn a_box_that_never_had_wifi_is_not_repaired_and_not_restarted() {
    let (n, d) = setup("repair-never", true);
    let s = repair_script(false);
    for broken in [40, 301, 90_000] {
        n.st.lock().await.repair = crate::netd_repair::Repair { broken_since: Some(ago(broken)), ..Default::default() };
        with(&s, n.repair_tick()).await;
    }
    assert_eq!(s.count("systemctl reboot") + s.count("modprobe"), 0, "{:?}", s.calls());
    assert!(events(&n).await.is_empty(), "nothing to say about a chip that is not there");
    assert!(!d.join("repair/netd-reboots").exists());
    // A chip that answers once is known from then on, also after a restart of the helper.
    n.st.lock().await.repair = Default::default();
    with(&repair_script(true), n.repair_tick()).await;
    assert!(d.join("repair/netd-wifi-seen").exists());
}

#[tokio::test]
async fn a_dead_wifi_chip_does_not_restart_a_box_with_another_network() {
    for (name, v4, v6) in [
        ("cable", "default via 192.0.2.1 dev eth0 proto dhcp metric 100\ndefault via 192.0.2.1 dev wlan0 metric 600\n", ""),
        ("cable6", "", "default via fe80::1 dev enp3s0 proto ra metric 100\n"),
    ] {
        let (n, d) = setup(&format!("repair-{name}"), true);
        wifi_worked_before(&d);
        let s = repair_script(false);
        s.set("ip -4 route show default", Ok(v4));
        s.set("ip -6 route show default", Ok(v6));
        for _ in 0..3 {
            n.st.lock().await.repair.broken_since = Some(ago(301));
            n.st.lock().await.repair.reloaded = true;
            n.st.lock().await.repair.last_check = None;
            with(&s, n.repair_tick()).await;
        }
        assert_eq!(s.count("systemctl reboot"), 0, "{name}");
        assert_eq!(events(&n).await.len(), 1, "{name}: said once");
        assert!(said(&n, "another network works").await, "{name}");
        // The cable is pulled out: now the restart is the last way back.
        s.set("ip -4 route show default", Ok("default via 192.0.2.1 dev eth0 metric 100 linkdown\n"));
        s.set("ip -6 route show default", Ok(""));
        n.st.lock().await.repair.last_check = None;
        with(&s, n.repair_tick()).await;
        assert_eq!(s.count("systemctl reboot"), 1, "{name}");
    }
}

#[tokio::test]
async fn a_cable_that_another_program_manages_counts_as_a_network() {
    let dev = "nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device";
    let s = Script::new(&[
        (dev, Ok("eth0:ethernet:connected (externally):eth0\nwlan0:wifi:disconnected:\n")),
        ("nmcli -g IP4.GATEWAY,IP6.GATEWAY device show eth0", Ok("192.0.2.1\n\n")),
    ]);
    assert!(with(&s, nm::device_state("wlan0")).await.ethernet_connected);
    // ifupdown or systemd-networkd: NetworkManager knows no address, the kernel knows the route.
    s.set(dev, Ok("eth0:ethernet:unmanaged:\nwlan0:wifi:disconnected:\n"));
    assert!(!with(&s, nm::device_state("wlan0")).await.ethernet_connected, "no route: no network");
    s.set("ip -4 route show default dev eth0", Ok("default via 192.0.2.1 proto static\n"));
    let got = with(&s, nm::device_state("wlan0")).await;
    assert!(got.ethernet_connected && got.ethernet_link && !got.wifi_connected);
    s.set("ip -4 route show default dev eth0", Ok("default via 192.0.2.1 proto static linkdown\n"));
    assert!(!with(&s, nm::device_state("wlan0")).await.ethernet_connected, "the cable is out");
}

// ------------------------------------------------------------------ the request table

#[tokio::test]
async fn the_firewall_plan_gets_the_ssh_port_and_the_hotspot_interface() {
    let (n, _d) = setup("plan", true);
    let s = Script::new(&[("sshd -T", Ok("port 2222\npasswordauthentication yes\npermitrootlogin no\n"))]);
    let p = with(&s, n.complete_plan(crate::firewall::Plan::default())).await;
    assert_eq!((p.ssh_port, p.hotspot_iface.as_str(), p.portal_port), (2222, "wlan0", n.cfg.server.http_port));
    // sshd not answering: its usual port stays open if it is installed, else none.
    let s = Script::new(&[]);
    let p = with(&s, n.complete_plan(crate::firewall::Plan::default())).await;
    assert_eq!(p.ssh_port, if Path::new("/usr/sbin/sshd").exists() { 22 } else { 0 });
    // Wi-Fi not managed here: no hotspot to open the firewall for.
    let mut cfg = Config::default();
    cfg.network.manage_wifi = false;
    let p = with(&s, Netd::new(cfg).complete_plan(crate::firewall::Plan::default())).await;
    assert!(p.hotspot_iface.is_empty() && p.portal_port == 0);
}

#[tokio::test]
async fn networkmanager_must_be_installed_and_running_to_manage_wifi() {
    let d = crate::testtmp::dir("nm-problem");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let nmcli = d.join("nmcli");
    let missing = d.join("missing").to_string_lossy().into_owned();
    let s = Script::new(&[("nmcli -t -f RUNNING general", Ok("running\n"))]);
    let e = with(&s, network_manager_problem_in(&[&missing], Duration::ZERO)).await;
    assert_eq!(e.as_deref(), Some("NetworkManager (nmcli) is not installed"));
    std::fs::write(&nmcli, "").unwrap();
    let p = nmcli.to_string_lossy().into_owned();
    assert_eq!(with(&s, network_manager_problem_in(&[&missing, &p], Duration::ZERO)).await, None);
    s.set("nmcli -t -f RUNNING general", Ok("asleep\n"));
    s.clear();
    let e = with(&s, network_manager_problem_in(&[&p], Duration::ZERO)).await.unwrap();
    assert!(e.contains("installed but not running"), "{e}");
    assert_eq!(s.count("nmcli"), 10, "asked for a while at boot");
}

#[tokio::test]
async fn reboot_and_restart_run_after_the_answer() {
    let (n, d) = setup("reboot", true);
    let s = Script::new(&[("systemctl", Ok("")), ("journalctl -b", Ok("Dec 14 boot line\n")), ("sync", Ok(""))]);
    with(&s, async {
        assert!(n.clone().serve(NetdRequest::Reboot).await.ok);
        assert!(n.clone().serve(NetdRequest::RestartServer).await.ok);
        for _ in 0..200 {
            if s.count("systemctl") == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert_eq!(s.count("systemctl reboot"), 1);
    assert_eq!(s.count("systemctl restart tapkvm-server"), 1);
    assert_eq!(last_event(&n).await["message"], "reboot requested by admin");
    // D142: before the reboot, this boot's system log (kept in RAM) is on the card, then the disks are synced.
    let calls = s.calls();
    let at = |p: &str| calls.iter().position(|c| c.starts_with(p)).unwrap_or_else(|| panic!("{p} not run: {calls:?}"));
    assert!(at("journalctl -b --no-pager") < at("sync") && at("sync") < at("systemctl reboot"), "{calls:?}");
    let saved: Vec<_> =
        std::fs::read_dir(d.join("data/system-log")).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert!(saved[0].starts_with("before-reboot-") && saved[0].ends_with(".log"), "{saved:?}");
    assert_eq!(std::fs::read_to_string(d.join("data/system-log").join(&saved[0])).unwrap(), "Dec 14 boot line\n");
}

/// D142: with the system log kept on the card, journald is told to write it
/// out instead of a copy being made; on a stop, only a system shutdown saves.
#[tokio::test]
async fn a_shutdown_saves_what_is_only_in_ram() {
    let (n, d) = setup("stop-save", true);
    let s = Script::new(&[("journalctl", Ok("line\n")), ("sync", Ok(""))]);
    // An ordinary service stop (restart, update): nothing to do.
    s.set("systemctl is-system-running", Ok("running\n"));
    with(&s, n.on_stop()).await;
    assert_eq!(s.calls(), vec!["systemctl is-system-running"]);
    // `reboot` over SSH: systemd is stopping everything (and says so with a
    // failing exit code): the log is saved, then synced.
    s.clear();
    s.set("systemctl is-system-running", Err("stopping"));
    with(&s, n.on_stop()).await;
    assert_eq!(s.calls(), vec!["systemctl is-system-running", "journalctl -b --no-pager -o short-iso -n 20000", "sync "]);
    assert!(
        std::fs::read_dir(d.join("data/system-log"))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("before-shutdown-"))
    );
    // The log kept on the card (TapKVM's storage setting): journald writes it out; no copy.
    std::fs::create_dir_all(d.join("journald")).unwrap();
    std::fs::write(d.join("journald/tapkvm.conf"), crate::storage::journal_dropin(true, 15, 32)).unwrap();
    assert!(!n.journal_in_ram());
    s.clear();
    with(&s, n.save_before_reboot("reboot")).await;
    assert_eq!(s.calls(), vec!["journalctl --sync", "sync "]);
    // No storage setting yet: journald's own rule (a /var/log/journal folder means on the card).
    std::fs::remove_file(d.join("journald/tapkvm.conf")).unwrap();
    assert!(n.journal_in_ram());
    std::fs::create_dir_all(d.join("var-log-journal")).unwrap();
    assert!(!n.journal_in_ram());
    std::fs::write(d.join("journald/tapkvm.conf"), crate::storage::journal_dropin(false, 15, 32)).unwrap();
    assert!(n.journal_in_ram(), "the setting wins over the folder");
    // A journal that can't be read or a failing sync: said, and the reboot still goes ahead.
    s.clear();
    s.set("journalctl", Err("no journal"));
    s.set("sync", Err("I/O error"));
    with(&s, n.save_before_reboot("reboot")).await;
    assert_eq!(s.count("sync"), 1);
}

/// D142: saved logs are written durably and only the newest three are kept.
#[test]
fn saved_system_logs_keep_the_newest_three() {
    let d = crate::testtmp::dir("netd-keep-journal");
    let _ = std::fs::remove_dir_all(&d);
    for t in [100, 400, 200, 300] {
        super::shutdown::keep_journal(&d, "reboot", t, &format!("boot {t}\n")).unwrap();
    }
    let p = super::shutdown::keep_journal(&d, "shutdown", 500, "last\n").unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "last\n");
    let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, vec!["before-reboot-300.log", "before-reboot-400.log", "before-shutdown-500.log"], "no temp files, newest three");
}

/// The kernels of Raspberry Pi OS since 6.12 name the CSI receiver `bcm2835_unicam_legacy`
/// (drivers/media/platform/bcm2835/Makefile). The names are matched whole.
#[tokio::test]
async fn the_capture_repair_knows_the_receiver_of_todays_raspberry_pi_kernel() {
    let boards: Vec<_> = crate::board::all().iter().filter(|b| b.capture.modules.iter().any(|m| m == "bcm2835_unicam")).collect();
    assert!(boards.len() >= 4, "the Raspberry Pi profiles");
    for (i, b) in boards.into_iter().enumerate() {
        let (n, d) = setup(&format!("capmods-legacy-{i}"), true);
        std::fs::write(d.join("modules"), "bcm2835_unicam_legacy 61440 0 - Live 0x0\ntc358743 40960 1 - Live 0x0\n").unwrap();
        let s = Script::new(&[("modprobe", Ok(""))]);
        let r = with(&s, n.reload_capture_modules(&b.capture.modules)).await.unwrap();
        assert_eq!(r, "bcm2835_unicam_legacy, tc358743", "{}", b.id);
    }
    assert!(crate::board::protected_modules().contains(&"bcm2835_unicam_legacy"), "never unloaded from the System page");
}

#[tokio::test]
async fn capture_modules_are_reloaded_receiver_first_out_bridge_first_in() {
    let (n, d) = setup("capmods", true);
    std::fs::write(d.join("modules"), "tc358743 40960 1 - Live 0x0\nbcm2835_unicam 61440 0 - Live 0x0\nloop 1 0 - Live 0x0\n").unwrap();
    let s = Script::new(&[("modprobe", Ok(""))]);
    let mods: Vec<String> = ["tc358743", "bcm2835_unicam", "not_loaded"].map(String::from).to_vec();
    let r = with(&s, n.reload_capture_modules(&mods)).await.unwrap();
    assert_eq!(r, "tc358743, bcm2835_unicam");
    assert_eq!(s.calls(), ["modprobe -r tc358743", "modprobe -r bcm2835_unicam", "modprobe bcm2835_unicam", "modprobe tc358743"]);
    s.set("modprobe tc358743", Err("Unknown symbol"));
    assert!(with(&s, n.reload_capture_modules(&mods)).await.unwrap_err().to_string().contains("Unknown symbol"));

    // Through the request table: none of this board's modules is loaded here.
    std::fs::write(d.join("modules"), "").unwrap();
    let r = with(&s, n.clone().serve(NetdRequest::ReloadCaptureModules)).await;
    assert_eq!(r.error.as_deref(), Some("no capture modules loaded"));
    assert!(said(&n, "capture module reload failed").await);
}

#[tokio::test]
async fn kernel_modules_are_loaded_and_unloaded_through_modprobe() {
    let (n, _d) = setup("modset", true);
    let s = Script::new(&[("modprobe", Ok(""))]);
    let r = with(&s, n.clone().serve(NetdRequest::ModuleSet { name: "snd_aloop".into(), load: true, persist: false })).await;
    assert_eq!((r.ok, r.data["loaded"].as_bool()), (true, Some(true)));
    let r = with(&s, n.clone().serve(NetdRequest::ModuleSet { name: "snd_aloop".into(), load: false, persist: false })).await;
    assert!(r.ok);
    assert_eq!(s.calls(), ["modprobe -- snd_aloop", "modprobe -r -- snd_aloop"]);
    s.set("modprobe", Err("FATAL: Module snd_aloop is in use"));
    let r = with(&s, n.clone().serve(NetdRequest::ModuleSet { name: "snd_aloop".into(), load: false, persist: false })).await;
    assert!(r.error.unwrap().contains("in use"));
}

/// A scripted machine on which the system updates run now (D197).
fn during_updates(name: &str) -> crate::netd_tools::host::Fake {
    use crate::netd_tools::host::script::{Script, machine, put};
    let (fk, _, root) = machine(name, Script::new().on("systemctl is-active", Ok("active\n")));
    put(&root, "/proc/sys/kernel/random/boot_id", "b\n");
    let run = crate::system_updates::Run { id: 5, boot_id: "b".into(), pm: "apt".into(), ..Default::default() };
    put(&root, "/var/lib/tapkvm-updates/records/state.json", &serde_json::to_string(&run).unwrap());
    fk
}

#[tokio::test]
async fn the_wifi_repair_does_not_restart_during_system_updates() {
    let (n, d) = setup("repair-updates", true);
    wifi_worked_before(&d);
    let s = repair_script(false);
    let fk = during_updates("repair-updates-host");
    n.st.lock().await.repair.broken_since = Some(ago(301));
    n.st.lock().await.repair.reloaded = true;
    for _ in 0..3 {
        n.st.lock().await.repair.last_check = None;
        crate::netd_tools::host::with(fk.clone(), with(&s, n.repair_tick())).await;
    }
    assert_eq!(s.count("systemctl reboot"), 0);
    assert!(!d.join("repair/netd-reboots").exists(), "not counted as a restart");
    let said: Vec<_> = events(&n).await.into_iter().filter(|e| e.to_string().contains("system updates are running")).collect();
    assert_eq!(said.len(), 1, "said once: {said:?}");
    // They ended: the repair goes on.
    n.st.lock().await.repair.last_check = None;
    with(&s, n.repair_tick()).await;
    assert_eq!(s.count("systemctl reboot"), 1);
}

#[tokio::test]
async fn a_restart_by_hand_asks_first_during_system_updates() {
    let (n, _d) = setup("reboot-updates", true);
    let s = Script::new(&[("", Ok(""))]);
    let fk = during_updates("reboot-updates-host");
    crate::netd_tools::host::with(
        fk.clone(),
        with(&s, async {
            let e = n.clone().serve(NetdRequest::Reboot).await.error.unwrap();
            assert!(e.starts_with("[reboot.updates] "), "{e}");
            assert!(crate::risk::from_helper(&e).is_some(), "the page asks");
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(s.count("systemctl reboot"), 0);
            assert!(n.clone().serve(NetdRequest::RebootDuringUpdates).await.ok);
            for _ in 0..200 {
                if s.count("systemctl reboot -i") == 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }),
    )
    .await;
    assert_eq!(s.count("systemctl reboot -i"), 1);
}

#[tokio::test]
async fn a_package_check_during_system_updates_keeps_the_old_lists() {
    let s = Script::new(&[("apt-get -q update", Ok("")), ("apt list", Ok(""))]);
    let r = crate::netd_tools::host::with(during_updates("check-updates"), with(&s, super::handle::package_updates("apt", true))).await;
    assert!(r.ok && r.data["refreshed"] == false, "{:?}", r.data);
    assert_eq!(s.count("apt-get"), 0);
}

#[tokio::test]
async fn package_updates_are_read_from_each_package_manager() {
    let cases: [(&str, &str, &str); 3] = [
        ("apt", "apt list --upgradable", "Listing...\nopenssl/stable-security 3.0.15-1 arm64 [upgradable from: 3.0.14-1]\n"),
        ("dnf", "sh -c ", "openssl.aarch64  1:3.2.2-9.fc41  updates\n"),
        ("pacman", "sh -c pacman -Qu; true", "openssl 3.3.0-1 -> 3.3.1-1\n"),
    ];
    for (pm, prefix, out) in cases {
        let s = Script::new(&[(prefix, Ok(out)), ("apt-get -q update", Ok(""))]);
        let r = with(&s, super::handle::package_updates(pm, false)).await;
        assert!(r.ok, "{pm}: {:?}", r.error);
        assert_eq!(r.data["pm"], pm);
        assert_eq!(r.data["updates"][0]["name"], "openssl", "{pm}: {}", r.data);
        assert_eq!(s.calls().len(), 1, "{pm}: no refresh asked");
    }
    // A fresh list first; its failure is said as such.
    let s = Script::new(&[("apt-get -q update", Ok("")), ("apt list", Ok(""))]);
    let r = with(&s, super::handle::package_updates("apt", true)).await;
    assert_eq!((r.ok, s.calls()[0].as_str()), (true, "apt-get -q update"));
    let s = Script::new(&[("apt-get -q update", Err("repository unreachable"))]);
    let r = with(&s, super::handle::package_updates("apt", true)).await;
    assert_eq!(r.error.as_deref(), Some("refreshing the package lists failed: repository unreachable"));
    let s = Script::new(&[("sh -c ", Err("dnf broken"))]);
    assert!(!with(&s, super::handle::package_updates("dnf", true)).await.ok);
    assert!(!with(&s, super::handle::package_updates("dnf", false)).await.ok);
    // pacman has no partial refresh; an unknown manager has nothing to list.
    let s = Script::new(&[("sh -c pacman", Ok(""))]);
    assert!(with(&s, super::handle::package_updates("pacman", true)).await.ok);
    assert_eq!(s.calls().len(), 1);
    let s = Script::new(&[]);
    let r = with(&s, super::handle::package_updates("apk", true)).await;
    assert_eq!((r.ok, r.data["updates"].clone()), (true, json!([])));
    assert!(s.calls().is_empty());
    // Through the request table, with this machine's manager.
    let (n, _d) = setup("pkgs", true);
    let s = Script::new(&[("", Ok(""))]);
    assert!(with(&s, n.clone().serve(NetdRequest::PackageUpdates { refresh: false })).await.ok);
}

#[tokio::test]
async fn the_system_log_setting_is_written_once_and_journald_restarted() {
    let (n, d) = setup("journal", true);
    let s = Script::new(&[("systemctl restart systemd-journald", Ok("")), ("journalctl --flush", Ok(""))]);
    let req = || NetdRequest::SetJournal { on_sd: true, sync_minutes: 5, max_mb: 32 };
    let r = with(&s, n.clone().serve(req())).await;
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(std::fs::read_to_string(d.join("journald/tapkvm.conf")).unwrap(), crate::storage::journal_dropin(true, 5, 32));
    assert_eq!(s.calls(), ["systemctl restart systemd-journald", "journalctl --flush"]);
    assert_eq!(last_event(&n).await["message"], "system log: kept on the system disk");
    // Already so: nothing restarts.
    s.clear();
    assert!(with(&s, n.clone().serve(req())).await.ok);
    assert!(s.calls().is_empty());
    // In RAM: no flush; journald not restarting is an error.
    let r = with(&s, n.clone().serve(NetdRequest::SetJournal { on_sd: false, sync_minutes: 5, max_mb: 32 })).await;
    assert!(r.ok && s.count("journalctl") == 0);
    s.set("systemctl restart systemd-journald", Err("Unit not found"));
    let r = with(&s, n.clone().serve(NetdRequest::SetJournal { on_sd: true, sync_minutes: 1, max_mb: 16 })).await;
    assert!(r.error.unwrap().contains("Unit not found"));
}

/// Requests whose own checks refuse them, and read-only ones, through the
/// request table: each answers without changing the machine.
#[tokio::test]
async fn the_request_table_answers_checks_and_reads() {
    use NetdRequest as N;
    let (n, d) = setup("table", true);
    let s = Script::new(&[]);
    let serve = |req: NetdRequest| with(&s, n.clone().serve(req));
    let refused = [
        (N::ComplianceFix { id: "nope".into() }, "unknown fix 'nope'"),
        (N::RestoreApply { token: "t".into(), identity: "mine".into() }, "identity must be keep or backup"),
        (N::BackupDelete { dir: d.join("b").to_string_lossy().into_owned(), name: "x".into() }, "not a backup's name"),
        (N::MediaSet { image: Some("../../etc/shadow".into()), cdrom: false, read_only: true }, ""),
        (N::GpioRead { chip: "../x".into(), line: 1, active_low: false, bias: String::new() }, ""),
        (N::GpioPulse { chip: "../x".into(), line: 1, active_low: false, ms: 100 }, ""),
        (N::FirewallApply { enabled: true, plan: crate::firewall::Plan::default(), confirm_secs: 601 }, "firewall: too many rules"),
        (N::SetSshSettings { password_auth: None, root_login: Some("maybe".into()) }, "root_login must be"),
        (
            N::SshKeygen {
                user: "no-such-user-x".into(),
                comment: String::new(),
                authorize: false,
                key_type: String::new(),
                passphrase: String::new(),
            },
            "no such user",
        ),
        (N::SshKeys { user: "no-such-user-x".into() }, "no such user"),
        (N::UpdateGithubInstall { repo: "a/b".into(), db_snapshot: "/etc/passwd".into(), reinstall: false }, ""),
        (N::LynisDelete { id: -1 }, "no such report"),
        (
            N::BackupToDir {
                db_snapshot: "/etc/passwd".into(),
                dir: d.join("b").to_string_lossy().into_owned(),
                keep: 1,
                kind: "manual".into(),
            },
            "",
        ),
        (
            N::BackupRestoreFile { dir: d.join("b").to_string_lossy().into_owned(), name: "x".into(), passphrase: None },
            "not a backup's name",
        ),
    ];
    for (req, want) in refused {
        let label = format!("{req:?}");
        let r = serve(req).await;
        assert!(!r.ok, "{label}");
        assert!(r.error.as_deref().unwrap_or("").contains(want), "{label}: {:?}", r.error);
    }
    let fine = [
        N::UpdateStatus,
        N::Progress,
        N::HardwareRoot,
        N::DeviceDigest,
        N::HardeningReapply { ids: vec![] },
        N::BackupList { dir: String::new() },
        N::LinuxUsers,
        N::ToolsStatus,
        N::Fail2banStatus,
        N::ListbugsResult,
        N::UsbList,
        N::ShareStatus { names: vec!["nas".into()] },
    ];
    for req in fine {
        let label = format!("{req:?}");
        let r = serve(req).await;
        assert!(r.ok, "{label}: {:?}", r.error);
    }
    // The file manager's requests, in a folder of the test's own.
    let f = d.join("files");
    std::fs::create_dir_all(&f).unwrap();
    let p = |x: &str| f.join(x).to_string_lossy().into_owned();
    assert!(serve(N::Mkdir { path: p("a/b") }).await.ok);
    let r = serve(N::ListDir { path: p("a"), page: Default::default() }).await;
    assert_eq!(r.data["entries"][0]["name"], "b");
    assert!(serve(N::Rename { from: p("a/b"), to: p("a/c") }).await.ok);
    assert!(serve(N::Delete { path: p("a"), recursive: true }).await.ok);
    assert!(!f.join("a").exists());
}

#[tokio::test]
async fn an_update_package_is_checked_before_it_is_received() {
    let (n, _d) = setup("update", true);
    let big = tapkvm_pkg::MAX_TOTAL + 1;
    let mut r: &[u8] = b"leftover bytes";
    let e = n.update_apply(&mut r, big, "/x.db", false).await.unwrap_err().to_string();
    assert!(e.contains("too large"), "{e}");
    assert!(r.is_empty(), "the refused upload is read to the end");
    let mut r: &[u8] = b"pkg";
    let e = n.update_apply(&mut r, 3, "/etc/passwd.db", false).await.unwrap_err().to_string();
    assert!(e.contains("not in the server's runtime folder"), "{e}");
    assert!(r.is_empty());
}

// ------------------------------------------------------------------ one connection

/// Send `req` (and `body`) over a socket pair to [`connection`]; everything it answers.
async fn exchange(n: &Arc<Netd>, req: &[u8], body: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut a, b) = tokio::net::UnixStream::pair().unwrap();
    let task = tokio::spawn(connection(n.clone(), b));
    a.write_all(req).await.unwrap();
    a.write_all(body).await.unwrap();
    a.shutdown().await.unwrap();
    let mut out = vec![];
    a.read_to_end(&mut out).await.unwrap();
    task.await.unwrap();
    out
}

fn header(out: &[u8]) -> NetdResponse {
    let end = out.iter().position(|b| *b == b'\n').expect("a header line");
    serde_json::from_slice(&out[..end]).unwrap()
}

#[tokio::test]
async fn a_connection_carries_one_bounded_request() {
    let (n, _d) = setup("conn-lines", true);
    let r = header(&exchange(&n, b"{\"cmd\":\"status\"", b"").await);
    assert_eq!(r.error.as_deref(), Some("request too long or incomplete"), "no line end");
    let r = header(&exchange(&n, b"{\"cmd\":\"no_such_thing\"}\n", b"").await);
    assert!(r.error.unwrap().starts_with("bad request: "));
    // A plain request goes to the request table.
    let r = header(&exchange(&n, b"{\"cmd\":\"forget\",\"ssid\":\"\"}\n", b"").await);
    assert!(!r.ok);
}

#[tokio::test]
async fn a_connection_streams_files_both_ways() {
    let (n, d) = setup("conn-files", true);
    let f = d.join("files");
    std::fs::create_dir_all(&f).unwrap();
    std::fs::write(f.join("notes.txt"), b"hello helper").unwrap();
    // Download: header, then the bytes.
    let req = format!("{}\n", json!({ "cmd": "download", "path": f.join("notes.txt") }));
    let out = exchange(&n, req.as_bytes(), b"").await;
    let h = header(&out);
    assert_eq!((h.ok, h.data["size"].as_u64(), h.data["name"].as_str()), (true, Some(12), Some("notes.txt")));
    assert!(out.ends_with(b"\nhello helper"));
    // Upload: the bytes follow the line.
    let req = format!("{}\n", json!({ "cmd": "upload", "path": f.join("up.bin"), "size": 5, "overwrite": false }));
    let h = header(&exchange(&n, req.as_bytes(), b"12345").await);
    assert!(h.ok, "{:?}", h.error);
    assert_eq!(std::fs::read(f.join("up.bin")).unwrap(), b"12345");
    // Refusals stream an error header and drain what was sent.
    let req = format!("{}\n", json!({ "cmd": "backup_fetch", "dir": f, "name": "../x" }));
    assert!(header(&exchange(&n, req.as_bytes(), b"").await).error.unwrap().contains("not a backup's name"));
    let req = format!("{}\n", json!({ "cmd": "restore", "size": 300u64 * 1024 * 1024 }));
    assert_eq!(header(&exchange(&n, req.as_bytes(), b"").await).error.as_deref(), Some("backup too large"));
    let req = format!("{}\n", json!({ "cmd": "backup_upload", "size": 4, "dir": f }));
    assert!(header(&exchange(&n, req.as_bytes(), b"abcd").await).error.unwrap().contains("not a TapKVM backup"));
    let req = format!("{}\n", json!({ "cmd": "update_apply", "size": tapkvm_pkg::MAX_TOTAL + 1, "db_snapshot": "/x.db" }));
    assert!(header(&exchange(&n, req.as_bytes(), b"").await).error.unwrap().contains("too large"));
}

/// D113: the helper asks its own policy before it starts a shell, and the
/// refusal is in the audit trail.
#[tokio::test]
async fn a_shell_for_an_unknown_account_is_refused_and_recorded() {
    let (n, _d) = setup("conn-term", true);
    let req = format!("{}\n", json!({ "cmd": "terminal", "user": "no-such-user-x", "cols": 80, "rows": 24 }));
    let h = header(&exchange(&n, req.as_bytes(), b"").await);
    assert!(!h.ok);
    let e = last_event(&n).await;
    assert_eq!(e["audit"], "terminal.refused");
    assert!(e["message"].as_str().unwrap().contains("no-such-user-x"), "{e}");
}

/// Item 7: a reboot TapKVM asked for saves the journal first; systemd then
/// stops the helper and the stop must not save it a second time. The mark is
/// used once: a later reboot saves again, and a reboot over SSH (no save
/// before) still saves on the stop.
#[tokio::test]
async fn a_reboot_saves_the_journal_once() {
    let (n, d) = setup("stop-once", true);
    let s = Script::new(&[("journalctl", Ok("line\n")), ("sync", Ok(""))]);
    let logs = || {
        std::fs::read_dir(d.join("data/system-log"))
            .map(|r| r.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("before-")).count())
            .unwrap_or(0)
    };
    with(&s, n.save_before_reboot("reboot")).await;
    s.set("systemctl is-system-running", Err("stopping"));
    with(&s, n.on_stop()).await;
    assert_eq!(s.count("journalctl"), 1, "saved before the reboot, not again on the stop: {:?}", s.calls());
    assert_eq!(logs(), 1);
    // A service restart: nothing, as before.
    s.clear();
    s.set("systemctl is-system-running", Ok("running\n"));
    with(&s, n.on_stop()).await;
    assert_eq!(s.calls(), vec!["systemctl is-system-running"]);
    // The mark was used: the next stop during a shutdown (reboot over SSH) saves.
    s.clear();
    s.set("systemctl is-system-running", Err("stopping"));
    with(&s, n.on_stop()).await;
    assert_eq!(s.count("journalctl"), 1, "{:?}", s.calls());
    // And a later reboot from TapKVM saves again; pruning keeps three.
    for _ in 0..3 {
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        s.clear();
        with(&s, n.save_before_reboot("reboot")).await;
        with(&s, n.on_stop()).await;
        assert_eq!(s.count("journalctl"), 1);
    }
    assert_eq!(logs(), super::shutdown::KEEP);
}

/// Re-audit: *Go back* asked for by the server stops at the downgrade floor,
/// like a downgrade from a package. The version is the one in the root-owned
/// manifest of the previous release; an unreadable one is refused. Root's own
/// command (`update::rollback`) still goes back, and the refusal names it.
#[tokio::test]
async fn the_server_cannot_go_back_below_the_downgrade_floor() {
    use crate::netd_tools::host::script::{Script as HostScript, machine, put};
    let (fk, s, root) = machine("rollback-floor", HostScript::new().on("systemd-run", Ok("")).on("systemctl list-units", Ok("")));
    let release = |name: &str, manifest: &str| {
        put(&root, &format!("/opt/tapkvm/releases/{name}/manifest.json"), manifest);
        put(&root, &format!("/opt/tapkvm/releases/{name}/src/scripts/update-apply.sh"), "#!/bin/bash\n");
        root.join("opt/tapkvm/releases").join(name)
    };
    let previous = |dir: &Path| {
        let _ = std::fs::remove_file(root.join("opt/tapkvm/previous"));
        std::os::unix::fs::symlink(dir, root.join("opt/tapkvm/previous")).unwrap();
        let _ = std::fs::remove_file(root.join("opt/tapkvm/update-state.json"));
    };
    let cur = release("current-1", r#"{"version":"99.0.0"}"#);
    std::os::unix::fs::symlink(&cur, root.join("opt/tapkvm/current")).unwrap();
    let (n, _d) = setup("rollback-floor", false);
    crate::netd_tools::host::with(fk, async {
        for (name, manifest, why) in [
            ("old-1", r#"{"version":"1.1.6"}"#, "1.1.6"),
            ("old-2", r#"{"version":"1.2.0-rc.1"}"#, "1.2.0-rc.1"),
            ("bad-1", "not json", "cannot be read"),
            ("bad-2", r#"{"commit":"x"}"#, "cannot be read"),
        ] {
            previous(&release(name, manifest));
            let r = n.clone().serve(NetdRequest::UpdateRollback).await;
            assert!(!r.ok, "{name}: the helper went back");
            let e = r.error.unwrap();
            assert!(e.contains(why) && e.contains("sudo tapkvm-server admin update rollback"), "{name}: {e}");
            assert!(!s.ran("systemd-run"), "{name}: no job starts");
        }
        // A release at the floor or newer: as before.
        previous(&release("new-1", r#"{"version":"1.2.0"}"#));
        let r = n.clone().serve(NetdRequest::UpdateRollback).await;
        assert!(r.ok && s.ran("systemd-run"), "{:?}", r.error);
        // Root on the command line has no floor.
        previous(&release("old-3", r#"{"version":"1.1.6"}"#));
        assert!(crate::update::rollback(Path::new("/db")).is_ok());
    })
    .await;
}

/// `tapkvm-server netd` by hand while the service runs: it stops before it touches the socket,
/// the markers of the running fixes or the network.
#[tokio::test]
async fn a_second_helper_stops_before_it_changes_anything() {
    let d = crate::testtmp::dir("netd-second");
    let _ = std::fs::remove_dir_all(&d);
    let busy = d.join("run/tapkvm-netd/busy");
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(busy.join("updates"), "updates").unwrap();
    let sock = d.join("n.sock");
    let _live = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    // The running helper holds the lock.
    let lock = std::fs::File::create(d.join("n.sock.lock")).unwrap();
    lock.lock().unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket = sock.display().to_string();
    cfg.network.manage_wifi = false;
    cfg.network.wifi_iface = "tapkvm-none0".into();
    cfg.server.data_dir = d.join("data");
    let machine = crate::netd_tools::host::Fake { root: d.clone(), runner: Script::new(&[]), pm: "", os: "" };
    let started = tokio::time::timeout(Duration::from_secs(5), crate::netd_tools::host::with(machine, run(cfg))).await;
    let e = started.expect("the second helper runs").unwrap_err().to_string();
    assert!(e.contains("another tapkvm-server netd already runs") && e.contains("tapkvm-netd.service"), "{e}");
    assert!(busy.join("updates").exists(), "the marker of a running fix stays");
    std::os::unix::net::UnixStream::connect(&sock).expect("the first helper still answers");
    drop(lock);
    let _ = std::fs::remove_dir_all(&d);
}
