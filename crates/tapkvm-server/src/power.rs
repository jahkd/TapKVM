//! Power control of the HDMI source (DECISIONS.md D75): what an IP-KVM calls
//! ATX control, plus Wake-on-LAN.
//!
//! * **Wake-on-LAN:** a "magic packet" to the source's network card. Needs
//!   only its MAC address and the source on the same network; no wiring.
//! * **Power and reset buttons:** a GPIO pin of this board, through an
//!   optocoupler or relay, across the source's power-switch (and reset)
//!   header. A short press is what a finger does; a long press (default 6 s)
//!   forces it off.
//! * **Power LED:** a GPIO input from the source's power-LED header, so the
//!   page can say whether it is on.
//!
//! The server is unprivileged: pins are driven by the root helper
//! (`netd_gpio.rs`), which checks every request again. Everything is off
//! until configured; nothing is pressed automatically, ever.

use crate::app::App;
use crate::boxid::{KEY_PINS_BOARD, this_board};
use crate::netctl::NetdRequest;
use serde_json::{Value, json};
use std::net::{Ipv4Addr, UdpSocket};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Wake-on-LAN packet.
    Wake,
    /// Short press of the power button (on, or a clean shutdown).
    Press,
    /// Long press: forced power-off. Unsaved work on the source is lost.
    ForceOff,
    /// Press of the reset button.
    Reset,
}

impl Action {
    pub const ALL: [Action; 4] = [Action::Wake, Action::Press, Action::ForceOff, Action::Reset];
    pub fn parse(s: &str) -> Option<Action> {
        Self::ALL.into_iter().find(|a| a.as_str() == s)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Wake => "wake",
            Action::Press => "press",
            Action::ForceOff => "force_off",
            Action::Reset => "reset",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Action::Wake => "Wake (network)",
            Action::Press => "Power button",
            Action::ForceOff => "Force off (hold power)",
            Action::Reset => "Reset button",
        }
    }
    /// Cuts the source off without asking it: needs elevation in the admin
    /// page and is not offered over the stream connection.
    pub fn disruptive(self) -> bool {
        matches!(self, Action::ForceOff | Action::Reset)
    }
}

/// The settings (`power.*`, see config_schema.rs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub wol_mac: Option<[u8; 6]>,
    pub wol_broadcast: Ipv4Addr,
    pub chip: String,
    /// Each line's chip (D134): its own setting, else `chip`.
    pub button_chip: String,
    pub reset_chip: String,
    pub led_chip: String,
    pub led_bias: String,
    pub button_line: Option<u32>,
    pub reset_line: Option<u32>,
    pub led_line: Option<u32>,
    pub button_active_low: bool,
    pub led_active_low: bool,
    pub press_ms: u32,
    pub long_ms: u32,
    /// The board that the pins were set for, when this is another one (D193). The same pin
    /// can do something else here, so nothing drives or reads the pins until an
    /// administrator confirms them.
    pub paused: Option<String>,
}

impl Settings {
    pub fn load(app: &App) -> Self {
        let get = |k: &str| app.db.setting(k).ok().flatten().filter(|v| !v.is_empty());
        let line = |k: &str| get(k).and_then(|v| v.parse().ok());
        let pins = PIN_KEYS.iter().any(|k| get(k).is_some());
        Self {
            paused: get(KEY_PINS_BOARD).filter(|b| pins && b != this_board()),
            wol_mac: get("power.wol_mac").as_deref().and_then(parse_mac),
            wol_broadcast: get("power.wol_broadcast").and_then(|v| v.parse().ok()).unwrap_or(Ipv4Addr::BROADCAST),
            chip: get("power.gpio_chip").unwrap_or_else(|| "gpiochip0".into()),
            button_chip: get("power.button_chip").or_else(|| get("power.gpio_chip")).unwrap_or_else(|| "gpiochip0".into()),
            reset_chip: get("power.reset_chip").or_else(|| get("power.gpio_chip")).unwrap_or_else(|| "gpiochip0".into()),
            led_chip: get("power.led_chip").or_else(|| get("power.gpio_chip")).unwrap_or_else(|| "gpiochip0".into()),
            led_bias: get("power.led_bias").unwrap_or_default(),
            button_line: line("power.button_line"),
            reset_line: line("power.reset_line"),
            led_line: line("power.led_line"),
            button_active_low: app.setting_bool("power.button_active_low", false),
            led_active_low: app.setting_bool("power.led_active_low", false),
            press_ms: app.setting_u32("power.press_ms", 300),
            long_ms: app.setting_u32("power.long_ms", 6000),
        }
    }

    /// Is this action set up?
    pub fn can(&self, a: Action) -> bool {
        match a {
            Action::Wake => self.wol_mac.is_some(),
            Action::Press | Action::ForceOff => self.paused.is_none() && self.button_line.is_some(),
            Action::Reset => self.paused.is_none() && self.reset_line.is_some(),
        }
    }
}

const PIN_KEYS: [&str; 3] = ["power.button_line", "power.reset_line", "power.led_line"];

/// Is a pin set at all?
pub fn has_pins(app: &App) -> bool {
    let s = Settings::load(app);
    s.button_line.or(s.reset_line).or(s.led_line).is_some()
}

/// The pins are right for this board: an administrator said so, or just set the first one.
pub fn pins_are_for_this_board(app: &App) -> anyhow::Result<()> {
    app.db.set_setting_quiet(KEY_PINS_BOARD, this_board())
}

/// The pins changed while they wait for a confirmation: now they are right for no board that
/// has a name, so they wait in the first board too.
pub fn pins_changed_unconfirmed(app: &App) -> anyhow::Result<()> {
    const MARK: &str = " (changed since)";
    match Settings::load(app).paused {
        Some(was) if !was.ends_with(MARK) => app.db.set_setting_quiet(KEY_PINS_BOARD, &(was + MARK)),
        _ => Ok(()),
    }
}

/// Confirm the pins (D193). Returns the text for the audit entry; the caller has checked
/// the permission.
pub fn confirm_pins(app: &App) -> Result<String, String> {
    let s = Settings::load(app);
    let Some(was) = &s.paused else { return Err("the power pins are not paused".into()) };
    let pin = |what: &str, chip: &str, line: Option<u32>| line.map(|l| format!(" {what}={chip}/{l}")).unwrap_or_default();
    let pins =
        pin("button", &s.button_chip, s.button_line) + &pin("reset", &s.reset_chip, s.reset_line) + &pin("led", &s.led_chip, s.led_line);
    pins_are_for_this_board(app).map_err(|e| e.to_string())?;
    Ok(format!("{was} -> {}:{pins}", this_board()))
}

/// After a restore: pins from a backup that does not name their board (before D193) can be
/// of another board, so they wait for an administrator.
pub fn restored(db: &crate::db::Db) {
    let get = |k: &str| db.setting(k).ok().flatten().filter(|v| !v.is_empty());
    if get(KEY_PINS_BOARD).is_none() && PIN_KEYS.iter().any(|k| get(k).is_some()) {
        let _ = db.set_setting_quiet(KEY_PINS_BOARD, "the device of the backup");
    }
}

/// `aa:bb:cc:dd:ee:ff`, `AA-BB-…` or twelve hex digits.
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s.trim().chars().filter(|c| !matches!(c, ':' | '-')).collect();
    let grouped = s.contains(':') || s.contains('-');
    if hex.len() != 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) || (grouped && s.trim().len() != 17) {
        return None;
    }
    let mut m = [0u8; 6];
    for (i, b) in m.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    // All-zero, broadcast and multicast addresses are not a network card.
    (m != [0; 6] && m[0] & 1 == 0).then_some(m)
}

pub fn format_mac(m: &[u8; 6]) -> String {
    m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// Six 0xFF bytes, then the MAC address sixteen times.
pub fn magic_packet(mac: &[u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for i in 0..16 {
        p[6 + i * 6..12 + i * 6].copy_from_slice(mac);
    }
    p
}

/// Send the packet three times (it is one unacknowledged datagram) to the
/// broadcast address, on the usual port 9.
pub fn send_wol(mac: &[u8; 6], to: Ipv4Addr, port: u16) -> std::io::Result<()> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.set_broadcast(true)?;
    let p = magic_packet(mac);
    for _ in 0..3 {
        s.send_to(&p, (to, port))?;
    }
    Ok(())
}

/// One button press at a time, whoever asks.
static PRESSING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn helper(app: &App, req: NetdRequest) -> Result<Value, String> {
    if !app.netd.enabled() {
        return Err("the system helper (tapkvm-netd) is not running".into());
    }
    let r = app.netd.request(&req).await.map_err(|e| e.to_string())?;
    if r.ok { Ok(r.data) } else { Err(r.error.unwrap_or_else(|| "failed".into())) }
}

/// Do it. Returns a sentence for the person who asked. The caller has
/// checked the permission and writes the audit entry.
pub async fn act(app: &App, a: Action) -> Result<String, String> {
    let s = Settings::load(app);
    match a {
        Action::Wake => {
            let mac = s.wol_mac.ok_or("Wake-on-LAN is not set up: enter the source's MAC address (Settings → Remote control → Power)")?;
            let to = s.wol_broadcast;
            tokio::task::spawn_blocking(move || send_wol(&mac, to, 9))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("could not send the wake packet: {e}"))?;
            Ok(format!("wake packet sent to {}", format_mac(&mac)))
        }
        Action::Press | Action::ForceOff | Action::Reset => {
            let (chip, line, ms, what) = match a {
                Action::Reset => (&s.reset_chip, s.reset_line, s.press_ms, "reset button pressed"),
                Action::ForceOff => (&s.button_chip, s.button_line, s.long_ms, "power button held"),
                _ => (&s.button_chip, s.button_line, s.press_ms, "power button pressed"),
            };
            let line = line.ok_or(if a == Action::Reset {
                "the reset button is not wired up (Settings → Remote control → Power)"
            } else {
                "the power button is not wired up (Settings → Remote control → Power)"
            })?;
            if let Some(was) = &s.paused {
                return Err(format!(
                    "the power pins were set for {was}, and this is {}: check the wiring, then confirm the pins (Settings → Remote control → Power)",
                    this_board()
                ));
            }
            let Ok(_guard) = PRESSING.try_lock() else {
                return Err("a button is being pressed right now: wait for it to finish".into());
            };
            helper(app, NetdRequest::GpioPulse { chip: chip.clone(), line, active_low: s.button_active_low, ms }).await?;
            Ok(format!("{what} for {ms} ms"))
        }
    }
}

/// Is the source on, by its power LED? `None` = no LED wired, or unreadable.
pub async fn led(app: &App) -> Option<bool> {
    let s = Settings::load(app);
    let line = s.led_line.filter(|_| s.paused.is_none())?;
    helper(app, NetdRequest::GpioRead { chip: s.led_chip, line, active_low: s.led_active_low, bias: s.led_bias }).await.ok()?["active"]
        .as_bool()
}

/// Read one line as given (the LED test before saving, D134).
pub async fn read_line(app: &App, chip: String, line: u32, active_low: bool, bias: String) -> Result<bool, String> {
    let r = helper(app, NetdRequest::GpioRead { chip, line, active_low, bias }).await?;
    r["active"].as_bool().ok_or_else(|| "no answer from the helper".to_string())
}

/// The board's chips and lines, through the root helper (D134).
pub async fn gpio_list(app: &App) -> Result<Value, String> {
    helper(app, NetdRequest::GpioList).await
}

/// The board profile's suggested pins (D134), for "Use board defaults".
pub fn board_defaults() -> Value {
    let b = crate::board::current();
    let pin = |p: &Option<crate::board::GpioPin>| p.as_ref().map(|p| json!({ "chip": p.chip, "line": p.line, "pin": p.pin }));
    json!({
        "board": b.name,
        "button": pin(&b.gpio.power_button), "reset": pin(&b.gpio.reset_button), "led": pin(&b.gpio.power_led),
        "serial": if b.serial.uart.is_empty() { Value::Null } else { json!({ "uart": b.serial.uart, "pins": b.serial.pins, "note": b.serial.note }) },
    })
}

/// Status and settings as the admin page and the command line show them.
pub async fn json(app: &App) -> Value {
    let s = Settings::load(app);
    let state = match led(app).await {
        Some(true) => "on",
        Some(false) => "off",
        None => "unknown",
    };
    json!({
        "state": state,
        "actions": Action::ALL.iter().map(|a| json!({
            "id": a.as_str(), "label": a.label(), "available": s.can(*a), "disruptive": a.disruptive(),
        })).collect::<Vec<_>>(),
        "wol_mac": s.wol_mac.as_ref().map(format_mac).unwrap_or_default(),
        "wol_broadcast": if s.wol_broadcast == Ipv4Addr::BROADCAST { String::new() } else { s.wol_broadcast.to_string() },
        "gpio_chip": s.chip, "chips": crate::netd_gpio::chips(),
        "button_chip": s.button_chip, "reset_chip": s.reset_chip, "led_chip": s.led_chip, "led_bias": s.led_bias,
        "board_defaults": board_defaults(),
        "button_line": s.button_line, "reset_line": s.reset_line, "led_line": s.led_line,
        "button_active_low": s.button_active_low, "led_active_low": s.led_active_low,
        "press_ms": s.press_ms, "long_ms": s.long_ms,
        "pins_paused": s.paused.as_ref().map(|was| json!({ "was": was, "now": this_board() })),
    })
}

/// The settings the API accepts, with the database key of each.
pub const SETTING_KEYS: [(&str, &str); 14] = [
    ("wol_mac", "power.wol_mac"),
    ("wol_broadcast", "power.wol_broadcast"),
    ("gpio_chip", "power.gpio_chip"),
    ("button_chip", "power.button_chip"),
    ("reset_chip", "power.reset_chip"),
    ("led_chip", "power.led_chip"),
    ("led_bias", "power.led_bias"),
    ("button_line", "power.button_line"),
    ("reset_line", "power.reset_line"),
    ("led_line", "power.led_line"),
    ("button_active_low", "power.button_active_low"),
    ("led_active_low", "power.led_active_low"),
    ("press_ms", "power.press_ms"),
    ("long_ms", "power.long_ms"),
];

/// Check a settings change (`null` or `""` clears a value). Returns
/// (key, Some(value) to store | None to delete).
pub fn validate(body: &serde_json::Map<String, Value>) -> Result<Vec<(&'static str, Option<String>)>, String> {
    let mut out = vec![];
    for (k, v) in body {
        let key = SETTING_KEYS.iter().find(|(a, _)| a == k).map(|(_, db)| *db).ok_or_else(|| format!("unknown setting: {k}"))?;
        let text = match v {
            Value::Null => String::new(),
            Value::String(s) => s.trim().to_string(),
            Value::Bool(b) => (if *b { "1" } else { "0" }).to_string(),
            Value::Number(n) => n.to_string(),
            _ => return Err(format!("{k}: unexpected value")),
        };
        if text.is_empty() {
            out.push((key, None));
        } else {
            out.push((key, Some(crate::config_schema::validate(key, &text)?)));
        }
    }
    // One pin can't be two things.
    Ok(out)
}

/// After a change: the three lines must differ.
pub fn lines_distinct(s: &Settings) -> Result<(), String> {
    // (chip, line): the same number on two chips is two pins (D134).
    let l: Vec<(&str, u32)> = [(&s.button_chip, s.button_line), (&s.reset_chip, s.reset_line), (&s.led_chip, s.led_line)]
        .into_iter()
        .filter_map(|(c, l)| l.map(|l| (c.as_str(), l)))
        .collect();
    for (i, a) in l.iter().enumerate() {
        if l[i + 1..].contains(a) {
            return Err(format!(
                "GPIO line {} of {} is chosen twice: the power button, the reset button and the LED need a pin each",
                a.1, a.0
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_addresses() {
        let m = [0x00, 0x1a, 0x2b, 0x3c, 0x4d, 0x5e];
        for ok in ["00:1a:2b:3c:4d:5e", "00-1A-2B-3C-4D-5E", "001a2b3c4d5e", " 00:1A:2b:3C:4d:5E "] {
            assert_eq!(parse_mac(ok), Some(m), "{ok}");
        }
        for bad in [
            "",
            "00:1a:2b:3c:4d",
            "00:1a:2b:3c:4d:5e:6f",
            "00:1a:2b:3c:4d:zz",
            "0:1a:2b:3c:4d:5e0",
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
            "01:00:5e:00:00:01",
            "00:1a:2b:3c:4d:5e; rm",
        ] {
            assert_eq!(parse_mac(bad), None, "{bad}");
        }
        assert_eq!(format_mac(&m), "00:1a:2b:3c:4d:5e");
    }

    #[test]
    fn the_magic_packet_is_the_standard_one() {
        let m = [1, 2, 3, 4, 5, 6];
        let p = magic_packet(&m);
        assert_eq!(p.len(), 102);
        assert_eq!(p[..6], [0xFF; 6]);
        assert!(p[6..].chunks(6).all(|c| c == m) && p[6..].chunks(6).count() == 16);
    }

    /// The packet really goes out: sent to a local socket instead of the network.
    #[test]
    fn wake_packets_are_sent() {
        let rx = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        rx.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
        let m = [0x02, 0, 0, 0xaa, 0xbb, 0xcc];
        send_wol(&m, Ipv4Addr::LOCALHOST, rx.local_addr().unwrap().port()).unwrap();
        let mut buf = [0u8; 200];
        for _ in 0..3 {
            let (n, _) = rx.recv_from(&mut buf).unwrap();
            assert_eq!(buf[..n], magic_packet(&m));
        }
    }

    #[test]
    fn actions_and_what_needs_wiring() {
        for a in Action::ALL {
            assert_eq!(Action::parse(a.as_str()), Some(a));
        }
        assert_eq!(Action::parse("explode"), None);
        assert!(Action::ForceOff.disruptive() && Action::Reset.disruptive() && !Action::Press.disruptive() && !Action::Wake.disruptive());
        let none = Settings {
            wol_mac: None,
            wol_broadcast: Ipv4Addr::BROADCAST,
            chip: "gpiochip0".into(),
            button_chip: "gpiochip0".into(),
            reset_chip: "gpiochip0".into(),
            led_chip: "gpiochip0".into(),
            led_bias: String::new(),
            button_line: None,
            reset_line: None,
            led_line: None,
            button_active_low: false,
            led_active_low: false,
            press_ms: 300,
            long_ms: 6000,
            paused: None,
        };
        assert!(Action::ALL.iter().all(|a| !none.can(*a)), "nothing works until it is set up");
        let s = Settings { button_line: Some(17), ..none.clone() };
        assert!(s.can(Action::Press) && s.can(Action::ForceOff) && !s.can(Action::Reset) && !s.can(Action::Wake));
        assert!(lines_distinct(&Settings { button_line: Some(17), reset_line: Some(27), led_line: Some(22), ..none.clone() }).is_ok());
        assert!(lines_distinct(&Settings { button_line: Some(17), led_line: Some(17), ..none.clone() }).is_err());
        // D134: the same line number on two chips is two different pins.
        assert!(lines_distinct(&Settings { button_line: Some(22), led_line: Some(22), led_chip: "gpio2".into(), ..none.clone() }).is_ok());
        assert!(lines_distinct(&Settings { button_line: Some(22), led_line: Some(22), ..none.clone() }).is_err());
        assert!(lines_distinct(&none).is_ok());
    }
}
