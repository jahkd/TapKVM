//! Board profiles (ROADMAP Phase 3, DECISIONS.md D69).
//!
//! Everything TapKVM knows about one particular board lives in
//! `boards/<vendor>/<board>/board.toml` at the top of the repository, not in
//! `if model.contains("Pi")` scattered through the code. The files are
//! embedded in the binary; at start the server picks the one that matches the
//! machine it runs on. Adding a board = adding a directory (boards/README.md).
//!
//! What stays in code: *probing*. A profile says what to expect; the capture
//! device, the encoder and the Wi-Fi driver are still detected on the device,
//! so an unknown board (profile `generic/linux`) works with a USB grabber.

use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/../../boards/"]
#[include = "*/*/board.toml"]
struct Files;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Board {
    /// `vendor/board`: must equal the directory.
    pub id: String,
    pub name: String,
    /// `tested` (on real hardware) or `untested` (from documentation).
    pub status: String,
    #[serde(default)]
    pub arch: Vec<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, rename = "match")]
    pub matcher: Match,
    #[serde(default)]
    pub capture: Capture,
    #[serde(default)]
    pub wifi: Wifi,
    #[serde(default)]
    pub kernel: Kernel,
    #[serde(default)]
    pub power: Power,
    #[serde(default)]
    pub video: Video,
    #[serde(default)]
    pub usb_gadget: UsbGadget,
    #[serde(default)]
    pub install: Install,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Match {
    #[serde(default)]
    pub model: Vec<String>,
    #[serde(default)]
    pub dmi: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub modules: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Wifi {
    #[serde(default)]
    pub driver: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Kernel {
    #[serde(default)]
    pub protected_modules: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Power {
    #[serde(default)]
    pub monitor: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    #[serde(default)]
    pub max_fps_1080: u32,
    /// Recommended top bitrate for this board (kbit/s, 0 = no cap, D133). The
    /// quality levels are scaled down to it: on a Pi Zero W, every bit sent is
    /// encrypted and pushed through the Wi-Fi driver by its one core.
    #[serde(default)]
    pub max_bitrate_kbps: u32,
    /// Recommended highest frame rate (0 = no cap beyond the encoder's).
    #[serde(default)]
    pub max_fps: u32,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct UsbGadget {
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub udc_module: String,
    #[serde(default)]
    pub port: String,
    /// The device controller to use when the board has several
    /// (`/sys/class/udc/<udc>`); empty = the only one, or the first.
    #[serde(default)]
    pub udc: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Install {
    #[serde(default)]
    pub boot_config: String,
    #[serde(default)]
    pub overlays: Vec<String>,
    #[serde(default)]
    pub gpu_mem: u32,
}

/// The fallback profile's id.
pub const GENERIC: &str = "generic/linux";

/// Every embedded profile, sorted by id. Panics on a malformed file: the
/// `every_manifest_is_valid` test catches that before a build ships.
pub fn all() -> &'static [Board] {
    static ALL: OnceLock<Vec<Board>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<Board> = Files::iter()
            .filter(|p| !p.starts_with("TEMPLATE/"))
            .map(|p| {
                let f = Files::get(&p).expect("embedded");
                toml::from_str(std::str::from_utf8(&f.data).expect("utf-8")).unwrap_or_else(|e| panic!("boards/{p}: {e}"))
            })
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    })
}

pub fn by_id(id: &str) -> Option<&'static Board> {
    all().iter().find(|b| b.id == id)
}

/// What identifies the machine: read once from /proc and /sys.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// `/proc/device-tree/model` (ARM, RISC-V).
    pub model: String,
    /// DMI vendor + product (PCs); `None` when the machine has no DMI data.
    pub dmi: Option<String>,
}

impl Facts {
    pub fn read() -> Self {
        let read = |p: &str| std::fs::read_to_string(p).ok().map(|s| s.trim_end_matches('\0').trim().to_string());
        let dmi = match (read("/sys/class/dmi/id/sys_vendor"), read("/sys/class/dmi/id/product_name")) {
            (None, None) => None,
            (v, p) => Some(format!("{} {}", v.unwrap_or_default(), p.unwrap_or_default())),
        };
        Facts { model: read("/proc/device-tree/model").unwrap_or_default(), dmi }
    }
}

/// Pick the profile for a machine. The longest matching pattern wins, so
/// "Raspberry Pi Zero 2 W" beats a board that only says "Raspberry Pi".
pub fn detect(f: &Facts) -> &'static Board {
    let mut best: Option<(usize, &Board)> = None;
    for b in all() {
        let model = b.matcher.model.iter().filter(|m| !m.is_empty() && f.model.contains(m.as_str())).map(|m| m.len() + 1).max();
        let dmi = f.dmi.as_ref().and_then(|d| b.matcher.dmi.iter().filter(|m| d.contains(m.as_str())).map(|m| m.len() + 1).max());
        if let Some(score) = model.max(dmi)
            && best.is_none_or(|(s, _)| score > s)
        {
            best = Some((score, b));
        }
    }
    best.map(|(_, b)| b).unwrap_or_else(|| by_id(GENERIC).expect("generic/linux profile is embedded"))
}

/// The profile of the machine this process runs on. `TAPKVM_BOARD=vendor/board`
/// overrides detection (a new board revision whose model string changed).
pub fn current() -> &'static Board {
    static CUR: OnceLock<&'static Board> = OnceLock::new();
    CUR.get_or_init(|| {
        if let Ok(id) = std::env::var("TAPKVM_BOARD") {
            match by_id(&id) {
                Some(b) => return b,
                None => tracing::warn!("TAPKVM_BOARD={id}: no such board profile; detecting instead"),
            }
        }
        detect(&Facts::read())
    })
}

/// Modules no board may unload from the System page: every profile's capture,
/// Wi-Fi, gadget and extra modules. The union over *all* profiles, not just
/// the current one, so a wrong detection can't make the list shorter.
pub fn protected_modules() -> Vec<&'static str> {
    let mut v: Vec<&str> = all()
        .iter()
        .flat_map(|b| {
            b.capture
                .modules
                .iter()
                .chain(&b.kernel.protected_modules)
                .map(String::as_str)
                .chain([b.wifi.driver.as_str(), b.usb_gadget.udc_module.as_str()])
        })
        .filter(|m| !m.is_empty())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// `KEY=value` lines for the installer (`tapkvm-server board env`): shell scripts
/// ask the binary and never parse TOML themselves. Values are restricted to a
/// safe alphabet by `every_manifest_is_valid`, and quoted here anyway.
pub fn env(b: &Board) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', ""));
    [
        ("TAPKVM_BOARD_ID", q(&b.id)),
        ("TAPKVM_BOARD_NAME", q(&b.name)),
        ("TAPKVM_BOARD_STATUS", q(&b.status)),
        ("TAPKVM_BOARD_BOOT_CONFIG", q(&b.install.boot_config)),
        ("TAPKVM_BOARD_OVERLAYS", q(&b.install.overlays.join(" "))),
        ("TAPKVM_BOARD_GPU_MEM", b.install.gpu_mem.to_string()),
        ("TAPKVM_BOARD_USB_GADGET", if b.usb_gadget.supported { "1".into() } else { "0".into() }),
        ("TAPKVM_BOARD_USB_PORT", q(&b.usb_gadget.port)),
        ("TAPKVM_BOARD_CAPTURE", q(&b.capture.backend)),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={v}\n"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../boards");

    /// Every board directory has a manifest that parses, says where it lives,
    /// and uses only values the code understands.
    #[test]
    fn every_manifest_is_valid() {
        let mut dirs = 0;
        for vendor in std::fs::read_dir(DIR).unwrap().flatten().filter(|e| e.path().is_dir()) {
            let vname = vendor.file_name().into_string().unwrap();
            if vname == "TEMPLATE" {
                let t: Board =
                    toml::from_str(&std::fs::read_to_string(vendor.path().join("board.toml")).unwrap()).expect("TEMPLATE parses");
                assert_eq!(t.id, "vendor/board");
                continue;
            }
            for board in std::fs::read_dir(vendor.path()).unwrap().flatten().filter(|e| e.path().is_dir()) {
                dirs += 1;
                let id = format!("{vname}/{}", board.file_name().into_string().unwrap());
                let b = by_id(&id).unwrap_or_else(|| panic!("boards/{id} has no (embedded) board.toml"));
                assert!(["tested", "untested"].contains(&b.status.as_str()), "{id}: status");
                assert!(
                    ["rpi-config-txt", "armbian-env", "extlinux", "none"].contains(&b.install.boot_config.as_str()),
                    "{id}: boot_config"
                );
                assert!(["vcgencmd", "none"].contains(&b.power.monitor.as_str()), "{id}: power.monitor");
                assert!(
                    b.capture.backend == "auto" || crate::pipeline::Backend::parse(&b.capture.backend).is_some(),
                    "{id}: capture.backend {:?}",
                    b.capture.backend
                );
                assert!(!b.usb_gadget.supported || !b.usb_gadget.udc_module.is_empty(), "{id}: a gadget needs its UDC module");
                // Module names and overlays end up in commands and shell variables.
                let safe = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "_-*,=".contains(c));
                for m in b.capture.modules.iter().chain(&b.kernel.protected_modules).chain([&b.wifi.driver, &b.usb_gadget.udc_module]) {
                    assert!(safe(m), "{id}: module name {m:?}");
                }
                for o in &b.install.overlays {
                    assert!(safe(o), "{id}: overlay {o:?}");
                }
                assert!(
                    !b.name.contains(['\'', '"', '$', '`', '\\']) && !b.usb_gadget.port.contains(['\'', '"', '$', '`', '\\']),
                    "{id}: quoting"
                );
            }
        }
        assert_eq!(dirs, all().len(), "every embedded manifest sits in boards/<vendor>/<board>/");
        assert!(by_id(GENERIC).is_some());
    }

    /// `fixtures/model` is the real `/proc/device-tree/model` of the board:
    /// detection must pick that board and no other.
    #[test]
    fn fixtures_detect_their_own_board() {
        let mut checked = 0;
        for b in all() {
            let Ok(model) = std::fs::read_to_string(format!("{DIR}/{}/fixtures/model", b.id)) else { continue };
            checked += 1;
            let got = detect(&Facts { model: model.trim().into(), dmi: None });
            assert_eq!(got.id, b.id, "model {:?}", model.trim());
        }
        assert!(checked >= 6);
    }

    #[test]
    fn pcs_and_unknown_machines() {
        let pc = detect(&Facts { model: String::new(), dmi: Some("ASUS System Product Name".into()) });
        assert_eq!(pc.id, "generic/x86-64");
        assert_eq!(detect(&Facts::default()).id, GENERIC, "nothing known: the fallback");
        assert_eq!(detect(&Facts { model: "Banana Pi BPI-F3".into(), dmi: None }).id, GENERIC, "an unlisted board");
        // A Pi without its own directory gets the common Pi profile, not another model's.
        assert_eq!(detect(&Facts { model: "Raspberry Pi 6 Model B".into(), dmi: None }).id, "raspberrypi/other");
        assert_eq!(
            detect(&Facts { model: "Raspberry Pi Zero Rev 1.3".into(), dmi: None }).id,
            "raspberrypi/other",
            "a Zero without Wi-Fi is not a Zero W"
        );
    }

    #[test]
    fn installer_variables() {
        let e = env(by_id("raspberrypi/zero-w").unwrap());
        assert!(e.contains("TAPKVM_BOARD_ID='raspberrypi/zero-w'\n"));
        assert!(e.contains("TAPKVM_BOARD_BOOT_CONFIG='rpi-config-txt'\n"));
        assert!(e.contains("TAPKVM_BOARD_OVERLAYS='tc358743 tc358743-audio dwc2,dr_mode=peripheral'\n"));
        assert!(e.contains("TAPKVM_BOARD_USB_GADGET=1\n") && e.contains("TAPKVM_BOARD_GPU_MEM=128\n"));
        let g = env(by_id(GENERIC).unwrap());
        assert!(g.contains("TAPKVM_BOARD_BOOT_CONFIG='none'\n") && g.contains("TAPKVM_BOARD_USB_GADGET=0\n"));
        // Every line is KEY='value' or KEY=digits: safe to `eval` in the installer.
        for l in e.lines().chain(g.lines()) {
            let (k, v) = l.split_once('=').unwrap();
            assert!(k.chars().all(|c| c.is_ascii_uppercase() || c == '_'));
            assert!(
                v.chars().all(|c| c.is_ascii_digit()) || (v.starts_with('\'') && v.ends_with('\'') && !v[1..v.len() - 1].contains('\'')),
                "{l}"
            );
        }
    }
}
