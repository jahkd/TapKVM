//! USB keyboard/mouse gadget for remote control (D44) — root side, run by tapkvm-netd.
//!
//! On a Pi Zero / Zero 2 the micro-USB **data** port can act as a USB device
//! (`dtoverlay=dwc2,dr_mode=peripheral`, set by setup-pi.sh). We create a
//! composite HID gadget with Linux configfs (`libcomposite`): a boot keyboard
//! (`/dev/hidg0`) and a mouse (`/dev/hidg1`), either **absolute** (tablet-style,
//! clicks land where you point) or **relative** (plain boot mouse, for hosts
//! that ignore absolute pointers). The server (user `tapkvm`) writes the reports.
//!
//! The gadget is described as a list of operations ([`plan`]) so the exact
//! configfs layout is unit-tested without root or hardware.

use crate::kvm::MouseMode;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const GADGET_ROOT: &str = "/sys/kernel/config/usb_gadget";
pub const GADGET: &str = "tapkvm";
const UDC_DIR: &str = "/sys/class/udc";

/// Standard boot keyboard: modifiers, reserved, 6 keys; 5 LED outputs.
pub const KEYBOARD_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
    0x95, 0x01, 0x75, 0x08, 0x81, 0x03, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03,
    0x91, 0x03, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xc0,
];

/// Relative mouse: 3 buttons, X, Y, wheel (−127..127) → 4-byte reports.
pub const MOUSE_REL_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
    0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f,
    0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xc0, 0xc0,
];

/// Absolute mouse: 3 buttons, X and Y 0..32767 (16 bit), wheel → 6-byte reports.
pub const MOUSE_ABS_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03,
    0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xff, 0x7f, 0x75,
    0x10, 0x95, 0x02, 0x81, 0x02, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xc0, 0xc0,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Mkdir(PathBuf),
    Write(PathBuf, Vec<u8>),
    Symlink { target: PathBuf, link: PathBuf },
}

/// configfs operations (relative to the gadget directory) that create the
/// keyboard + mouse gadget. The final `UDC` write binds it to the port.
pub fn plan(mode: MouseMode, serial: &str) -> Vec<Op> {
    use Op::*;
    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }
    let w = |path: &str, v: &str| Write(PathBuf::from(path), v.as_bytes().to_vec());
    let (mouse_desc, mouse_len, mouse_proto, mouse_sub) = match mode {
        MouseMode::Absolute => (MOUSE_ABS_DESC, "6", "0", "0"),
        MouseMode::Relative => (MOUSE_REL_DESC, "4", "2", "1"),
    };
    vec![
        // Linux Foundation "Multifunction Composite Gadget".
        w("idVendor", "0x1d6b"),
        w("idProduct", "0x0104"),
        w("bcdDevice", "0x0100"),
        w("bcdUSB", "0x0200"),
        Mkdir(p("strings/0x409")),
        w("strings/0x409/manufacturer", "TapKVM"),
        w("strings/0x409/product", "TapKVM keyboard and mouse"),
        w("strings/0x409/serialnumber", serial),
        Mkdir(p("configs/c.1/strings/0x409")),
        w("configs/c.1/strings/0x409/configuration", "Keyboard + mouse"),
        w("configs/c.1/MaxPower", "100"),
        Mkdir(p("functions/hid.usb0")),
        w("functions/hid.usb0/protocol", "1"),
        w("functions/hid.usb0/subclass", "1"),
        w("functions/hid.usb0/report_length", "8"),
        Write(p("functions/hid.usb0/report_desc"), KEYBOARD_DESC.to_vec()),
        Mkdir(p("functions/hid.usb1")),
        w("functions/hid.usb1/protocol", mouse_proto),
        w("functions/hid.usb1/subclass", mouse_sub),
        w("functions/hid.usb1/report_length", mouse_len),
        Write(p("functions/hid.usb1/report_desc"), mouse_desc.to_vec()),
        Symlink { target: p("functions/hid.usb0"), link: p("configs/c.1/hid.usb0") },
        Symlink { target: p("functions/hid.usb1"), link: p("configs/c.1/hid.usb1") },
    ]
}

/// Execute a plan under `gadget_dir` (created first).
pub fn execute(gadget_dir: &Path, ops: &[Op]) -> anyhow::Result<()> {
    use anyhow::Context;
    std::fs::create_dir_all(gadget_dir).with_context(|| format!("create {}", gadget_dir.display()))?;
    for op in ops {
        match op {
            Op::Mkdir(d) => std::fs::create_dir_all(gadget_dir.join(d)).with_context(|| format!("mkdir {}", d.display()))?,
            Op::Write(f, v) => std::fs::write(gadget_dir.join(f), v).with_context(|| format!("write {}", f.display()))?,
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
    for f in ["hid.usb0", "hid.usb1"] {
        rm(gadget_dir.join("configs/c.1").join(f), &mut errs, false);
    }
    rm(gadget_dir.join("configs/c.1/strings/0x409"), &mut errs, true);
    rm(gadget_dir.join("configs/c.1"), &mut errs, true);
    for f in ["hid.usb0", "hid.usb1"] {
        rm(gadget_dir.join("functions").join(f), &mut errs, true);
    }
    rm(gadget_dir.join("strings/0x409"), &mut errs, true);
    rm(gadget_dir.to_path_buf(), &mut errs, true);
    errs
}

/// The USB device controller to bind to, if this Pi has one.
pub fn udc_name(udc_dir: &Path) -> Option<String> {
    let mut v: Vec<String> = std::fs::read_dir(udc_dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v.into_iter().next()
}

const NO_UDC: &str = "this Pi has no USB device-mode port. Remote keyboard/mouse needs a Pi Zero / Zero W / Zero 2 W \
                      (its USB data port) with dtoverlay=dwc2,dr_mode=peripheral in config.txt (setup-pi.sh adds it) and a reboot";

/// Create (or remove) the gadget. Called by tapkvm-netd as root.
pub async fn apply(enable: bool, mode: MouseMode) -> anyhow::Result<Value> {
    let dir = Path::new(GADGET_ROOT).join(GADGET);
    let errs = teardown(&dir);
    if !enable {
        return Ok(json!({ "enabled": false, "cleanup_errors": errs }));
    }
    let _ = tokio::process::Command::new("modprobe").arg("libcomposite").output().await;
    anyhow::ensure!(Path::new(GADGET_ROOT).exists(), "USB gadget support (configfs/libcomposite) is not available on this kernel");
    let udc = udc_name(Path::new(UDC_DIR)).ok_or_else(|| anyhow::anyhow!(NO_UDC))?;
    let serial =
        std::fs::read_to_string("/proc/device-tree/serial-number").unwrap_or_default().trim_matches(char::from(0)).trim().to_string();
    execute(&dir, &plan(mode, if serial.is_empty() { "tapkvm" } else { &serial }))?;
    std::fs::write(dir.join("UDC"), udc.as_bytes()).map_err(|e| anyhow::anyhow!("bind to {udc}: {e}"))?;
    // The /dev/hidgN nodes appear asynchronously; give them to group tapkvm.
    let mut devs = vec![];
    for _ in 0..30 {
        devs = ["/dev/hidg0", "/dev/hidg1"].into_iter().filter(|d| Path::new(d).exists()).collect();
        if devs.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for d in &devs {
        crate::netd::give_to_tapkvm(d);
    }
    let state = std::fs::read_to_string(Path::new(UDC_DIR).join(&udc).join("state")).unwrap_or_default().trim().to_string();
    Ok(json!({ "enabled": true, "mode": mode.as_str(), "udc": udc, "devices": devs, "usb_state": state }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val(ops: &[Op], path: &str) -> Vec<u8> {
        ops.iter()
            .find_map(|o| match o {
                Op::Write(p, v) if p == Path::new(path) => Some(v.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no write to {path}"))
    }

    #[test]
    fn gadget_layout_for_both_mouse_modes() {
        let a = plan(MouseMode::Absolute, "abc123");
        assert_eq!(val(&a, "functions/hid.usb0/report_length"), b"8");
        assert_eq!(val(&a, "functions/hid.usb0/protocol"), b"1", "boot keyboard");
        assert_eq!(val(&a, "functions/hid.usb1/report_length"), b"6");
        assert_eq!(val(&a, "functions/hid.usb1/report_desc"), MOUSE_ABS_DESC);
        assert_eq!(val(&a, "functions/hid.usb1/protocol"), b"0", "absolute pointer is not a boot mouse");
        assert_eq!(val(&a, "strings/0x409/serialnumber"), b"abc123");
        let r = plan(MouseMode::Relative, "x");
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
        let d = std::env::temp_dir().join(format!("tapkvm-gadget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        execute(&d, &plan(MouseMode::Relative, "s")).unwrap();
        assert_eq!(std::fs::read(d.join("functions/hid.usb0/report_desc")).unwrap(), KEYBOARD_DESC);
        assert!(d.join("configs/c.1/hid.usb1").symlink_metadata().unwrap().file_type().is_symlink());
        // Running it again (e.g. after a mode change) doesn't fail on existing links.
        execute(&d, &plan(MouseMode::Relative, "s")).unwrap();
        // On a normal filesystem the attribute files stay, so rmdir reports them;
        // on configfs they vanish with the directory. Links are always removed.
        let _ = teardown(&d);
        assert!(d.join("configs/c.1/hid.usb1").symlink_metadata().is_err());
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(udc_name(Path::new("/nonexistent")), None);
    }
}
