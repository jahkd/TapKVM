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

pub mod bootcfg;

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
    /// `tested` (on real hardware) or `from-docs` (from documentation; `untested` in files from before 1.6.0).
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
    /// Suggested header pins for power control (D134). Shown in the admin
    /// page ("Use board defaults"); never used until the admin saves them.
    #[serde(default)]
    pub gpio: Gpio,
    /// The header UART for a keyboard/mouse adapter (D134), a suggestion.
    #[serde(default)]
    pub serial: Serial,
}

/// One suggested GPIO line: chip label (or gpiochipN), line, header pin.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GpioPin {
    pub chip: String,
    pub line: u32,
    /// Where it is on the header, e.g. "pin 11".
    #[serde(default)]
    pub pin: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Gpio {
    #[serde(default)]
    pub power_button: Option<GpioPin>,
    #[serde(default)]
    pub reset_button: Option<GpioPin>,
    #[serde(default)]
    pub power_led: Option<GpioPin>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Serial {
    /// e.g. /dev/ttyS2 ("" = none suggested).
    #[serde(default)]
    pub uart: String,
    /// e.g. "pins 8 (TX) and 10 (RX)".
    #[serde(default)]
    pub pins: String,
    /// What has to be done first, e.g. "enable the uart6-m1 overlay".
    #[serde(default)]
    pub note: String,
    /// The voltage of these pins when it is not 3.3 V: "1.8 V". Empty = 3.3 V.
    #[serde(default)]
    pub level: String,
    /// Boot settings that give this port to an adapter (`setup-pi.sh --serial-adapter`, D195).
    #[serde(default)]
    pub boot: Vec<String>,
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
    /// The chip encodes the main stream and the light one at the same time with much room
    /// left. Only with a source for the chip (`pipeline/second.rs`).
    #[serde(default)]
    pub second_stream: bool,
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
    /// `rpi-config-txt`: the model filter (`pi0`, `pi4`) that the USB device-mode overlay goes
    /// under, so that the card is safe in a Raspberry Pi whose network needs that port as a host.
    #[serde(default)]
    pub usb_section: String,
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

/// How many values in a profile's file are marked FROM-DOCS (taken from
/// documentation, not seen on the board; D134, D136).
pub fn unverified(id: &str) -> usize {
    Files::get(&format!("{id}/board.toml")).map(|f| String::from_utf8_lossy(&f.data).matches("FROM-DOCS").count()).unwrap_or(0)
}

/// For the page: where the settings of this board come from, and how many are not confirmed.
pub fn status_text(b: &Board) -> String {
    match (b.status.as_str(), unverified(&b.id)) {
        ("tested", _) => "tested on this board".into(),
        (_, 0) => "settings from the board's documentation".into(),
        (_, n) => format!("settings from the board's documentation, {n} not confirmed on the board"),
    }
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
    /// The kernel's machine name (`uname -m`: armv6l, armv7l, aarch64,
    /// x86_64, riscv64…); empty = unknown, then every profile may match.
    pub arch: String,
}

/// Does a profile's `arch` list allow this machine (D134)? An empty list or
/// an unknown machine allows it. `armv8l` (a 32-bit system on a 64-bit CPU)
/// counts as `armv7l`.
pub fn arch_allows(list: &[String], machine: &str) -> bool {
    let m = if machine == "armv8l" { "armv7l" } else { machine };
    list.is_empty() || m.is_empty() || list.iter().any(|a| a == m)
}

impl Facts {
    pub fn read() -> Self {
        Self::read_in(std::path::Path::new("/"))
    }
    /// The facts under `root` (`/` on the machine; a temporary tree in tests).
    pub fn read_in(root: &std::path::Path) -> Self {
        let read = |p: &str| std::fs::read_to_string(root.join(p)).ok().map(|s| s.trim_end_matches('\0').trim().to_string());
        let dmi = match (read("sys/class/dmi/id/sys_vendor"), read("sys/class/dmi/id/product_name")) {
            (None, None) => None,
            (v, p) => Some(format!("{} {}", v.unwrap_or_default(), p.unwrap_or_default())),
        };
        Facts { model: read("proc/device-tree/model").unwrap_or_default(), dmi, arch: machine() }
    }
}

/// Pick the profile for a machine. The longest matching pattern wins, so
/// "Raspberry Pi Zero 2 W" beats a board that only says "Raspberry Pi".
/// `uname -m` of this machine.
pub fn machine() -> String {
    #[cfg(unix)]
    {
        // SAFETY: uname fills the struct; the field is NUL-terminated.
        let mut u: libc::utsname = unsafe { std::mem::zeroed() };
        if unsafe { libc::uname(&mut u) } == 0 {
            let b: Vec<u8> = u.machine.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
            return String::from_utf8_lossy(&b).into_owned();
        }
    }
    String::new()
}

pub fn detect(f: &Facts) -> &'static Board {
    let mut best: Option<(usize, &Board)> = None;
    // A profile for another CPU never matches (D134): an ARM board booting
    // UEFI has DMI data too, and must not get the PC profile.
    for b in all().iter().filter(|b| arch_allows(&b.arch, &f.arch)) {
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

/// Where the board profile in use came from (audit C1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    /// `TAPKVM_BOARD=vendor/board` for this process (a one-off, e.g. a test).
    Environment,
    /// `[board] id` in config.toml: the installer and every service agree.
    Config,
    /// The device-tree model or DMI data matched a profile.
    Detected,
}

impl Chosen {
    pub fn as_str(self) -> &'static str {
        match self {
            Chosen::Environment => "environment",
            Chosen::Config => "config",
            Chosen::Detected => "detected",
        }
    }
}

/// `[board] id` from config.toml text; `None` for "auto", empty, missing or
/// a file that doesn't parse.
pub fn configured_id(config_text: &str) -> Option<String> {
    let v: toml::Table = config_text.parse().ok()?;
    let id = v.get("board")?.get("id")?.as_str()?.trim();
    (!id.is_empty() && id != "auto").then(|| id.to_string())
}

/// The profile to use: `env` (TAPKVM_BOARD), then `configured` (config.toml),
/// then detection. An id with no profile is skipped with a warning.
pub fn choose(env: Option<&str>, configured: Option<&str>, facts: &Facts) -> (&'static Board, Chosen) {
    for (id, how, from) in [(env, Chosen::Environment, "TAPKVM_BOARD"), (configured, Chosen::Config, "[board] id in config.toml")] {
        if let Some(id) = id.filter(|i| !i.is_empty()) {
            match by_id(id) {
                Some(b) => return (b, how),
                None => tracing::warn!("{from} = {id}: no such board profile. Trying the next source"),
            }
        }
    }
    (detect(facts), Chosen::Detected)
}

/// config.toml text with `[board] id` set (`auto` = detect); every other line
/// and comment is kept. Refuses an id with no profile.
pub fn with_board_id(text: &str, id: &str) -> anyhow::Result<String> {
    anyhow::ensure!(id == "auto" || by_id(id).is_some(), "no board profile {id}. See `tapkvm-server board list`");
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    if !doc.contains_table("board") {
        let mut t = toml_edit::Table::new();
        t.decor_mut().set_prefix(
            "\n# Board profile (boards/): \"auto\" detects it. Set it with `sudo tapkvm-server board set <vendor/board|auto>`.\n",
        );
        doc.insert("board", toml_edit::Item::Table(t));
    }
    doc["board"]["id"] = toml_edit::value(id);
    Ok(doc.to_string())
}

/// The profile of the machine this process runs on, and where it came from
/// ([`choose`]: TAPKVM_BOARD, config.toml, detection). Read once.
pub fn current_with_source() -> (&'static Board, Chosen) {
    static CUR: OnceLock<(&'static Board, Chosen)> = OnceLock::new();
    *CUR.get_or_init(|| {
        let env = std::env::var("TAPKVM_BOARD").ok();
        let configured = std::fs::read_to_string(crate::config::config_path_or_default()).ok().and_then(|t| configured_id(&t));
        choose(env.as_deref(), configured.as_deref(), &Facts::read())
    })
}

/// The profile of the machine this process runs on ([`current_with_source`]).
pub fn current() -> &'static Board {
    current_with_source().0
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
        ("TAPKVM_BOARD_SERIAL", q(&if b.serial.uart.is_empty() { String::new() } else { format!("{}, {}", b.serial.uart, b.serial.pins) })),
        ("TAPKVM_BOARD_ADAPTER", q(&crate::kvm::adapter_advice(b))),
        ("TAPKVM_BOARD_SERIAL_SETUP", if b.serial.boot.is_empty() { "0".into() } else { "1".into() }),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={v}\n"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Audit C1: the board can be set in config.toml, so the installer and
    /// every service use the same one. A one-off TAPKVM_BOARD still wins, an
    /// unknown or "auto" id detects, and the caller learns which it was.
    #[test]
    fn the_board_choice_comes_from_the_environment_the_config_or_detection() {
        let pi = Facts { model: "Raspberry Pi Zero 2 W Rev 1.0".into(), dmi: None, arch: "armv7l".into() };
        let cfg = "[server]\nport = 1\n\n[board]\nid = \"raspberrypi/pi-4\"\n";
        assert_eq!(configured_id(cfg).as_deref(), Some("raspberrypi/pi-4"));
        assert_eq!(configured_id("[board]\nid = \"auto\"\n"), None);
        assert_eq!(configured_id("[board]\nid = \"\"\n"), None);
        assert_eq!(configured_id("[server]\n"), None);
        assert_eq!(configured_id("not toml ["), None);
        let (b, how) = choose(None, None, &pi);
        assert_eq!((b.id.as_str(), how), ("raspberrypi/zero-2-w", Chosen::Detected));
        let (b, how) = choose(None, Some("raspberrypi/pi-4"), &pi);
        assert_eq!((b.id.as_str(), how), ("raspberrypi/pi-4", Chosen::Config));
        let (b, how) = choose(Some("raspberrypi/pi-3"), Some("raspberrypi/pi-4"), &pi);
        assert_eq!((b.id.as_str(), how), ("raspberrypi/pi-3", Chosen::Environment));
        // A wrong id falls through to the next source, never to a crash.
        let (b, how) = choose(Some("no/such"), Some("no/such-either"), &pi);
        assert_eq!((b.id.as_str(), how), ("raspberrypi/zero-2-w", Chosen::Detected));
        assert_eq!(Chosen::Config.as_str(), "config");
        // `board set` keeps every other line and comment.
        let text = "# my box\n[server]\nport = 1 # https\n";
        let set = with_board_id(text, "raspberrypi/pi-4").unwrap();
        assert!(set.starts_with("# my box\n[server]\nport = 1 # https\n"), "{set}");
        assert_eq!(configured_id(&set).as_deref(), Some("raspberrypi/pi-4"));
        assert_eq!(configured_id(&with_board_id(&set, "auto").unwrap()), None);
        assert!(with_board_id(text, "no/such").is_err());
        // The variables the installer reads name where the choice came from.
        assert!(env(b).contains("TAPKVM_BOARD_ID="));
    }

    #[test]
    fn facts_are_read_under_any_root() {
        let d = crate::testtmp::dir("board-facts");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("proc/device-tree")).unwrap();
        std::fs::write(d.join("proc/device-tree/model"), "Raspberry Pi Zero 2 W Rev 1.0\0").unwrap();
        let f = Facts::read_in(&d);
        assert_eq!((f.model.as_str(), f.dmi.as_deref()), ("Raspberry Pi Zero 2 W Rev 1.0", None));
        std::fs::create_dir_all(d.join("sys/class/dmi/id")).unwrap();
        std::fs::write(d.join("sys/class/dmi/id/product_name"), "NUC\n").unwrap();
        assert_eq!(Facts::read_in(&d).dmi.as_deref(), Some(" NUC"));
        let _ = std::fs::remove_dir_all(&d);
    }

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../boards");

    /// Every board directory has a manifest that parses, says where it lives,
    /// and uses only values the code understands.
    /// D136: a profile marked tested has nothing FROM-DOCS in it, and the page
    /// says which profiles are not tested.
    #[test]
    fn tested_profiles_carry_no_unverified_values() {
        let mut from_docs = 0;
        for b in all() {
            assert!(["tested", "from-docs"].contains(&b.status.as_str()), "{}: status {}", b.id, b.status);
            if b.status == "tested" {
                assert_eq!(unverified(&b.id), 0, "{} is marked tested but has FROM-DOCS values", b.id);
                assert_eq!(status_text(b), "tested on this board");
            } else {
                from_docs += 1;
                let t = status_text(b);
                assert!(t.contains("documentation") && !t.contains("untested") && !t.contains("FROM-DOCS"), "{}: {t}", b.id);
                assert_eq!(t.contains("not confirmed"), unverified(&b.id) > 0, "{}: {t}", b.id);
            }
        }
        assert!(from_docs >= 20, "most profiles are from documentation; the page must say so");
        assert!(unverified("xunlong/orangepi-5") > 0, "research boards carry FROM-DOCS marks");
    }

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
                assert!(["tested", "from-docs"].contains(&b.status.as_str()), "{id}: status");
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
                // Overlays: the boot-config writer's own rule (extlinux names .dtbo paths, audit C2).
                for o in &b.install.overlays {
                    assert!(
                        bootcfg::apply(&b.install, &bootcfg::Options { csi_port: "cam1".into(), usb_gadget: true, serial: vec![] }, "")
                            .is_ok()
                            || b.install.boot_config == "none",
                        "{id}: overlay {o:?}"
                    );
                    assert!(b.install.boot_config == "extlinux" || safe(o), "{id}: overlay {o:?}");
                }
                // D134: suggested pins must be usable as they are.
                let pins: Vec<&GpioPin> = [&b.gpio.power_button, &b.gpio.reset_button, &b.gpio.power_led].into_iter().flatten().collect();
                for g in &pins {
                    assert!(crate::netd_gpio::valid_chip_ref(&g.chip) && g.line <= crate::netd_gpio::MAX_LINE, "{id}: gpio {g:?}");
                    assert!(!g.pin.contains(['\'', '"', '$', '`', '\\', '<']), "{id}: gpio pin text");
                }
                for (i, a) in pins.iter().enumerate() {
                    assert!(!pins[i + 1..].iter().any(|b| b.chip == a.chip && b.line == a.line), "{id}: one line suggested twice");
                }
                assert!(["", "1.8 V"].contains(&b.serial.level.as_str()), "{id}: serial.level {:?} (empty = 3.3 V)", b.serial.level);
                assert!(b.serial.level.is_empty() || !b.serial.uart.is_empty(), "{id}: a level without a port");
                if !b.serial.uart.is_empty() {
                    assert!(crate::kvm::adapter::valid_port(&b.serial.uart), "{id}: serial.uart {:?}", b.serial.uart);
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
            let got = detect(&Facts { model: model.trim().into(), dmi: None, arch: String::new() });
            assert_eq!(got.id, b.id, "model {:?}", model.trim());
        }
        assert!(checked >= 6);
    }

    /// Stronger than the above: on each fixture the board's own profile wins
    /// by a strictly higher score than every other profile for that CPU, so
    /// the result never depends on the order profiles are listed in; and every
    /// board profile except the generic and PC ones has a fixture.
    #[test]
    fn each_fixture_is_won_outright_by_its_own_profile() {
        let score = |b: &Board, model: &str| {
            b.matcher.model.iter().filter(|m| !m.is_empty() && model.contains(m.as_str())).map(|m| m.len() + 1).max()
        };
        for b in all() {
            let Ok(model) = std::fs::read_to_string(format!("{DIR}/{}/fixtures/model", b.id)) else {
                assert!(b.matcher.model.is_empty(), "{} matches device-tree models but has no fixtures/model", b.id);
                continue;
            };
            let model = model.trim();
            let own = score(b, model).unwrap_or_else(|| panic!("{}: its own fixture doesn't match it", b.id));
            for o in all()
                .iter()
                .filter(|o| o.id != b.id && (b.arch.is_empty() || o.arch.is_empty() || o.arch.iter().any(|a| b.arch.contains(a))))
            {
                if let Some(s) = score(o, model) {
                    assert!(s < own, "{model:?}: {} scores {s}, as much as its own {} ({own})", o.id, b.id);
                }
            }
        }
    }

    /// The names are the `model` texts of the kernel's device trees. A name that contains the
    /// name of a smaller board got that board's profile: an Orange Pi 5 Ultra has an HDMI input,
    /// and it was taken for an Orange Pi 5, which has none.
    #[test]
    fn a_board_never_gets_the_profile_of_a_board_with_a_similar_name() {
        let of = |m: &str| detect(&Facts { model: m.into(), dmi: None, arch: "aarch64".into() });
        for m in [
            "Xunlong Orange Pi 5 Plus",
            "Xunlong Orange Pi 5 Ultra",
            "Radxa ROCK 5B",
            "Radxa ROCK 5B+",
            "Radxa ROCK 5T",
            "Radxa ROCK 5 ITX",
            "FriendlyElec CM3588 NAS",
        ] {
            assert_eq!(of(m).capture.backend, "hdmirx", "{m} has an HDMI input, and its profile is {}", of(m).id);
        }
        for m in [
            "Xunlong Orange Pi 5",
            "Xunlong Orange Pi 5B",
            "Xunlong Orange Pi 5 Max",
            "Xunlong Orange Pi 5 Pro",
            "Radxa ROCK 5A",
            "Radxa ROCK 5C",
        ] {
            assert_eq!(of(m).capture.backend, "uvc", "{m} has no HDMI input, and its profile is {}", of(m).id);
        }
        for (m, not) in [("Khadas VIM3L", "khadas/vim3"), ("Xunlong Orange Pi 5 Max", "xunlong/orangepi-5")] {
            assert_ne!(of(m).id, not, "{m}");
        }
    }

    #[test]
    fn pcs_and_unknown_machines() {
        let pc = detect(&Facts { model: String::new(), dmi: Some("ASUS System Product Name".into()), arch: String::new() });
        assert_eq!(pc.id, "generic/x86-64");
        assert_eq!(detect(&Facts::default()).id, GENERIC, "nothing known: the fallback");
        // D134: an ARM board with UEFI firmware has DMI data but is no PC.
        let uefi = Facts { model: String::new(), dmi: Some("Radxa ROCK 5B".into()), arch: "aarch64".into() };
        assert_ne!(detect(&uefi).id, "generic/x86-64");
        let pc = Facts { model: String::new(), dmi: Some("Some PC".into()), arch: "x86_64".into() };
        assert_eq!(detect(&pc).id, "generic/x86-64");
        // A 32-bit system on a Pi 3 reports armv8l: still the Pi 3.
        let pi3 = Facts { model: "Raspberry Pi 3 Model B Rev 1.2".into(), dmi: None, arch: "armv8l".into() };
        assert_eq!(detect(&pi3).id, "raspberrypi/pi-3");
        // A profile for one CPU type never matches a system of another.
        assert!(!arch_allows(&["riscv64".to_string()], "aarch64"));
        // D194: no profile is for ARMv6.
        assert!(all().iter().all(|b| b.arch.iter().all(|a| a != "armv6l")));
        assert!(arch_allows(&[], "riscv64") && arch_allows(&["x86_64".to_string()], ""));
        assert_eq!(detect(&Facts { model: "Pine64 Star64".into(), dmi: None, arch: String::new() }).id, GENERIC, "an unlisted board");
        // A Pi without its own directory gets the common Pi profile, not another model's.
        assert_eq!(detect(&Facts { model: "Raspberry Pi 6 Model B".into(), dmi: None, arch: String::new() }).id, "raspberrypi/other");
        assert_eq!(
            detect(&Facts { model: "Raspberry Pi Zero Rev 1.3".into(), dmi: None, arch: String::new() }).id,
            "raspberrypi/other",
            "a Zero is not a Zero 2 W"
        );
    }

    #[test]
    fn installer_variables() {
        let e = env(by_id("raspberrypi/zero-2-w").unwrap());
        assert!(e.contains("TAPKVM_BOARD_ID='raspberrypi/zero-2-w'\n"));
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
