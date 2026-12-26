//! External keyboard/mouse adapters (DECISIONS.md D72).
//!
//! Many boards can't be a USB keyboard themselves: their USB ports are
//! host-only (Raspberry Pi 3 and 5, most PCs). For them the keyboard and mouse
//! the HDMI source sees is a small separate device, plugged into the source's
//! USB port and driven by TapKVM over a serial line. This file is the wire format
//! for each kind TapKVM can drive; `devices.rs` owns the serial port.
//!
//! Everything above this layer is unchanged: the web page, the apps and Remote
//! Desktop all produce the same HID reports (`Report`), and one function here
//! turns a report into the bytes an adapter wants.
//!
//! | Kind | What it is | Line |
//! |---|---|---|
//! | `gadget` | the board's own USB port in device mode (D44); no adapter | — |
//! | `ch9329` | WCH CH9329 UART-to-USB-HID chip, sold as ready-made modules and cables | 9600 8N1 by default |
//! | `bridge` | a microcontroller board running the TapKVM HID bridge firmware (`firmware/tapkvm-hid-bridge`: Raspberry Pi Pico; `firmware/arduino`: Arduino Micro and similar) | 115200 8N1 |
//!
//! The CH9329 format follows WCH's "CH9329 serial communication protocol"
//! document. The bridge works on an Arduino Micro with one-way wiring.

use super::*;

/// Which device turns reports into USB for the HDMI source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Adapter {
    /// The board's own USB device-mode port (`/dev/hidg*`).
    #[default]
    Gadget,
    Ch9329,
    Bridge,
}

impl Adapter {
    pub const ALL: [Adapter; 3] = [Adapter::Gadget, Adapter::Ch9329, Adapter::Bridge];

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "gadget" => Self::Gadget,
            "ch9329" => Self::Ch9329,
            "bridge" => Self::Bridge,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gadget => "gadget",
            Self::Ch9329 => "ch9329",
            Self::Bridge => "bridge",
        }
    }
    /// Shown in the admin page.
    pub fn label(self) -> &'static str {
        match self {
            Self::Gadget => "This board's own USB port",
            Self::Ch9329 => "CH9329 serial-to-USB module",
            Self::Bridge => "TapKVM HID bridge (Pi Pico and similar)",
        }
    }
    pub fn is_serial(self) -> bool {
        self != Self::Gadget
    }
    /// Line speed used unless the admin sets another.
    pub fn default_baud(self) -> u32 {
        match self {
            Self::Ch9329 => 9600,
            _ => 115_200,
        }
    }
}

/// Line speeds the serial port can be set to.
pub const BAUDS: [u32; 5] = [9600, 19_200, 38_400, 57_600, 115_200];

/// A serial device path we are willing to open: a tty under `/dev`, nothing
/// else. The path comes from a setting an admin typed or picked.
/// Serial device names of every common SoC's UARTs (D134): USB adapters
/// (ttyUSB, ttyACM), Raspberry Pi (ttyAMA, serial0), 8250-type UARTs on
/// Rockchip, Allwinner, StarFive and PCs (ttyS), Amlogic (ttyAML), Jetson
/// (ttyTHS), NXP i.MX (ttymxc, ttyLP), Samsung Exynos (ttySAC), TI (ttyO).
pub const UART_PREFIXES: &[&str] =
    &["ttyUSB", "ttyACM", "ttyAMA", "ttyS", "ttyAML", "ttyTHS", "ttymxc", "ttyLP", "ttySAC", "ttyO", "serial"];

pub fn valid_port(p: &str) -> bool {
    let name_ok = |n: &str| {
        !n.is_empty() && n.len() <= 120 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-:+".contains(&b)) && !n.starts_with('.')
    };
    if let Some(n) = p.strip_prefix("/dev/serial/by-id/").or_else(|| p.strip_prefix("/dev/serial/by-path/")) {
        return name_ok(n);
    }
    match p.strip_prefix("/dev/") {
        // A test's stand-in for the wire: a pseudo-terminal.
        #[cfg(test)]
        Some(n) if n.strip_prefix("pts/").is_some_and(|n| n.parse::<u32>().is_ok()) => true,
        Some(n) => name_ok(n) && UART_PREFIXES.iter().any(|pre| n.starts_with(pre)),
        None => false,
    }
}

// ------------------------------------------------------------------ CH9329

pub mod ch9329 {
    //! Frame: `57 AB` · address `00` · command · length · data… · sum (all
    //! previous bytes, modulo 256). The chip answers each command with the
    //! command code + `0x80`.

    pub const HEAD: [u8; 2] = [0x57, 0xAB];
    pub const CMD_GET_INFO: u8 = 0x01;
    pub const CMD_KEYBOARD: u8 = 0x02;
    pub const CMD_MOUSE_ABS: u8 = 0x04;
    pub const CMD_MOUSE_REL: u8 = 0x05;
    /// The chip's absolute pointer range is 0..=4095.
    pub const ABS_MAX: u16 = 4095;

    pub fn frame(cmd: u8, data: &[u8]) -> Vec<u8> {
        let mut f = Vec::with_capacity(6 + data.len());
        f.extend_from_slice(&HEAD);
        f.push(0x00);
        f.push(cmd);
        f.push(data.len() as u8);
        f.extend_from_slice(data);
        f.push(f.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        f
    }

    /// The standard 8-byte keyboard report (modifiers, 0, six keys), as is.
    pub fn keyboard(report: &[u8; 8]) -> Vec<u8> {
        frame(CMD_KEYBOARD, report)
    }

    /// From TapKVM's absolute report (buttons, X and Y as u16 LE in 0..=32767, wheel).
    pub fn mouse_abs(r: &[u8]) -> Vec<u8> {
        let scale = |lo: u8, hi: u8| ((u16::from_le_bytes([lo, hi]) as u32 * ABS_MAX as u32 + 16_383) / 32_767) as u16;
        let (x, y) = (scale(r[1], r[2]).to_le_bytes(), scale(r[3], r[4]).to_le_bytes());
        frame(CMD_MOUSE_ABS, &[0x02, r[0] & 7, x[0], x[1], y[0], y[1], r[5]])
    }

    /// From TapKVM's relative report (buttons, dx, dy, wheel).
    pub fn mouse_rel(r: &[u8]) -> Vec<u8> {
        frame(CMD_MOUSE_REL, &[0x01, r[0] & 7, r[1], r[2], r[3]])
    }

    /// What the chip says about itself (reply to `CMD_GET_INFO`).
    #[derive(Debug, PartialEq, Eq)]
    pub struct Info {
        /// e.g. `0x30` = V1.0, `0x31` = V1.1.
        pub version: u8,
        /// The HDMI source has recognised the adapter as a USB device.
        pub usb_connected: bool,
    }

    /// Find and check a `GET_INFO` reply in what was read from the port.
    pub fn parse_info(buf: &[u8]) -> Option<Info> {
        let start = buf.windows(2).position(|w| w == HEAD)?;
        let f = &buf[start..];
        if f.len() < 6 || f[3] != (CMD_GET_INFO | 0x80) {
            return None;
        }
        let len = f[4] as usize;
        if len < 2 || f.len() < 6 + len {
            return None;
        }
        let sum = f[..5 + len].iter().fold(0u8, |a, b| a.wrapping_add(*b));
        (sum == f[5 + len]).then(|| Info { version: f[5], usb_connected: f[6] == 0x01 })
    }
}

// ------------------------------------------------------------------ bridge

pub mod bridge {
    //! TapKVM HID bridge, protocol version 1 (firmware in `firmware/`). The wire
    //! format is defined once, in the `tapkvm-hid-proto` crate, which the
    //! firmware builds from too; the frame data is the HID report unchanged.
    pub use tapkvm_hid_proto::{Parser, T_KEYBOARD, T_MOUSE_ABS, T_MOUSE_REL, T_PING, T_PONG, VERSION};

    pub fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut out = [0u8; tapkvm_hid_proto::MAX_FRAME];
        let n = tapkvm_hid_proto::encode(kind, data, &mut out);
        out[..n].to_vec()
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Info {
        pub version: u8,
        pub usb_connected: bool,
    }

    /// The first pong in what was read from the port.
    pub fn parse_pong(buf: &[u8]) -> Option<Info> {
        let mut p = Parser::new();
        buf.iter().find_map(|b| match p.push(*b) {
            Some((T_PONG, d)) if d.len() >= 2 => Some(Info { version: d[0], usb_connected: d[1] == 1 }),
            _ => None,
        })
    }
}

/// The bytes to send to a serial adapter for one report. `None` for the
/// gadget (reports go to `/dev/hidg*` as they are) and for a mouse report of
/// a length we don't produce.
pub fn encode(adapter: Adapter, r: &Report) -> Option<Vec<u8>> {
    match (adapter, r) {
        (Adapter::Gadget, _) => None,
        (Adapter::Ch9329, Report::Keyboard(k)) => Some(ch9329::keyboard(k)),
        (Adapter::Ch9329, Report::Mouse(m)) if m.len() == 6 => Some(ch9329::mouse_abs(m)),
        (Adapter::Ch9329, Report::Mouse(m)) if m.len() == 4 => Some(ch9329::mouse_rel(m)),
        (Adapter::Bridge, Report::Keyboard(k)) => Some(bridge::frame(bridge::T_KEYBOARD, k)),
        (Adapter::Bridge, Report::Mouse(m)) if m.len() == 6 => Some(bridge::frame(bridge::T_MOUSE_ABS, m)),
        (Adapter::Bridge, Report::Mouse(m)) if m.len() == 4 => Some(bridge::frame(bridge::T_MOUSE_REL, m)),
        _ => None,
    }
}

/// The "are you there" question for a serial adapter, and how to read the answer.
pub fn probe_request(adapter: Adapter) -> Option<Vec<u8>> {
    match adapter {
        Adapter::Gadget => None,
        Adapter::Ch9329 => Some(ch9329::frame(ch9329::CMD_GET_INFO, &[])),
        Adapter::Bridge => Some(bridge::frame(bridge::T_PING, &[])),
    }
}

/// (description of the adapter, the source has it mounted) from a probe reply.
pub fn probe_reply(adapter: Adapter, buf: &[u8]) -> Option<(String, bool)> {
    match adapter {
        Adapter::Gadget => None,
        Adapter::Ch9329 => ch9329::parse_info(buf)
            .map(|i| (format!("CH9329 V{}.{}", (i.version >> 4).saturating_sub(2), i.version & 0x0F), i.usb_connected)),
        Adapter::Bridge => bridge::parse_pong(buf).map(|i| {
            let newer = if i.version == bridge::VERSION {
                String::new()
            } else {
                format!(" (this server speaks {}: update one of them)", bridge::VERSION)
            };
            (format!("TapKVM HID bridge, protocol {}{newer}", i.version), i.usb_connected)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_defaults() {
        for a in Adapter::ALL {
            assert_eq!(Adapter::parse(a.as_str()), Some(a));
            assert!(BAUDS.contains(&a.default_baud()));
        }
        assert_eq!(Adapter::parse("usb"), None);
        assert_eq!(Adapter::default(), Adapter::Gadget, "nothing changes for existing installs");
        assert!(!Adapter::Gadget.is_serial() && Adapter::Ch9329.is_serial() && Adapter::Bridge.is_serial());
    }

    /// The port is opened by the server: only tty devices, no way out of /dev.
    #[test]
    fn only_serial_devices_can_be_named() {
        for ok in [
            "/dev/ttyUSB0",
            "/dev/ttyACM1",
            "/dev/ttyAMA0",
            "/dev/ttyS0",
            "/dev/serial0",
            "/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0",
            "/dev/serial/by-path/platform-3f980000.usb-usb-0:1.2:1.0",
            // D134: other SoCs' UARTs.
            "/dev/ttyAML0",
            "/dev/ttyTHS1",
            "/dev/ttymxc1",
            "/dev/ttyLP0",
            "/dev/ttySAC2",
            "/dev/ttyO1",
        ] {
            assert!(valid_port(ok), "{ok}");
        }
        for bad in [
            "",
            "ttyUSB0",
            "/dev/sda",
            "/dev/hidg0",
            "/dev/mem",
            "/dev/../etc/passwd",
            "/dev/ttyUSB0/../../etc/shadow",
            "/dev/serial/by-id/../../sda",
            "/dev/serial/by-id/",
            "/etc/passwd",
            "/dev/ttyUSB0 ",
            "/dev/tty",
            "/dev/serial/by-id/.hidden",
        ] {
            assert!(!valid_port(bad), "{bad:?}");
        }
    }

    /// Byte-for-byte frames from WCH's protocol document: pressing "A"
    /// (usage 0x04) and releasing every key.
    #[test]
    fn ch9329_keyboard_frames() {
        assert_eq!(
            ch9329::keyboard(&[0, 0, 0x04, 0, 0, 0, 0, 0]),
            [0x57, 0xAB, 0x00, 0x02, 0x08, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10]
        );
        assert_eq!(ch9329::keyboard(&[0; 8]), [0x57, 0xAB, 0x00, 0x02, 0x08, 0, 0, 0, 0, 0, 0, 0, 0, 0x0C]);
        // Left Shift + "A".
        let f = ch9329::keyboard(&[0x02, 0, 0x04, 0, 0, 0, 0, 0]);
        assert_eq!(f[5], 0x02);
        assert_eq!(*f.last().unwrap(), 0x12, "the sum covers every byte before it");
    }

    #[test]
    fn ch9329_mouse_frames() {
        // Relative: left button held, 3 right, 2 up, no wheel.
        let rel = rel_report(1, 3, -2, 0);
        assert_eq!(ch9329::mouse_rel(&rel), [0x57, 0xAB, 0x00, 0x05, 0x05, 0x01, 0x01, 0x03, 0xFE, 0x00, 0x0F]);
        // Absolute: TapKVM's 0..=32767 is scaled to the chip's 0..=4095.
        let f = ch9329::mouse_abs(&abs_report(0.0, 0.0, 0, 0));
        assert_eq!(&f[..5], [0x57, 0xAB, 0x00, 0x04, 0x07]);
        assert_eq!(&f[5..12], [0x02, 0, 0, 0, 0, 0, 0]);
        let f = ch9329::mouse_abs(&abs_report(1.0, 1.0, 1, 0));
        assert_eq!(&f[5..12], [0x02, 0x01, 0xFF, 0x0F, 0xFF, 0x0F, 0x00], "bottom-right corner = 4095, 4095");
        let f = ch9329::mouse_abs(&abs_report(0.5, 0.25, 0, -1));
        let (x, y) = (u16::from_le_bytes([f[7], f[8]]), u16::from_le_bytes([f[9], f[10]]));
        assert!((2047..=2048).contains(&x) && (1023..=1024).contains(&y), "{x},{y}");
        assert_eq!(f[11], 0xFF, "wheel passes through");
        assert_eq!(f.len(), 13);
    }

    #[test]
    fn ch9329_info_reply() {
        // Version 1.0, USB connected, Num Lock on.
        let mut reply = vec![0x57, 0xAB, 0x00, 0x81, 0x08, 0x30, 0x01, 0x01, 0, 0, 0, 0, 0];
        reply.push(reply.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        assert_eq!(ch9329::parse_info(&reply), Some(ch9329::Info { version: 0x30, usb_connected: true }));
        assert_eq!(probe_reply(Adapter::Ch9329, &reply), Some(("CH9329 V1.0".into(), true)));
        // Noise before the frame is skipped; a damaged frame is not believed.
        let mut noisy = vec![0x00, 0xFF];
        noisy.extend(&reply);
        assert!(ch9329::parse_info(&noisy).is_some());
        let mut bad = reply.clone();
        bad[6] = 0x00;
        assert_eq!(ch9329::parse_info(&bad), None, "wrong sum");
        assert_eq!(ch9329::parse_info(&reply[..9]), None, "cut short");
        assert_eq!(ch9329::parse_info(&ch9329::frame(0x82, &[0])), None, "another command's reply");
        assert_eq!(ch9329::parse_info(&[]), None);
    }

    #[test]
    fn bridge_frames_carry_the_report_unchanged() {
        let kb = [0x02, 0, 0x04, 0, 0, 0, 0, 0];
        let f = encode(Adapter::Bridge, &Report::Keyboard(kb)).unwrap();
        assert_eq!(&f[..4], [0x58, 0x56, 0x01, 8]);
        assert_eq!(&f[4..12], kb);
        assert_eq!(f[12], f[..12].iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        let abs = abs_report(0.5, 0.5, 1, 0).to_vec();
        let f = encode(Adapter::Bridge, &Report::Mouse(abs.clone())).unwrap();
        assert_eq!((f[2], f[3] as usize), (0x02, 6));
        assert_eq!(&f[4..10], &abs[..]);
        let f = encode(Adapter::Bridge, &Report::Mouse(rel_report(0, 1, 1, 0).to_vec())).unwrap();
        assert_eq!((f[2], f[3]), (0x03, 4));
    }

    #[test]
    fn bridge_ping() {
        assert_eq!(probe_request(Adapter::Bridge).unwrap(), [0x58, 0x56, 0x10, 0x00, 0xBE]);
        let pong = bridge::frame(bridge::T_PONG, &[1, 1]);
        assert_eq!(probe_reply(Adapter::Bridge, &pong), Some(("TapKVM HID bridge, protocol 1".into(), true)));
        assert_eq!(bridge::parse_pong(&bridge::frame(bridge::T_PONG, &[1, 0])), Some(bridge::Info { version: 1, usb_connected: false }));
        let mut bad = pong.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(bridge::parse_pong(&bad), None);
        assert_eq!(bridge::parse_pong(&bridge::frame(bridge::T_PING, &[])), None);
    }

    #[test]
    fn which_reports_go_where() {
        let kb = Report::Keyboard([0; 8]);
        assert!(encode(Adapter::Gadget, &kb).is_none(), "the gadget takes raw reports");
        assert!(probe_request(Adapter::Gadget).is_none());
        for a in [Adapter::Ch9329, Adapter::Bridge] {
            assert!(encode(a, &kb).is_some());
            assert!(encode(a, &Report::Mouse(vec![0; 6])).is_some());
            assert!(encode(a, &Report::Mouse(vec![0; 4])).is_some());
            assert!(encode(a, &Report::Mouse(vec![0; 5])).is_none(), "an unknown report length is dropped, not guessed");
        }
    }
}
