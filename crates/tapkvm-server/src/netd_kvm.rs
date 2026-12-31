//! USB keyboard/mouse gadget for remote control (D44): root side, run by tapkvm-netd.
//!
//! Any Linux board with a USB device-mode (OTG/peripheral) controller works:
//! the gadget is plain configfs and binds to whatever `/sys/class/udc` lists.
//! On a Pi Zero / Zero W / Zero 2 W that is the micro-USB **data** port
//! (`dtoverlay=dwc2,dr_mode=peripheral`, set by setup-pi.sh); on other boards
//! (Rockchip OTG ports on Radxa/Orange Pi, some RISC-V boards) the OTG port must
//! be in peripheral or OTG mode in the board's device tree. We create a
//! composite HID gadget with Linux configfs (`libcomposite`): a boot keyboard
//! (`/dev/hidg0`) and a mouse (`/dev/hidg1`), either **absolute** (tablet-style,
//! clicks land where you point) or **relative** (plain boot mouse, for hosts
//! that ignore absolute pointers). The server (user `tapkvm`) writes the reports.
//!
//! The gadget is described as a list of operations ([`plan`]) so the exact
//! configfs layout is unit-tested without root or hardware.

#[cfg(unix)]
use crate::kvm::MouseMode;
#[cfg(unix)]
use serde_json::{Value, json};
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

pub const GADGET_ROOT: &str = "/sys/kernel/config/usb_gadget";
pub const GADGET: &str = "tapkvm";
#[cfg(unix)]
const UDC_DIR: &str = "/sys/class/udc";

#[cfg(unix)]
/// The report descriptors (boot keyboard, relative mouse, absolute pointer)
/// live in `tapkvm-hid-proto`, shared with the HID bridge firmware (D72).
pub use tapkvm_hid_proto::{BOOT_KEYBOARD_DESC, KEYBOARD_DESC, MOUSE_ABS_DESC, MOUSE_REL_DESC, POINTERS_DESC};

#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Mkdir(PathBuf),
    Write(PathBuf, Vec<u8>),
    /// Like `Write`, but a missing attribute (older kernel) is not an error.
    TryWrite(PathBuf, Vec<u8>),
    Symlink {
        target: PathBuf,
        link: PathBuf,
    },
}

#[cfg(unix)]
/// How the gadget presents itself on the USB bus (settings `kvm.usb_speed`,
/// `kvm.usb_power`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbOpts {
    pub speed: UsbSpeed,
    /// The board runs from this cable (no separate supply): "bus-powered".
    pub bus_powered: bool,
    /// Current to request from the host, mA (USB limit: 500 at full/high
    /// speed, 900 at super speed; clamped).
    pub max_ma: u16,
    /// The device for a computer (`kvm.usb_layout`, D246).
    pub computer: bool,
}

#[cfg(unix)]
impl Default for UsbOpts {
    fn default() -> Self {
        Self { speed: UsbSpeed::Full, bus_powered: false, max_ma: 100, computer: false }
    }
}

/// USB link speed of the gadget (`kvm.usb_speed`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsbSpeed {
    /// 12 Mbit/s (USB 1.1), like real keyboards: the default, most tolerant
    /// of cables.
    #[default]
    Full,
    /// 480 Mbit/s (USB 2.0).
    High,
    /// 5 Gbit/s (USB 3), only on OTG ports that support it (some RK3588 USB-C).
    Super,
}

impl UsbSpeed {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "full" => Some(Self::Full),
            "high" => Some(Self::High),
            "super" => Some(Self::Super),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::High => "high",
            Self::Super => "super",
        }
    }
    #[cfg(unix)]
    /// configfs `max_speed` value.
    fn configfs(self) -> &'static str {
        match self {
            Self::Full => "full-speed",
            Self::High => "high-speed",
            Self::Super => "super-speed",
        }
    }
    #[cfg(unix)]
    /// Most current a device may request at this speed (USB 2.0: 500 mA,
    /// USB 3: 900 mA).
    pub fn max_ma(self) -> u16 {
        if self == Self::Super { 900 } else { 500 }
    }
}

/// configfs operations (relative to the gadget directory) that create the
/// keyboard + mouse gadget. The final `UDC` write binds it to the port.
#[cfg(test)]
pub fn plan(mode: MouseMode, serial: &str, usb: UsbOpts) -> Vec<Op> {
    plan_with(mode, serial, usb, false)
}

#[cfg(unix)]
/// [`plan`], plus an empty removable USB drive for virtual media when `media` (D74).
pub fn plan_with(mode: MouseMode, serial: &str, usb: UsbOpts, media: bool) -> Vec<Op> {
    use Op::*;
    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }
    let w = |path: &str, v: &str| Write(PathBuf::from(path), v.as_bytes().to_vec());
    let (mouse_desc, mouse_len, mouse_proto, mouse_sub) = match mode {
        // Both mice and the media keys on one interface; each report has its number.
        _ if usb.computer => (POINTERS_DESC, "7", "0", "0"),
        MouseMode::Absolute => (MOUSE_ABS_DESC, "6", "0", "0"),
        MouseMode::Relative => (MOUSE_REL_DESC, "4", "2", "1"),
    };
    let mut ops = vec![
        // Linux Foundation "Multifunction Composite Gadget".
        w("idVendor", "0x1d6b"),
        w("idProduct", "0x0104"),
        w("bcdDevice", if usb.computer { "0x0200" } else { "0x0100" }),
        w("bcdUSB", "0x0200"),
        // Full speed (12 Mbit/s), like real keyboards and mice. At high speed
        // (480 Mbit/s, the Zero's default) a host reset the link every few
        // seconds to a minute through an ordinary cable on the first real test
        // (kernel: "End Point Request ERROR: -108", new address each time);
        // full speed is far more tolerant of cables, adapters and hubs, and HID
        // needs only a few bytes every few milliseconds. High speed stays
        // available as a setting (kvm.usb_speed). Kernels without the attribute
        // keep their default.
        TryWrite(p("max_speed"), usb.speed.configfs().as_bytes().to_vec()),
        Mkdir(p("strings/0x409")),
        w("strings/0x409/manufacturer", "TapKVM"),
        w("strings/0x409/product", "TapKVM keyboard and mouse"),
        w("strings/0x409/serialnumber", serial),
        Mkdir(p("configs/c.1/strings/0x409")),
        w("configs/c.1/strings/0x409/configuration", "Keyboard + mouse"),
        // A Zero W with the C790, encoding and Wi-Fi draws ~300–450 mA; the
        // host must budget that when it powers the Zero. bmAttributes: bit 7
        // is always set, bit 6 = self-powered.
        Write(p("configs/c.1/MaxPower"), usb.max_ma.clamp(2, usb.speed.max_ma()).to_string().into_bytes()),
        w("configs/c.1/bmAttributes", if usb.bus_powered { "0x80" } else { "0xc0" }),
        Mkdir(p("functions/hid.usb0")),
        w("functions/hid.usb0/protocol", "1"),
        w("functions/hid.usb0/subclass", "1"),
        w("functions/hid.usb0/report_length", "8"),
        // Poll every 1 ms instead of the default (about 10 ms at full speed): a
        // pointer that keeps up with the hand. Kernels without the
        // attribute keep their default.
        TryWrite(p("functions/hid.usb0/interval"), b"1".to_vec()),
        Write(p("functions/hid.usb0/report_desc"), if usb.computer { BOOT_KEYBOARD_DESC } else { KEYBOARD_DESC }.to_vec()),
        Mkdir(p("functions/hid.usb1")),
        w("functions/hid.usb1/protocol", mouse_proto),
        w("functions/hid.usb1/subclass", mouse_sub),
        w("functions/hid.usb1/report_length", mouse_len),
        TryWrite(p("functions/hid.usb1/interval"), b"1".to_vec()),
        Write(p("functions/hid.usb1/report_desc"), mouse_desc.to_vec()),
        Symlink { target: p("functions/hid.usb0"), link: p("configs/c.1/hid.usb0") },
        Symlink { target: p("functions/hid.usb1"), link: p("configs/c.1/hid.usb1") },
    ];
    if media {
        // A removable drive with nothing in it. Removable is what lets a
        // medium be put in and taken out while the source is running; the
        // CD-ROM and read-only switches are set at insert time.
        let f = format!("functions/{}", crate::kvm::media::FUNCTION);
        ops.extend([
            Mkdir(p(&f)),
            w(&format!("{f}/stall"), "1"),
            w(&format!("{f}/lun.0/removable"), "1"),
            w(&format!("{f}/lun.0/ro"), "1"),
            w(&format!("{f}/lun.0/cdrom"), "0"),
            TryWrite(p(&format!("{f}/lun.0/nofua")), b"1".to_vec()),
            // Vendor (8), product (16), revision (4) as the source lists the drive.
            TryWrite(p(&format!("{f}/lun.0/inquiry_string")), b"TapKVM  Virtual media   0001".to_vec()),
            Symlink { target: p(&f), link: p(&format!("configs/c.1/{}", crate::kvm::media::FUNCTION)) },
        ]);
    }
    ops
}

#[cfg(unix)]
/// Put an image behind the virtual drive, or take it out (`image` = `None`).
/// The caller (the root helper) has already checked and opened the image
/// ([`crate::kvm::media::check_image`]); the `&str` is its name for messages.
/// The CD-ROM and read-only switches can only change while the drive is
/// empty, so this always ejects first.
///
/// The drive gets `/proc/self/fd/N`, the open file, never the name (1.2.0
/// audit). The kernel opens the path in the context of this process, so the
/// magic link gives the same file that was checked. The kernel then keeps its
/// own reference to that file, so the caller can close its descriptor after
/// this returns.
pub fn media_set(gadget_dir: &Path, image: Option<(&std::fs::File, &str)>, cdrom: bool, read_only: bool) -> anyhow::Result<()> {
    use std::os::fd::AsRawFd;
    let lun = gadget_dir.join("functions").join(crate::kvm::media::FUNCTION).join("lun.0");
    anyhow::ensure!(
        lun.join("file").exists(),
        "virtual media is not turned on (Settings → Remote control), or this board has no USB device port"
    );
    if std::fs::write(lun.join("file"), b"\n").is_err() {
        // The source locked the tray (it has the medium mounted): pull it anyway.
        std::fs::write(lun.join("forced_eject"), b"1\n")
            .map_err(|e| anyhow::anyhow!("the source is using the medium and it cannot be ejected: {e}"))?;
    }
    let Some((image, name)) = image else { return Ok(()) };
    // A CD-ROM is read-only by nature.
    std::fs::write(lun.join("cdrom"), if cdrom { b"1\n" } else { b"0\n" })?;
    std::fs::write(lun.join("ro"), if cdrom || read_only { b"1\n" } else { b"0\n" })?;
    std::fs::write(lun.join("file"), format!("/proc/self/fd/{}\n", image.as_raw_fd()))
        .map_err(|e| anyhow::anyhow!("the kernel refused {name}: {e}"))
}

#[cfg(unix)]
/// Execute a plan under `gadget_dir` (created first).
pub fn execute(gadget_dir: &Path, ops: &[Op]) -> anyhow::Result<()> {
    use anyhow::Context;
    std::fs::create_dir_all(gadget_dir).with_context(|| format!("create {}", gadget_dir.display()))?;
    for op in ops {
        match op {
            Op::Mkdir(d) => std::fs::create_dir_all(gadget_dir.join(d)).with_context(|| format!("mkdir {}", d.display()))?,
            Op::Write(f, v) => std::fs::write(gadget_dir.join(f), v).with_context(|| format!("write {}", f.display()))?,
            Op::TryWrite(f, v) => {
                let _ = std::fs::write(gadget_dir.join(f), v);
            }
            #[cfg(unix)]
            Op::Symlink { target, link } => {
                let l = gadget_dir.join(link);
                if l.symlink_metadata().is_err() {
                    std::os::unix::fs::symlink(gadget_dir.join(target), &l).with_context(|| format!("link {}", link.display()))?;
                }
            }
            #[cfg(not(unix))]
            Op::Symlink { .. } => anyhow::bail!("not supported here"),
        }
    }
    Ok(())
}

#[cfg(unix)]
/// Remove the gadget (configfs needs unbind, unlink and rmdir in this order).
/// Best effort; returns the steps that failed.
pub fn teardown(gadget_dir: &Path) -> Vec<String> {
    let mut errs = vec![];
    if !gadget_dir.exists() {
        return errs;
    }
    let _ = std::fs::write(gadget_dir.join("UDC"), b"\n");
    let rm = |p: PathBuf, errs: &mut Vec<String>, dir: bool| {
        if p.symlink_metadata().is_ok() {
            let r = if dir { std::fs::remove_dir(&p) } else { std::fs::remove_file(&p) };
            if let Err(e) = r {
                errs.push(format!("{}: {e}", p.display()));
            }
        }
    };
    for f in ["hid.usb0", "hid.usb1", crate::kvm::media::FUNCTION] {
        rm(gadget_dir.join("configs/c.1").join(f), &mut errs, false);
    }
    rm(gadget_dir.join("configs/c.1/strings/0x409"), &mut errs, true);
    rm(gadget_dir.join("configs/c.1"), &mut errs, true);
    for f in ["hid.usb0", "hid.usb1", crate::kvm::media::FUNCTION] {
        rm(gadget_dir.join("functions").join(f), &mut errs, true);
    }
    rm(gadget_dir.join("strings/0x409"), &mut errs, true);
    rm(gadget_dir.to_path_buf(), &mut errs, true);
    errs
}

#[cfg(unix)]
/// The USB device controller to bind to: the board file's `udc` when it is
/// present (boards with several, external audit PORT-4), otherwise the first.
pub fn udc_name(udc_dir: &Path, preferred: &str) -> Option<String> {
    let mut v: Vec<String> = std::fs::read_dir(udc_dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    if !preferred.is_empty() && v.iter().any(|n| n == preferred) {
        return Some(preferred.to_string());
    }
    v.into_iter().next()
}

#[cfg(unix)]
/// Why there is no controller, from this board's own file (boards/*/board.toml).
fn no_udc(g: &crate::board::UsbGadget, board: &str) -> String {
    let base = "no USB device-mode (OTG) port is enabled";
    if !g.supported {
        return format!(
            "{base}: {board} has no USB port that can act as a keyboard/mouse (its board file says so). Use an external adapter (docs/HARDWARE.md)"
        );
    }
    let port = if g.port.is_empty() { "its OTG port".to_string() } else { format!("its {} port", g.port) };
    format!(
        "{base} on {board}: plug the source into {port}, make sure the installer enabled device mode ({}), and reboot (docs/HARDWARE.md)",
        if g.udc_module.is_empty() { "the board's OTG setting".to_string() } else { format!("module {}", g.udc_module) }
    )
}

#[cfg(unix)]
/// A system path, under a test's root (`netd_tools::host`) when there is one.
fn sys_path(p: &str) -> PathBuf {
    #[cfg(unix)]
    return crate::netd_tools::host::path(p);
    #[cfg(not(unix))]
    PathBuf::from(p)
}

#[cfg(unix)]
/// Create (or remove) the gadget. Called by tapkvm-netd as root.
pub async fn apply(enable: bool, mode: MouseMode, usb: UsbOpts, media: bool) -> anyhow::Result<Value> {
    let dir = sys_path(GADGET_ROOT).join(GADGET);
    let errs = teardown(&dir);
    if !enable {
        return Ok(json!({ "enabled": false, "cleanup_errors": errs }));
    }
    #[cfg(unix)]
    let _ = crate::netd_tools::host::output("modprobe", &["libcomposite"], None).await;
    #[cfg(not(unix))]
    let _ = tokio::process::Command::new("modprobe").arg("libcomposite").output().await;
    anyhow::ensure!(sys_path(GADGET_ROOT).exists(), "USB gadget support (configfs/libcomposite) is not available on this kernel");
    let b = crate::board::current();
    let udc = udc_name(&sys_path(UDC_DIR), &b.usb_gadget.udc).ok_or_else(|| anyhow::anyhow!(no_udc(&b.usb_gadget, &b.name)))?;
    let serial = std::fs::read_to_string(sys_path("/proc/device-tree/serial-number"))
        .unwrap_or_default()
        .trim_matches(char::from(0))
        .trim()
        .to_string();
    execute(&dir, &plan_with(mode, if serial.is_empty() { "tapkvm" } else { &serial }, usb, media))?;
    std::fs::write(dir.join("UDC"), udc.as_bytes()).map_err(|e| anyhow::anyhow!("bind to {udc}: {e}"))?;
    // The /dev/hidgN nodes appear asynchronously; give them to the service's group (tapkvm).
    let mut devs = vec![];
    for _ in 0..30 {
        devs = ["/dev/hidg0", "/dev/hidg1"].into_iter().filter(|d| sys_path(d).exists()).collect();
        if devs.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for d in &devs {
        #[cfg(unix)]
        crate::netd::give_to_tapkvm(&sys_path(d).to_string_lossy());
    }
    let state = std::fs::read_to_string(sys_path(UDC_DIR).join(&udc).join("state")).unwrap_or_default().trim().to_string();
    let speed = std::fs::read_to_string(sys_path(UDC_DIR).join(&udc).join("current_speed")).unwrap_or_default().trim().to_string();
    Ok(
        json!({ "enabled": true, "media": media, "mode": mode.as_str(), "udc": udc, "devices": devs, "usb_state": state, "usb_speed": speed }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val(ops: &[Op], path: &str) -> Vec<u8> {
        ops.iter()
            .find_map(|o| match o {
                Op::Write(p, v) | Op::TryWrite(p, v) if p == Path::new(path) => Some(v.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no write to {path}"))
    }

    #[test]
    fn gadget_layout_for_both_mouse_modes() {
        let a = plan(MouseMode::Absolute, "abc123", UsbOpts::default());
        assert_eq!(val(&a, "functions/hid.usb0/report_length"), b"8");
        assert_eq!(val(&a, "functions/hid.usb0/protocol"), b"1", "boot keyboard");
        assert_eq!(val(&a, "functions/hid.usb1/report_length"), b"6");
        assert_eq!(val(&a, "functions/hid.usb1/report_desc"), MOUSE_ABS_DESC);
        assert_eq!(val(&a, "functions/hid.usb1/protocol"), b"0", "absolute pointer is not a boot mouse");
        assert_eq!(val(&a, "strings/0x409/serialnumber"), b"abc123");
        assert_eq!(val(&a, "max_speed"), b"full-speed", "full speed, like a real keyboard (link resets at high speed)");
        assert_eq!(val(&a, "configs/c.1/MaxPower"), b"100");
        assert_eq!(val(&a, "configs/c.1/bmAttributes"), b"0xc0", "self-powered");
        let b = plan(MouseMode::Relative, "x", UsbOpts { speed: UsbSpeed::High, bus_powered: true, max_ma: 500, computer: false });
        assert_eq!(val(&b, "max_speed"), b"high-speed");
        assert_eq!(val(&b, "configs/c.1/MaxPower"), b"500", "powered from the host: ask for 500 mA");
        // USB 2.0 caps a request at 500 mA, USB 3 at 900 mA.
        let c = plan(MouseMode::Relative, "x", UsbOpts { speed: UsbSpeed::Full, bus_powered: true, max_ma: 900, computer: false });
        assert_eq!(val(&c, "configs/c.1/MaxPower"), b"500");
        let d = plan(MouseMode::Relative, "x", UsbOpts { speed: UsbSpeed::Super, bus_powered: true, max_ma: 900, computer: false });
        assert_eq!(val(&d, "max_speed"), b"super-speed");
        assert_eq!(val(&d, "configs/c.1/MaxPower"), b"900");
        for s in ["full", "high", "super"] {
            assert_eq!(UsbSpeed::parse(s).unwrap().as_str(), s);
        }
        assert_eq!(val(&b, "configs/c.1/bmAttributes"), b"0x80", "bus-powered");
        let r = plan(MouseMode::Relative, "x", UsbOpts::default());
        assert_eq!(val(&r, "functions/hid.usb1/report_length"), b"4");
        assert_eq!(val(&r, "functions/hid.usb1/protocol"), b"2", "boot mouse");
        assert_eq!(val(&r, "functions/hid.usb1/report_desc"), MOUSE_REL_DESC);
        // Functions are created before they are linked into the configuration.
        let mk = a.iter().position(|o| *o == Op::Mkdir("functions/hid.usb1".into())).unwrap();
        let ln = a.iter().position(|o| matches!(o, Op::Symlink { link, .. } if link == Path::new("configs/c.1/hid.usb1"))).unwrap();
        assert!(mk < ln);
    }

    #[test]
    fn report_descriptors_are_balanced_and_match_report_sizes() {
        // For a computer: the same in both mouse modes, and the keyboard is still one for a BIOS.
        for mode in [MouseMode::Relative, MouseMode::Absolute] {
            let c = plan(mode, "x", UsbOpts { computer: true, ..Default::default() });
            assert_eq!(val(&c, "functions/hid.usb0/report_desc"), BOOT_KEYBOARD_DESC);
            assert_eq!((val(&c, "functions/hid.usb0/protocol"), val(&c, "functions/hid.usb0/subclass")), (b"1".to_vec(), b"1".to_vec()));
            assert_eq!(val(&c, "functions/hid.usb1/report_desc"), POINTERS_DESC);
            assert_eq!(val(&c, "functions/hid.usb1/report_length"), b"7", "the number and the absolute report");
            assert_eq!(val(&c, "bcdDevice"), b"0x0200", "another device for a source that remembers the first");
        }
        for (d, bits) in [(KEYBOARD_DESC, 64), (MOUSE_REL_DESC, 32), (MOUSE_ABS_DESC, 48)] {
            // Walk short items: count collections and input bits (size × count).
            let (mut i, mut depth, mut size, mut count, mut input_bits) = (0usize, 0i32, 0u32, 0u32, 0u32);
            while i < d.len() {
                let prefix = d[i];
                let n = match prefix & 3 {
                    3 => 4,
                    x => x as usize,
                };
                let mut v = 0u32;
                for k in 0..n {
                    v |= (d[i + 1 + k] as u32) << (8 * k);
                }
                match prefix & 0xfc {
                    0xa0 => depth += 1,
                    0xc0 => depth -= 1,
                    0x74 => size = v,
                    0x94 => count = v,
                    0x80 => input_bits += size * count,
                    _ => {}
                }
                i += 1 + n;
            }
            assert_eq!(depth, 0, "collections balanced");
            assert_eq!(input_bits, bits, "input report size");
        }
    }

    #[test]
    fn execute_and_teardown_on_a_plain_directory() {
        let d = crate::testtmp::dir("gadget");
        let _ = std::fs::remove_dir_all(&d);
        execute(&d, &plan(MouseMode::Relative, "s", UsbOpts::default())).unwrap();
        assert_eq!(std::fs::read(d.join("functions/hid.usb0/report_desc")).unwrap(), KEYBOARD_DESC);
        assert!(d.join("configs/c.1/hid.usb1").symlink_metadata().unwrap().file_type().is_symlink());
        // Running it again (e.g. after a mode change) doesn't fail on existing links.
        execute(&d, &plan(MouseMode::Relative, "s", UsbOpts::default())).unwrap();
        // On a normal filesystem the attribute files stay, so rmdir reports them;
        // on configfs they vanish with the directory. Links are always removed.
        let _ = teardown(&d);
        assert!(d.join("configs/c.1/hid.usb1").symlink_metadata().is_err());
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(udc_name(Path::new("/nonexistent"), ""), None);
        let d = crate::testtmp::dir("udc");
        let _ = std::fs::remove_dir_all(&d);
        for n in ["fe980000.usb", "a0000000.usb"] {
            std::fs::create_dir_all(d.join(n)).unwrap();
        }
        assert_eq!(udc_name(&d, "").as_deref(), Some("a0000000.usb"), "first by name");
        assert_eq!(udc_name(&d, "fe980000.usb").as_deref(), Some("fe980000.usb"), "the board's choice");
        assert_eq!(udc_name(&d, "missing.usb").as_deref(), Some("a0000000.usb"), "board's choice absent: first");
        let none = crate::board::UsbGadget::default();
        assert!(no_udc(&none, "Pi 3").contains("external adapter"));
        let pi4 = crate::board::UsbGadget { supported: true, port: "USB-C".into(), udc_module: "dwc2".into(), udc: String::new() };
        let m = no_udc(&pi4, "Pi 4");
        assert!(m.contains("USB-C") && m.contains("dwc2") && !m.contains("have none"), "{m}");
    }
}

/// The root helper checks the controller again itself (D142): no
/// `/sys/class/udc` entry → the no-controller message naming the board, and
/// nothing bound; with one → the gadget is bound to it.
#[cfg(all(test, unix))]
mod udc_probe_tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, get, machine, put};
    use crate::netd_tools::host::with;

    #[tokio::test]
    async fn the_helper_binds_only_to_a_controller_it_finds() {
        let (fk, _, root) = machine("kvm-udc", Script::new().on("modprobe", Ok("")));
        std::fs::create_dir_all(root.join("sys/kernel/config/usb_gadget")).unwrap();
        let e = with(fk.clone(), apply(true, MouseMode::Absolute, UsbOpts::default(), false)).await.unwrap_err().to_string();
        assert!(e.contains(&crate::board::current().name), "{e}");
        assert!(get(&root, "/sys/kernel/config/usb_gadget/tapkvm/UDC").is_empty(), "nothing bound");
        std::fs::create_dir_all(root.join("sys/class/udc/20980000.usb")).unwrap();
        put(&root, "/dev/hidg0", "");
        put(&root, "/dev/hidg1", "");
        let v = with(fk, apply(true, MouseMode::Absolute, UsbOpts::default(), false)).await.unwrap();
        assert_eq!(v["udc"], "20980000.usb", "{v}");
        assert_eq!(get(&root, "/sys/kernel/config/usb_gadget/tapkvm/UDC"), "20980000.usb");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;

    fn written(ops: &[Op], path: &str) -> Option<Vec<u8>> {
        ops.iter().find_map(|o| match o {
            Op::Write(p, v) | Op::TryWrite(p, v) if p == Path::new(path) => Some(v.clone()),
            _ => None,
        })
    }

    /// The drive is only in the gadget when asked for, starts empty and
    /// removable, and is linked into the configuration after keyboard and mouse.
    #[test]
    fn the_drive_is_optional_and_starts_empty() {
        let without = plan(MouseMode::Relative, "x", UsbOpts::default());
        assert!(without.iter().all(|o| !format!("{o:?}").contains("mass_storage")));
        let with = plan_with(MouseMode::Relative, "x", UsbOpts::default(), true);
        assert_eq!(with[..without.len()], without[..], "keyboard and mouse are set up exactly as before");
        assert_eq!(written(&with, "functions/mass_storage.usb0/lun.0/removable").unwrap(), b"1");
        assert_eq!(written(&with, "functions/mass_storage.usb0/lun.0/ro").unwrap(), b"1");
        assert!(written(&with, "functions/mass_storage.usb0/lun.0/file").is_none(), "nothing inserted at start");
        assert_eq!(written(&with, "functions/mass_storage.usb0/lun.0/inquiry_string").unwrap().len(), 28);
        assert!(matches!(with.last(), Some(Op::Symlink { link, .. }) if link == Path::new("configs/c.1/mass_storage.usb0")));
    }

    /// Insert and eject against a directory standing in for configfs.
    #[test]
    fn insert_and_eject() {
        let g = crate::testtmp::dir("gadget-media");
        let _ = std::fs::remove_dir_all(&g);
        let lun = g.join("functions/mass_storage.usb0/lun.0");
        assert!(media_set(&g, None, false, true).unwrap_err().to_string().contains("not turned on"));
        std::fs::create_dir_all(&lun).unwrap();
        std::fs::write(lun.join("file"), "\n").unwrap();
        let read = |f: &str| std::fs::read_to_string(lun.join(f)).unwrap();
        let a = std::fs::File::open("/proc/self/exe").unwrap();
        let fd = |f: &std::fs::File| format!("/proc/self/fd/{}\n", std::os::fd::AsRawFd::as_raw_fd(f));
        media_set(&g, Some((&a, "a.iso")), true, false).unwrap();
        assert_eq!(
            (read("file"), read("cdrom").as_str(), read("ro").as_str()),
            (fd(&a), "1\n", "1\n"),
            "a CD-ROM is read-only whatever was asked"
        );
        media_set(&g, Some((&a, "b.img")), false, false).unwrap();
        assert_eq!((read("file"), read("cdrom").as_str(), read("ro").as_str()), (fd(&a), "0\n", "0\n"));
        media_set(&g, Some((&a, "b.img")), false, true).unwrap();
        assert_eq!(read("ro"), "1\n");
        media_set(&g, None, false, true).unwrap();
        assert_eq!(read("file"), "\n");
        assert_eq!(crate::kvm::media::status(&g), (true, None));
        let _ = std::fs::remove_dir_all(&g);
    }

    /// 1.2.0 audit: the drive gets the file the helper checked, by its open
    /// descriptor. A swap of the name for a link to a root file after the
    /// check changes nothing.
    #[test]
    fn the_drive_gets_the_checked_file_not_its_name() {
        use std::os::fd::AsRawFd;
        let g = crate::testtmp::dir("gadget-media-fd");
        let _ = std::fs::remove_dir_all(&g);
        let lun = g.join("functions/mass_storage.usb0/lun.0");
        std::fs::create_dir_all(&lun).unwrap();
        std::fs::write(lun.join("file"), "\n").unwrap();
        let media = g.join("media");
        std::fs::create_dir_all(&media).unwrap();
        std::fs::write(media.join("a.iso"), b"IMAGE").unwrap();
        let img = crate::kvm::media::check_image(&media, "a.iso", true, true).unwrap();
        // The server (owner of the media folder) swaps the name.
        std::fs::remove_file(media.join("a.iso")).unwrap();
        std::os::unix::fs::symlink("/etc/shadow", media.join("a.iso")).unwrap();
        media_set(&g, Some((&img, "a.iso")), true, false).unwrap();
        let file = std::fs::read_to_string(lun.join("file")).unwrap();
        assert_eq!(file, format!("/proc/self/fd/{}\n", img.as_raw_fd()), "the open file, never the path");
        let mut got = String::new();
        std::io::Read::read_to_string(&mut &img, &mut got).unwrap();
        assert_eq!(got, "IMAGE");
        let _ = std::fs::remove_dir_all(&g);
    }
}
