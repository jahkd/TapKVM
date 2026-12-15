//! GPIO lines for power control (DECISIONS.md D75), used by the root helper.
//!
//! Two operations: *pulse* an output (press the source's power or reset
//! button through an optocoupler or relay) and *read* an input (its power
//! LED). Both use the kernel's GPIO character device (`/dev/gpiochipN`, uAPI
//! v2, Linux 5.10+), which works the same on every board: no sysfs GPIO, no
//! board-specific library, no external program.
//!
//! A line is requested only for the moment it is used and released again, so
//! TapKVM never holds a pin. Between presses the pin is whatever the board
//! leaves a released line as (normally the last level, i.e. *not pressed*):
//! wire the button through an optocoupler so that a floating or low pin
//! means "not pressed" (docs/HARDWARE.md).
//!
//! The ioctl numbers below use the generic encoding (ARM, x86, RISC-V).

#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(unix)]
/// Longest press the helper will do, ms (a forced power-off is 4–10 s).
pub const MAX_PULSE_MS: u32 = 15_000;
#[cfg(unix)]
pub const MIN_PULSE_MS: u32 = 20;
/// Highest line number accepted (the largest real chips have a few hundred).
pub const MAX_LINE: u32 = 511;

#[cfg(target_os = "linux")]
const FLAG_USED: u64 = 1 << 0;
#[cfg(target_os = "linux")]
const FLAG_ACTIVE_LOW: u64 = 1 << 1;
#[cfg(target_os = "linux")]
const FLAG_INPUT: u64 = 1 << 2;
#[cfg(target_os = "linux")]
const FLAG_OUTPUT: u64 = 1 << 3;
// D134: pull-up/down for the LED input (an open-collector LED header floats).
const FLAG_BIAS_PULL_UP: u64 = 1 << 8;
const FLAG_BIAS_PULL_DOWN: u64 = 1 << 9;
const FLAG_BIAS_DISABLED: u64 = 1 << 10;

#[cfg(target_os = "linux")]
const GET_CHIPINFO: u32 = ioc_r(0x01, std::mem::size_of::<ChipInfo>());
#[cfg(target_os = "linux")]
const GET_LINEINFO: u32 = ioc_rw(0x05, std::mem::size_of::<LineInfo>());
#[cfg(target_os = "linux")]
const GET_LINE: u32 = ioc_rw(0x07, std::mem::size_of::<LineRequest>());
#[cfg(target_os = "linux")]
const GET_VALUES: u32 = ioc_rw(0x0E, std::mem::size_of::<LineValues>());
#[cfg(target_os = "linux")]
const SET_VALUES: u32 = ioc_rw(0x0F, std::mem::size_of::<LineValues>());

#[cfg(target_os = "linux")]
/// `_IOR(0xB4, nr, size)`.
const fn ioc_r(nr: u32, size: usize) -> u32 {
    (2 << 30) | ((size as u32) << 16) | (0xB4 << 8) | nr
}

#[cfg(target_os = "linux")]
/// `_IOWR(0xB4, nr, size)`.
const fn ioc_rw(nr: u32, size: usize) -> u32 {
    (3 << 30) | ((size as u32) << 16) | (0xB4 << 8) | nr
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy)]
struct LineAttribute {
    id: u32,
    padding: u32,
    value: u64,
}
#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy)]
struct LineConfigAttribute {
    attr: LineAttribute,
    mask: u64,
}
#[cfg(target_os = "linux")]
#[repr(C)]
struct LineConfig {
    flags: u64,
    num_attrs: u32,
    padding: [u32; 5],
    attrs: [LineConfigAttribute; 10],
}
/// The label the kernel shows for lines TapKVM holds (`gpioinfo`).
#[cfg(target_os = "linux")]
const CONSUMER: &[u8] = b"tapkvm";
#[cfg(target_os = "linux")]
const _: () = assert!(CONSUMER.len() < 32, "the kernel's consumer field is 32 bytes, NUL-terminated");

#[cfg(target_os = "linux")]
/// The consumer field of a line request: the label, NUL-padded.
fn consumer_label() -> [u8; 32] {
    let mut c = [0u8; 32];
    c[..CONSUMER.len()].copy_from_slice(CONSUMER);
    c
}

#[cfg(target_os = "linux")]
/// `struct gpio_v2_line_request`.
#[repr(C)]
struct LineRequest {
    offsets: [u32; 64],
    consumer: [u8; 32],
    config: LineConfig,
    num_lines: u32,
    event_buffer_size: u32,
    padding: [u32; 5],
    fd: i32,
}
#[cfg(target_os = "linux")]
/// `struct gpio_v2_line_values`.
#[repr(C)]
struct LineValues {
    bits: u64,
    mask: u64,
}

#[cfg(target_os = "linux")]
/// `struct gpiochip_info`.
#[repr(C)]
struct ChipInfo {
    name: [u8; 32],
    label: [u8; 32],
    lines: u32,
}
#[cfg(target_os = "linux")]
/// `struct gpio_v2_line_info`.
#[repr(C)]
struct LineInfo {
    name: [u8; 32],
    consumer: [u8; 32],
    offset: u32,
    num_attrs: u32,
    flags: u64,
    attrs: [LineAttribute; 10],
    padding: [u32; 4],
}

#[cfg(target_os = "linux")]
fn cstr(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned()
}

/// Pull resistor for an input: "" (as the board leaves it), "pull-up",
/// "pull-down", "none" (D134).
pub fn bias_flags(b: &str) -> Result<u64, String> {
    Ok(match b {
        "" => 0,
        "pull-up" => FLAG_BIAS_PULL_UP,
        "pull-down" => FLAG_BIAS_PULL_DOWN,
        "none" => FLAG_BIAS_DISABLED,
        _ => return Err(format!("not a pull setting: {b} (pull-up, pull-down or none)")),
    })
}

/// A chip by its kernel name (`gpiochip0`) or its label (`pinctrl-bcm2835`,
/// `gpio1`, `300b000.pinctrl`, `tegra234-gpio`) (D134). Labels stay the same
/// across reboots and kernels, chip numbers don't (the Pi 5's moved).
pub fn valid_chip_ref(c: &str) -> bool {
    valid_chip(c) || (!c.is_empty() && c.len() < 32 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"._,:-".contains(&b)))
}

/// `gpiochip0` … `gpiochip99`: a name, never a path.
pub fn valid_chip(c: &str) -> bool {
    c.strip_prefix("gpiochip").is_some_and(|n| (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(unix)]
/// What the helper checks before touching a pin.
pub fn check(chip: &str, line: u32, ms: Option<u32>) -> Result<(), String> {
    if !valid_chip(chip) {
        return Err(format!("not a GPIO chip name: {chip} (expected gpiochip0, gpiochip1, … or a chip label)"));
    }
    if line > MAX_LINE {
        return Err(format!("GPIO line {line} is out of range"));
    }
    if let Some(ms) = ms
        && !(MIN_PULSE_MS..=MAX_PULSE_MS).contains(&ms)
    {
        return Err(format!("a press must last {MIN_PULSE_MS}–{MAX_PULSE_MS} ms"));
    }
    Ok(())
}

// The ioctl calls on the character device (needs a real GPIO chip).
#[path = "netd_gpio_sys.rs"]
mod sys;

#[cfg(unix)]
/// `gpiochipN` for a chip name or label (D134).
pub fn resolve(chip: &str) -> Result<String, String> {
    if valid_chip(chip) {
        return Ok(chip.to_string());
    }
    if !valid_chip_ref(chip) {
        return Err(format!("not a GPIO chip name or label: {chip}"));
    }
    chips()
        .into_iter()
        .find(|c| sys::chip_info(c).is_ok_and(|(l, _)| l == chip))
        .ok_or_else(|| format!("no GPIO chip labelled {chip} on this board"))
}

#[cfg(unix)]
/// Every chip with its lines (D134): name, label, and per line its name and
/// whether something (a driver, another program) holds it, for the picker.
pub fn list() -> anyhow::Result<serde_json::Value> {
    let mut v = vec![];
    for c in chips() {
        let Ok((label, n)) = sys::chip_info(&c) else { continue };
        let lines = sys::lines(&c, n).unwrap_or_default();
        v.push(serde_json::json!({
            "chip": c, "label": label, "count": n,
            "lines": lines.iter().enumerate().map(|(i, (name, used, consumer))| serde_json::json!({
                "line": i, "name": name, "used": used, "consumer": consumer,
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(serde_json::json!({ "chips": v }))
}

#[cfg(unix)]
/// Press: line active for `ms`, then inactive. Blocks for that long.
pub fn pulse(chip: &str, line: u32, active_low: bool, ms: u32) -> anyhow::Result<serde_json::Value> {
    let chip = &resolve(chip).map_err(anyhow::Error::msg)?;
    check(chip, line, Some(ms)).map_err(anyhow::Error::msg)?;
    sys::pulse(chip, line, active_low, ms).map_err(anyhow::Error::msg)?;
    Ok(serde_json::json!({ "pulsed_ms": ms }))
}

#[cfg(unix)]
/// Read an input (the power LED).
pub fn read(chip: &str, line: u32, active_low: bool, bias: &str) -> anyhow::Result<serde_json::Value> {
    let chip = &resolve(chip).map_err(anyhow::Error::msg)?;
    check(chip, line, None).map_err(anyhow::Error::msg)?;
    let bias = bias_flags(bias).map_err(anyhow::Error::msg)?;
    let on = sys::read(chip, line, active_low, bias).map_err(anyhow::Error::msg)?;
    Ok(serde_json::json!({ "active": on }))
}

/// GPIO chips on this board, for the settings page (sysfs is world-readable).
pub fn chips() -> Vec<String> {
    #[cfg(unix)]
    let devices = crate::netd_tools::host::path("/sys/bus/gpio/devices");
    #[cfg(not(unix))]
    let devices = std::path::PathBuf::from("/sys/bus/gpio/devices");
    let mut v: Vec<String> = std::fs::read_dir(devices)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| valid_chip(n))
        .collect();
    v.sort_by_key(|n| n[8..].parse::<u32>().unwrap_or(0));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: the label once didn't fit the slice it was copied into
    /// (a panic on the first power-button use).
    #[test]
    fn the_consumer_label_fits_and_is_nul_terminated() {
        let c = consumer_label();
        assert_eq!(&c[..CONSUMER.len()], CONSUMER);
        assert!(c[CONSUMER.len()..].iter().all(|b| *b == 0));
    }

    /// The structs and ioctl numbers must match the kernel's uAPI exactly
    /// (include/uapi/linux/gpio.h): these are the values `gpioset` uses.
    #[test]
    fn layout_matches_the_kernel_uapi() {
        assert_eq!(std::mem::size_of::<LineAttribute>(), 16);
        assert_eq!(std::mem::size_of::<LineConfig>(), 272);
        assert_eq!(std::mem::size_of::<LineRequest>(), 592);
        assert_eq!(std::mem::size_of::<LineValues>(), 16);
        assert_eq!(GET_LINE, 0xC250_B407);
        // D134: chip and line info, as in linux/gpio.h.
        assert_eq!(std::mem::size_of::<ChipInfo>(), 68);
        assert_eq!(std::mem::size_of::<LineInfo>(), 256);
        assert_eq!(GET_CHIPINFO, 0x8044_B401);
        assert_eq!(GET_LINEINFO, 0xC100_B405);
        assert_eq!((FLAG_BIAS_PULL_UP, FLAG_BIAS_PULL_DOWN, FLAG_BIAS_DISABLED), (256, 512, 1024));
        assert_eq!(GET_VALUES, 0xC010_B40E);
        assert_eq!(SET_VALUES, 0xC010_B40F);
    }

    #[test]
    fn chip_labels_and_pull_settings() {
        for ok in ["gpiochip0", "pinctrl-bcm2835", "pinctrl-rp1", "gpio1", "300b000.pinctrl", "tegra234-gpio", "periphs-banks"] {
            assert!(valid_chip_ref(ok), "{ok}");
        }
        for bad in ["", "../gpiochip0", "gpio chip", "a;b", "/dev/gpiochip0", &"x".repeat(32)] {
            assert!(!valid_chip_ref(bad), "{bad}");
        }
        assert_eq!(bias_flags(""), Ok(0));
        assert_eq!(bias_flags("pull-down"), Ok(FLAG_BIAS_PULL_DOWN));
        assert!(bias_flags("pull-sideways").is_err());
        assert_eq!(cstr(b"gpio1\0\0junk"), "gpio1");
    }

    #[test]
    fn only_chip_names_and_sane_presses_are_accepted() {
        for ok in ["gpiochip0", "gpiochip4", "gpiochip12"] {
            assert!(valid_chip(ok), "{ok}");
        }
        for bad in ["", "gpiochip", "gpiochip123", "gpiochip-1", "/dev/gpiochip0", "gpiochip0/../mem", "mem", "gpiochipX"] {
            assert!(!valid_chip(bad), "{bad}");
        }
        assert!(check("gpiochip0", 17, Some(300)).is_ok());
        assert!(check("gpiochip0", 17, None).is_ok());
        assert!(check("gpiochip0", 512, None).is_err());
        assert!(check("gpiochip0", 17, Some(5)).is_err(), "too short to register");
        assert!(check("gpiochip0", 17, Some(60_000)).is_err(), "never hold a button for a minute");
        assert!(check("../sda", 1, None).is_err());
        // The public entry points refuse before opening anything.
        assert!(pulse("/dev/mem", 0, false, 300).is_err());
        assert!(read("gpiochip0", 9999, false, "").is_err());
        assert!(read("gpiochip0", 1, false, "pull-sideways").is_err());
    }
}
