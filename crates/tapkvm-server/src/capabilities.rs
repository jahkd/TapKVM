//! What this machine can actually do, from real probes (D142): a USB device
//! controller for the keyboard/mouse gadget, a capture device, an H.264
//! encoder, a sound card, and Wi-Fi that can be an access point.
//!
//! * Probed at start-up, kept, and probed again when someone opens a feature
//!   (`GET /api/capabilities`) and every minute for the cheap file-system
//!   probes, so a device plugged in later is seen. [`Capabilities::on_uevent`]
//!   maps a kernel subsystem ("video4linux", "sound", "udc", "net") to the one
//!   feature it can change.
//! * The board profile (`board/`) only chooses defaults; it never blocks a
//!   feature that the probe finds.
//! * A missing feature carries its own reason; the API answers
//!   `missing_hardware` with it and the admin page shows "Not available on this
//!   hardware: <reason>" instead of hiding the card or failing later.

use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Feature {
    Usb,
    Capture,
    Encoder,
    Audio,
    Hotspot,
}

impl Feature {
    pub const ALL: [Feature; 5] = [Feature::Usb, Feature::Capture, Feature::Encoder, Feature::Audio, Feature::Hotspot];
    pub fn key(self) -> &'static str {
        match self {
            Feature::Usb => "usb",
            Feature::Capture => "capture",
            Feature::Encoder => "encoder",
            Feature::Audio => "audio",
            Feature::Hotspot => "hotspot",
        }
    }
    /// Probes that only read files (cheap enough to repeat every minute).
    pub fn cheap(self) -> bool {
        self != Feature::Encoder
    }
    /// The feature a kernel subsystem's events can change.
    pub fn for_subsystem(subsystem: &str) -> Option<Feature> {
        match subsystem {
            "udc" => Some(Feature::Usb),
            "video4linux" | "media" => Some(Feature::Capture),
            "sound" => Some(Feature::Audio),
            "net" | "ieee80211" => Some(Feature::Hotspot),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cap {
    pub present: bool,
    /// What was found, or why it is missing.
    pub reason: String,
}

impl Cap {
    fn yes(what: impl Into<String>) -> Self {
        Cap { present: true, reason: what.into() }
    }
    fn no(why: impl Into<String>) -> Self {
        Cap { present: false, reason: why.into() }
    }
}

/// Where and how to look: a root folder (`/` on the device, a temporary tree in
/// tests), the GStreamer element check, the Wi-Fi interface and `iw`'s answer.
pub struct Probe<'a> {
    pub root: &'a Path,
    pub has_element: &'a dyn Fn(&str) -> bool,
    pub wifi_iface: &'a str,
    pub iw: Option<String>,
    /// The test backend (videotestsrc) captures without a device.
    pub test_backend: bool,
}

pub fn probe(f: Feature, p: &Probe) -> Cap {
    let at = |rel: &str| p.root.join(rel);
    match f {
        Feature::Usb => {
            let mut names: Vec<String> = std::fs::read_dir(at("sys/class/udc"))
                .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                .unwrap_or_default();
            names.sort();
            match names.first() {
                Some(n) => Cap::yes(format!("USB device controller {n}")),
                None => Cap::no(
                    "no USB device controller in /sys/class/udc: this port cannot act as a keyboard and mouse. Use an external adapter",
                ),
            }
        }
        Feature::Capture => {
            if p.test_backend {
                return Cap::yes("test pattern (no device)");
            }
            let nodes = crate::v4l2::list_video_nodes(&at("sys/class/video4linux"));
            match nodes.iter().filter(|v| crate::v4l2::selectable(v)).max_by_key(|v| crate::v4l2::capture_rank(v)) {
                Some(v) => Cap::yes(format!("{} ({})", v.dev, if v.name.is_empty() { &v.driver } else { &v.name })),
                None => Cap::no("no capture device: no video4linux node that captures (is the HDMI board or grabber connected?)"),
            }
        }
        Feature::Encoder => match crate::pipeline::auto_order().iter().map(|e| e.element()).find(|e| (p.has_element)(e)) {
            Some(e) => Cap::yes(format!("GStreamer {e}")),
            None => Cap::no("no H.264 encoder in GStreamer (x264enc, openh264enc or a hardware one): install the GStreamer plugins"),
        },
        Feature::Audio => {
            let cards = std::fs::read_to_string(at("proc/asound/cards")).unwrap_or_default();
            let first = cards.lines().find(|l| l.trim_start().chars().next().is_some_and(|c| c.is_ascii_digit()));
            match first {
                Some(l) => Cap::yes(format!("sound card {}", l.trim())),
                None => Cap::no("no sound card (ALSA): the picture works, sound needs an HDMI capture with audio or a USB grabber"),
            }
        }
        Feature::Hotspot => {
            let net = at("sys/class/net");
            let present = crate::wifi_cap::present_in(&net.to_string_lossy(), p.wifi_iface);
            let c = crate::wifi_cap::judge(p.wifi_iface, present, p.iw.as_deref());
            match c.hotspot_unavailable {
                None => Cap::yes(format!(
                    "Wi-Fi {}{}",
                    p.wifi_iface,
                    if c.ap_mode.is_none() { " (access point mode not checked: iw missing)" } else { "" }
                )),
                Some(why) => Cap::no(why),
            }
        }
    }
}

type ProbeFn = Box<dyn Fn(Feature) -> Cap + Send + Sync>;

/// The probed table: read without probing, re-probed on demand.
pub struct Capabilities {
    table: Mutex<BTreeMap<Feature, Cap>>,
    probe: ProbeFn,
    probes: AtomicUsize,
}

impl Capabilities {
    /// Probe everything once (start-up).
    #[cfg(test)]
    pub fn new(probe: ProbeFn) -> Self {
        let c = Self::cheap_only(probe);
        c.reprobe(Feature::Encoder);
        c
    }
    /// Probe the cheap features now; the rest stays "not probed yet" until
    /// [`Capabilities::reprobe`] (the server does the encoder in the background).
    fn cheap_only(probe: ProbeFn) -> Self {
        let c = Capabilities { table: Mutex::new(BTreeMap::new()), probe, probes: AtomicUsize::new(0) };
        c.reprobe_cheap();
        c
    }
    /// Every feature present: the default for test apps.
    #[cfg(test)]
    pub fn all_present() -> Self {
        Self::new(Box::new(|f| Cap::yes(format!("{} (test)", f.key()))))
    }
    /// Probes over a folder standing in for `/` (no encoder, no Wi-Fi): tests
    /// add and remove devices in it and probe again.
    #[cfg(test)]
    pub fn in_tree(root: &Path) -> Self {
        let root = root.to_path_buf();
        Self::new(Box::new(move |f| {
            let has = |_: &str| false;
            probe(f, &Probe { root: &root, has_element: &has, wifi_iface: "wlan0", iw: None, test_backend: false })
        }))
    }
    /// The machine's own probes, under `/`. The encoder (several
    /// `gst-inspect-1.0` runs) is left to [`run`], so start-up isn't slowed.
    pub fn real(cfg: &crate::config::Config) -> Self {
        let iface = cfg.network.wifi_iface.clone();
        let test_backend = cfg.video.backend == "test";
        Self::cheap_only(Box::new(move |f| {
            let root = PathBuf::from("/");
            let has = |e: &str| {
                std::process::Command::new("gst-inspect-1.0")
                    .args(["--exists", e])
                    .env_remove(crate::pipeline::VA_DRIVER_VAR)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            };
            let iw = if f == Feature::Hotspot {
                let phy = crate::wifi_cap::phy_in("/sys/class/net", &iface);
                phy.and_then(|ph| std::process::Command::new("iw").args(["phy", &ph, "info"]).output().ok())
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            } else {
                None
            };
            probe(f, &Probe { root: &root, has_element: &has, wifi_iface: &iface, iw, test_backend })
        }))
    }
    pub fn get(&self, f: Feature) -> Cap {
        self.table.lock().unwrap().get(&f).cloned().unwrap_or_else(|| Cap::no("not probed yet"))
    }
    pub fn reprobe(&self, f: Feature) -> Cap {
        self.probes.fetch_add(1, Ordering::Relaxed);
        let c = (self.probe)(f);
        self.table.lock().unwrap().insert(f, c.clone());
        c
    }
    /// The encoder that passed its test (`encoders.rs`).
    pub fn note_encoder(&self, element: &str) {
        self.table.lock().unwrap().insert(Feature::Encoder, Cap::yes(format!("GStreamer {element}")));
    }
    /// The cheap probes again (a device plugged in or removed since).
    pub fn reprobe_cheap(&self) {
        for f in Feature::ALL.into_iter().filter(|f| f.cheap()) {
            self.reprobe(f);
        }
    }
    /// A kernel event: probe again only the feature it can change.
    pub fn on_uevent(&self, subsystem: &str) -> Option<Feature> {
        let f = Feature::for_subsystem(subsystem)?;
        self.reprobe(f);
        Some(f)
    }
    #[cfg(test)]
    pub fn probes(&self) -> usize {
        self.probes.load(Ordering::Relaxed)
    }
    pub fn json(&self) -> Value {
        let t = self.table.lock().unwrap();
        Value::Object(t.iter().map(|(f, c)| (f.key().to_string(), json!(c))).collect())
    }
    /// Ok, or the `missing_hardware` answer with the feature and its reason.
    pub fn need(&self, f: Feature) -> Result<(), crate::api::ApiErr> {
        let c = self.get(f);
        if c.present { Ok(()) } else { Err(crate::api::ApiErr::missing_hardware(f.key(), &c.reason)) }
    }
}

/// The subsystem of a raw kernel event ("add@/devices/…\0ACTION=add\0SUBSYSTEM=sound\0…").
pub fn subsystem_of(msg: &[u8]) -> Option<&str> {
    msg.split(|b| *b == 0).filter_map(|f| std::str::from_utf8(f).ok()).find_map(|f| f.strip_prefix("SUBSYSTEM="))
}

/// Background: kernel device events re-probe the feature they touch; the
/// encoder once, then the cheap probes every minute (also where there are no
/// events, as in most containers), so a device plugged in or removed later is
/// seen without a restart.
pub async fn run(app: std::sync::Arc<crate::app::App>) {
    {
        let a = app.clone();
        let _ = std::thread::Builder::new().name("tapkvm-uevents".into()).spawn(move || {
            let why = crate::capabilities_sys::listen(|m| {
                if let Some(s) = subsystem_of(m) {
                    a.caps.on_uevent(s);
                }
            });
            tracing::debug!("kernel device events not followed ({why}). Probing every minute instead");
        });
    }
    let a = app.clone();
    let _ = tokio::task::spawn_blocking(move || a.caps.reprobe(Feature::Encoder)).await;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let a = app.clone();
        let _ = tokio::task::spawn_blocking(move || a.caps.reprobe_cheap()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn probe_in(root: &Path, encoders: &[&str], iw: Option<&str>) -> BTreeMap<Feature, Cap> {
        let has = |e: &str| encoders.contains(&e);
        let p = Probe { root, has_element: &has, wifi_iface: "wlan0", iw: iw.map(String::from), test_backend: false };
        Feature::ALL.into_iter().map(|f| (f, probe(f, &p))).collect()
    }

    const ZERO_W_IW: &str = "Wiphy phy0\n\tSupported interface modes:\n\t\t * managed\n\t\t * AP\n\tBand 1:\n";

    #[test]
    fn an_empty_machine_has_nothing_and_says_why_for_each() {
        let root = crate::testtmp::dir("caps-empty");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let t = probe_in(&root, &[], None);
        assert!(t.values().all(|c| !c.present), "{t:?}");
        assert!(t[&Feature::Usb].reason.contains("no USB device controller in /sys/class/udc"));
        assert!(t[&Feature::Capture].reason.contains("no capture device"));
        assert!(t[&Feature::Encoder].reason.contains("no H.264 encoder"));
        assert!(t[&Feature::Audio].reason.contains("no sound card"));
        assert!(t[&Feature::Hotspot].reason.contains("no Wi-Fi interface (wlan0)"));
        let reasons: std::collections::HashSet<&String> = t.values().map(|c| &c.reason).collect();
        assert_eq!(reasons.len(), 5, "each its own reason");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn real_devices_in_a_tree_are_found() {
        let root = crate::testtmp::dir("caps-full");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sys/class/udc/fe980000.usb")).unwrap();
        put(&root, "sys/class/video4linux/video0/name", "unicam-image\n");
        put(&root, "proc/asound/cards", " 0 [tc358743     ]: tc358743 - tc358743\n                      tc358743\n");
        std::fs::create_dir_all(root.join("sys/class/net/wlan0/phy80211")).unwrap();
        put(&root, "sys/class/net/wlan0/phy80211/name", "phy0\n");
        let t = probe_in(&root, &["x264enc"], Some(ZERO_W_IW));
        assert!(t.values().all(|c| c.present), "{t:?}");
        assert_eq!(t[&Feature::Usb].reason, "USB device controller fe980000.usb");
        assert!(t[&Feature::Capture].reason.starts_with("/dev/video0"));
        assert_eq!(t[&Feature::Encoder].reason, "GStreamer x264enc");
        assert!(t[&Feature::Audio].reason.contains("tc358743"));
        // Wi-Fi that can't be an access point.
        let t = probe_in(&root, &["openh264enc", "v4l2h264enc"], Some("Wiphy phy0\n\tSupported interface modes:\n\t\t * managed\n"));
        assert!(!t[&Feature::Hotspot].present && t[&Feature::Hotspot].reason.contains("cannot act as an access point"));
        assert_eq!(t[&Feature::Encoder].reason, "GStreamer v4l2h264enc", "hardware first");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn kernel_events_name_their_subsystem() {
        let m = b"add@/devices/platform/soc/sound/card1\0ACTION=add\0DEVPATH=/devices/x\0SUBSYSTEM=sound\0SEQNUM=12\0";
        assert_eq!(subsystem_of(m), Some("sound"));
        assert_eq!(Feature::for_subsystem(subsystem_of(m).unwrap()), Some(Feature::Audio));
        assert_eq!(subsystem_of(b"libudev\0garbage"), None);
        assert_eq!(subsystem_of(b""), None);
    }

    #[test]
    fn probed_once_read_freely_and_probed_again_only_where_asked() {
        let root = crate::testtmp::dir("caps-hotplug");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let r = root.clone();
        let calls = std::sync::Arc::new(Mutex::new(Vec::<Feature>::new()));
        let seen = calls.clone();
        let caps = Capabilities::new(Box::new(move |f| {
            seen.lock().unwrap().push(f);
            let has = |_: &str| false;
            probe(f, &Probe { root: &r, has_element: &has, wifi_iface: "wlan0", iw: None, test_backend: false })
        }));
        assert_eq!(caps.probes(), 5, "everything once at start");
        for _ in 0..10 {
            caps.get(Feature::Capture);
            caps.json();
        }
        assert_eq!(caps.probes(), 5, "reading doesn't probe");
        assert!(!caps.get(Feature::Capture).present);
        // A grabber appears: still missing until probed again, then present.
        put(&root, "sys/class/video4linux/video0/name", "USB Video: USB Video\n");
        assert!(!caps.get(Feature::Capture).present);
        assert_eq!(caps.on_uevent("video4linux"), Some(Feature::Capture));
        assert!(caps.get(Feature::Capture).present);
        // An event for sound re-probes sound only.
        calls.lock().unwrap().clear();
        assert_eq!(caps.on_uevent("sound"), Some(Feature::Audio));
        assert_eq!(*calls.lock().unwrap(), vec![Feature::Audio]);
        assert_eq!(caps.on_uevent("block"), None);
        // Removed again.
        std::fs::remove_dir_all(root.join("sys/class/video4linux")).unwrap();
        caps.reprobe_cheap();
        assert!(!caps.get(Feature::Capture).present);
        assert!(!calls.lock().unwrap().contains(&Feature::Encoder), "the encoder probe is not a cheap one");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The board profile only seeds defaults: a Pi Zero 2 W whose tree has a
    /// controller and an encoder has both; a PC with an empty tree has no
    /// controller, whatever its board file says.
    #[test]
    fn the_board_guess_never_decides() {
        let zero = crate::board::by_id("raspberrypi/zero-2-w").unwrap();
        let pc = crate::board::all().iter().find(|b| !b.usb_gadget.supported).expect("a board without a gadget port");
        let root = crate::testtmp::dir("caps-board");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sys/class/udc/20980000.usb")).unwrap();
        let t = probe_in(&root, &["v4l2h264enc"], None);
        assert!(zero.usb_gadget.supported && t[&Feature::Usb].present && t[&Feature::Encoder].present);
        // Same tree, a board that "has no gadget port": the probe still finds the controller.
        assert!(!pc.usb_gadget.supported && t[&Feature::Usb].present);
        std::fs::remove_dir_all(root.join("sys/class/udc")).unwrap();
        let t = probe_in(&root, &[], None);
        assert!(!t[&Feature::Usb].present);
        assert!(
            !include_str!("capabilities.rs").split("mod tests").next().unwrap().contains("board::current"),
            "no board guess in the probes"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
