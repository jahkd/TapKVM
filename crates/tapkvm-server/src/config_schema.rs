//! Every runtime setting in one place (DECISIONS.md D64): name, type, range,
//! default, description, and whether it's security-relevant. Used by the
//! UCI-style command line (`tapkvm-server admin config show|get|set|commit…`) and
//! checked by tests so it can't drift from the code:
//!
//! * every `setting("…")` key read anywhere in `src/` must be listed here
//!   (as editable or internal): test `every_setting_key_is_in_the_schema`;
//! * validation reuses the same rules the admin page uses (session, storage,
//!   syslog, clock, alerts validators), so the two can't disagree.
//!
//! Security-relevant keys can only be changed by root (control socket peer
//! check) and are audited like every other change.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Float {
        min: f64,
        max: f64,
    },
    Enum {
        values: &'static [&'static str],
    },
    /// Free text checked by a named rule in [`validate`].
    Text {
        rule: &'static str,
    },
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Key {
    pub key: &'static str,
    pub kind: Kind,
    /// Default shown by `config show`; empty = none / automatic.
    pub default: &'static str,
    pub help: &'static str,
    /// Root only, and shown as such (sign-in, encryption, remote control, time trust…).
    pub security: bool,
    /// Value is a secret: never printed (shown as `(set)`).
    pub secret: bool,
}

const fn k(key: &'static str, kind: Kind, default: &'static str, help: &'static str) -> Key {
    Key { key, kind, default, help, security: false, secret: false }
}
const fn sec(key: &'static str, kind: Kind, default: &'static str, help: &'static str) -> Key {
    Key { key, kind, default, help, security: true, secret: false }
}
const B: Kind = Kind::Bool;
const fn int(min: i64, max: i64) -> Kind {
    Kind::Int { min, max }
}
const fn en(values: &'static [&'static str]) -> Kind {
    Kind::Enum { values }
}
const fn text(rule: &'static str) -> Kind {
    Kind::Text { rule }
}

pub const EDID_CHOICES: &[&str] = &["auto", "720p-auto", "720p30", "1080p30", "1080p25", "1080p24", "720p60", "720p50"];

/// Editable settings, grouped by section (the part before the first dot).
pub const SCHEMA: &[Key] = &[
    // video / quality
    k(
        "video.edid_profile",
        en(EDID_CHOICES),
        "720p-auto",
        "HDMI-in mode offered to the source. 720p-auto finds the rate that the source sends",
    ),
    k("video.edid_color", en(&["auto", "rgb"]), "auto", "colour formats offered to the HDMI source: auto (RGB and YCbCr) or rgb only"),
    k(
        "video.card_mode",
        text("card_mode"),
        "auto",
        "mode of a USB or PCIe capture card: auto, or a size and a frame rate like 1920x1080@30",
    ),
    k(
        "video.max_mode",
        en(crate::pipeline::limit::MaxMode::NAMES),
        "auto",
        "largest video that viewers get. auto is what the encoder can do. More than 1080p30 is used only while each viewer can play it",
    ),
    k(
        crate::pipeline::second::SecondStream::KEY,
        en(crate::pipeline::second::SecondStream::NAMES),
        "auto",
        "a second, lighter stream (720p at 30) for viewers that cannot follow the main one. auto uses it where the encoder has room for both",
    ),
    k(
        "video.encoder_mode",
        text("encoder_mode"),
        "",
        "video encoder: auto, software, or a GStreamer element like nvh264enc (empty = [video] encoder of the config file)",
    ),
    k("video.edid_force", B, "0", "offer only the chosen mode to the HDMI source, like a one-mode dummy plug"),
    k("quality.auto", B, "1", "adapt quality to viewers and Wi-Fi"),
    k("quality.pinned_level", int(0, 3), "0", "fixed quality level when quality.auto=0 (0 = best)"),
    k(
        "quality.budget_kbps",
        int(1000, 200_000),
        "",
        "upload budget for all viewers together, kbit/s (empty = the config file's, 16000 by default). Automatic quality lowers it for a while when the network cannot carry it",
    ),
    k(
        "server.max_viewers",
        int(1, 100),
        "",
        "how many can watch at the same time, apps and browser previews together (empty = the config file's, 6 by default). It counts from the next viewer on",
    ),
    k("audio.enabled", B, "1", "capture and stream HDMI audio"),
    // serial console of the source (D76)
    sec("console.enabled", B, "0", "serial console of the HDMI source in the admin page"),
    sec("console.port", text("serial_port"), "", "serial port the source's console is connected to, e.g. /dev/ttyUSB0"),
    k("console.baud", en(&["9600", "19200", "38400", "57600", "115200"]), "115200", "serial console speed"),
    // power control of the source (D75)
    sec(
        "firewall.enabled",
        B,
        "0",
        "Firewall: only the ports TapKVM serves (and your own rules) are reachable. From the command line turn it on with `admin firewall on`, which undoes it unless you confirm you can still connect",
    ),
    sec("power.wol_mac", text("mac"), "", "Wake-on-LAN: MAC address of the HDMI source's network card"),
    k("power.wol_broadcast", text("ipv4"), "", "Wake-on-LAN: broadcast address to send to (empty = 255.255.255.255)"),
    sec("power.gpio_chip", text("gpio_chip"), "gpiochip0", "GPIO chip the power wiring is on"),
    sec("power.button_line", int(0, 511), "", "GPIO line that presses the source's power button (empty = not wired)"),
    sec("power.reset_line", int(0, 511), "", "GPIO line that presses the source's reset button (empty = not wired)"),
    sec("power.led_line", int(0, 511), "", "GPIO line that reads the source's power LED (empty = not wired)"),
    sec("power.button_active_low", B, "0", "the button lines press when driven low"),
    k("power.led_active_low", B, "0", "the LED line reads low when the source is on"),
    // D134: each line on its own chip (Rockchip, Allwinner and Jetson headers span several).
    sec("power.button_chip", text("gpio_chip"), "", "GPIO chip of the power-button line (empty = power.gpio_chip)"),
    sec("power.reset_chip", text("gpio_chip"), "", "GPIO chip of the reset-button line (empty = power.gpio_chip)"),
    sec("power.led_chip", text("gpio_chip"), "", "GPIO chip of the power-LED line (empty = power.gpio_chip)"),
    k("power.led_bias", en(&["", "pull-up", "pull-down", "none"]), "", "pull resistor on the LED line (empty = as the board leaves it)"),
    k("power.press_ms", int(100, 2000), "300", "length of a normal button press (ms)"),
    k("power.long_ms", int(3000, 15000), "6000", "length of the long press that forces the source off (ms)"),
    // remote keyboard/mouse
    sec("kvm.enabled", B, "0", "remote keyboard/mouse for the HDMI source"),
    k(
        "kvm.mouse_mode",
        en(&["absolute", "relative"]),
        "relative",
        "mouse type presented to the source: relative (a plain USB mouse, the default) or absolute (exact, for a computer that takes it)",
    ),
    k(
        "kvm.usb_layout",
        en(&["device", "computer"]),
        "device",
        "USB device shown to the source: device (for a DVR and all others) or computer (BIOS keyboard, side buttons, all keys, media keys)",
    ),
    k(
        "kvm.split_clicks",
        B,
        "0",
        "absolute mouse: send the buttons and the wheel from a relative mouse, for a Linux source that ignores them",
    ),
    k("kvm.rel_step", int(1, 127), "8", "relative mouse: largest step per report"),
    Key { kind: Kind::Float { min: 0.1, max: 10.0 }, ..k("kvm.rel_scale", B, "1.0", "relative mouse: speed factor") },
    k("kvm.usb_speed", en(&["full", "high", "super"]), "full", "USB speed of the gadget (full = USB 1.1, most tolerant)"),
    k("kvm.usb_power", en(&["self", "bus"]), "self", "self = own power supply, bus = powered by the source's USB port"),
    k("kvm.jiggle_secs", int(0, 3600), "0", "keep-awake: move the mouse a hair every N seconds while nobody controls (0 = off)"),
    k("kvm.usb_ma", int(2, 900), "", "current requested from the source's USB port (mA)"),
    sec("kvm.media", B, "0", "virtual media: add a USB drive to the keyboard/mouse gadget that disk images can be inserted into"),
    k(
        "kvm.layout",
        en(&["us", "uk", "de", "fr", "es", "it"]),
        "us",
        "keyboard layout the HDMI source is set to (for Send text, paste and macros)",
    ),
    k(
        "kvm.type_delay_ms",
        int(0, 200),
        "10",
        "pause after each key while typing text or a macro (ms). Raise it if the source drops characters",
    ),
    sec(
        "kvm.adapter",
        en(&["gadget", "ch9329", "bridge"]),
        "gadget",
        "what plays keyboard/mouse: this board's USB port, a CH9329 module, or a TapKVM HID bridge",
    ),
    sec("kvm.serial_port", text("serial_port"), "", "serial port of the adapter, e.g. /dev/ttyUSB0 or /dev/serial/by-id/…"),
    k(
        "kvm.serial_baud",
        en(&["9600", "19200", "38400", "57600", "115200"]),
        "",
        "serial speed (empty = the adapter's usual: CH9329 9600, bridge 115200)",
    ),
    // sign-in rules (D135)
    sec(
        "auth.require_totp",
        B,
        "0",
        "accounts that can make serious changes must use an authenticator: without one they can sign in, but not elevate",
    ),
    sec("auth.password_min_length", int(8, 64), "8", "shortest password allowed for new and changed passwords"),
    // sign-in sessions (D56)
    sec("session.max_hours", int(1, 24), "12", "admin-page session length (hours)"),
    sec("session.idle_minutes", int(5, 120), "30", "sign out after this much inactivity (minutes)"),
    sec("session.elevated_minutes", int(5, 60), "20", "elevated mode lasts (minutes)"),
    sec(
        "session.app_token_days",
        int(1, 365),
        "90",
        "desktop/TV app sign-ins last (days). A lower value also shortens sign-ins already issued",
    ),
    // encryption (D59, D62)
    sec("tls.cipher_order", en(&["auto", "chacha", "aes"]), "auto", "preferred TLS cipher. Every choice is encrypted"),
    sec("stream.plain_lan", B, "0", "UNENCRYPTED video for apps on the local network (fails a security check)"),
    sec("stream.plain_port", int(1024, 65535), "8090", "port of the unencrypted LAN stream"),
    // Home Assistant (D43), checked by ha::validate (G13).
    k("ha.rtsp_enabled", B, "0", "camera stream (RTSP) for Home Assistant and other players"),
    k("ha.rtsp_port", int(1024, 65535), "8554", "camera stream port"),
    k("ha.mqtt_enabled", B, "0", "status card in Home Assistant over MQTT"),
    k("ha.mqtt_host", text("ha"), "", "MQTT broker host name or IP"),
    k("ha.mqtt_port", int(1, 65535), "1883", "MQTT broker port"),
    k("ha.mqtt_user", text("ha"), "", "MQTT user name"),
    Key { secret: true, ..k("ha.mqtt_password", text("ha"), "", "MQTT password") },
    k("ha.mqtt_prefix", text("ha"), "homeassistant", "Home Assistant discovery prefix"),
    sec("ha.allow_control", B, "0", "let Home Assistant switch recording, rescan the input, wake the source and press its power button"),
    // Lists kept as JSON (G13): reachable with `admin config`, part of `config export`.
    sec(
        "firewall.rules",
        text("firewall_rules"),
        "",
        "your own firewall rules, JSON [{port, proto, from, note}] (Settings → Network → Firewall)",
    ),
    k("kvm.macros", text("kvm_macros"), "", "keyboard macros, JSON [{name, script}] (Settings → Remote control → Macros)"),
    // Web terminal (D66)
    sec("terminal.enabled", B, "0", "web terminal in the admin page (a shell on the device)"),
    sec("terminal.user", text("linux_users"), "", "Linux account(s) the web terminal may run as, separated by spaces"),
    // storage (D21)
    k("storage.flush_minutes", int(5, 60), "10", "save the RAM database to the system disk every … minutes"),
    sec("storage.security_flush_seconds", int(10, 120), "10", "save within … seconds after a security change (audit)"),
    sec("storage.auto", B, "1", "storage settings follow the hardware: memory and system disk, re-checked at every start"),
    sec("storage.journal_on_sd", B, "0", "keep the system log on the system disk (survives reboots)"),
    k("storage.journal_sync_minutes", int(5, 60), "15", "system log on disk: write every … minutes"),
    k("storage.journal_max_mb", int(16, 256), "64", "system log on disk: size limit (MB)"),
    // time (D40)
    sec("clock.https_enabled", B, "1", "correct an unsynchronised clock from HTTPS time sources"),
    sec("clock.https_sources", text("https_sources"), "", "comma-separated https:// URLs (max 6)"),
    sec("clock.ntp_servers", text("ntp_servers"), "", "extra NTP servers, comma-separated (max 10)"),
    sec("clock.browser_fix", B, "1", "let an admin's browser correct an unsynchronised clock at sign-in"),
    // logs and alerts (G8, G18)
    sec("syslog.target", text("syslog_target"), "", "forward the log to host[:port] over UDP (empty = off)"),
    k("syslog.min_level", en(&["info", "warn", "error"]), "info", "lowest level forwarded"),
    sec(
        "audit.forward.target",
        text("audit_target"),
        "",
        "copy every audit entry to udp://, tcp://, tls:// host:port or an https:// webhook (empty = off)",
    ),
    sec("audit.forward.tls_fingerprint", text("fingerprint"), "", "SHA-256 of a self-signed collector's certificate (tls://)"),
    k("alerts.min_level", en(&["warn", "error"]), "error", "lowest level that triggers an alert"),
    k("alerts.address_change", B, "0", "also send an alert when this device gets another network address"),
    sec("alerts.webhook_url", text("alert"), "", "POST alerts as JSON to this URL"),
    sec("alerts.ntfy_url", text("alert"), "", "ntfy topic URL"),
    sec("alerts.smtp_url", text("alert"), "", "SMTP server (smtps://host:465 or smtp://host:587)"),
    sec("alerts.smtp_user", text("alert"), "", "SMTP user"),
    Key { secret: true, ..sec("alerts.smtp_password", text("alert"), "", "SMTP password") },
    k("alerts.email_from", text("alert"), "", "sender address"),
    k("alerts.email_to", text("alert"), "", "recipient address"),
    // backups and recordings (G9, G13)
    // scheduled jobs and automations (D100)
    sec("job.packages.every", en(&["off", "daily", "weekly"]), "daily", "check for package updates (refreshes the lists)"),
    sec("job.lynis_update.every", en(&["off", "daily", "weekly"]), "daily", "install the newest signed Lynis release"),
    sec("job.tunnel_update.every", en(&["off", "daily", "weekly"]), "daily", "install Cloudflare's newest cloudflared for remote access"),
    sec("job.lynis_scan.every", en(&["off", "daily", "weekly", "monthly"]), "weekly", "run a Lynis security scan"),
    sec("job.health.every", en(&["off", "hourly", "daily"]), "hourly", "disk and system health check"),
    sec("job.disk_read.every", en(&["off", "weekly", "monthly"]), "monthly", "read test of the system disk"),
    sec("job.restarts.every", en(&["off", "daily", "weekly"]), "daily", "list services still running replaced libraries (needrestart)"),
    sec("job.hardware.every", en(&["off", "hourly", "daily"]), "hourly", "audit hardware that appeared or went"),
    sec(
        "update.github_repo",
        text("github_repo"),
        "",
        "GitHub repository (owner/name) whose signed releases this device updates from. Empty = the one this build names (if any), off = none",
    ),
    sec(
        "update.github_auto",
        B,
        "1",
        "install a newer GitHub release by itself, 03:00-05:00 local time while nobody uses the box (never an install from a .deb or .rpm)",
    ),
    sec("job.update_check.every", en(&["off", "daily", "weekly"]), "daily", "look for a newer signed release on GitHub"),
    sec("job.reboot_daily.every", en(&["off", "daily"]), "off", "restart the device every day, 03:00-05:00 local time"),
    sec("job.reboot_weekly.every", en(&["off", "weekly"]), "off", "restart the device every week, 03:00-05:00 local time"),
    sec("job.system_updates.every", en(&["off", "monthly"]), "off", "install all updates of the operating system once a month"),
    sec(
        "sysupdates.day",
        text("update_day"),
        "first-sunday",
        "day of the monthly system updates: first, second, third, fourth or last and a weekday (first-sunday), or 1 to 31",
    ),
    sec("sysupdates.from", text("clock_time"), "03:00", "system updates start after this local time (HH:MM)"),
    sec("sysupdates.to", text("clock_time"), "05:00", "system updates and their restart start before this local time (HH:MM)"),
    sec(
        "sysupdates.restart",
        en(&["ask", "needed", "never"]),
        "ask",
        "restart after system updates that need it: ask a person, by itself in the same time, or never",
    ),
    sec("job.hardening.every", en(&["off", "daily", "weekly"]), "daily", "put back hardening fixes that changed back"),
    k("auto.black_picture", B, "1", "tell viewers when the source sends an all-black picture"),
    k("backup.schedule", en(&["off", "daily", "weekly"]), "off", "automatic backups"),
    k("backup.dir", text("dir"), "", "backup directory (absolute, ideally a USB drive)"),
    k("backup.keep", int(1, 100), "7", "backups to keep"),
    k("recording.dir", text("dir"), "", "recording directory (empty = RAM)"),
    // Home Assistant (D43)
    sec("ha.rtsp_allow_public", B, "0", "camera stream: accept addresses outside the home network/VPN"),
];

/// Settings kept by TapKVM itself: shown read-only, never set from the CLI.
pub const INTERNAL: &[(&str, &str)] = &[
    ("audit.anchor", "where the audit chain starts after old entries were deleted"),
    ("audit.anchor_ts", "time of the newest audit entry deleted by age"),
    ("lynis.accepted", "Lynis findings accepted as known risks, with the reason"),
    ("network.last_hostname", "the hostname of this device at the last check, to notice a change"),
    ("hw.last_board", "the board seen at the last start, to notice a change"),
    ("hw.last_device", "a digest of the serial number of the last device, to notice a copied card"),
    ("power.pins_board", "the board that the power pins were set for (confirm them in the power settings)"),
    ("network.last_addresses", "the private network addresses of this device at the last check, to notice a change"),
    ("video.edid_learned", "720p rate the last HDMI source locked on"),
    ("video.encoder_speed", "how fast the video encoder of this computer is, measured once"),
    ("video.edid_fallback", "automatic 1080p25 fallback memory (reset: set video.edid_profile)"),
    ("backup.last", "time of the last backup, by hand or scheduled"),
    ("backup.last_scheduled", "time of the last scheduled backup (the schedule counts from it)"),
    ("backup.last_download", "time of the last downloaded backup"),
    ("backup.last_error", "last automatic backup error"),
    ("backup.last_audited_error", "the failure of the scheduled backup that is already in the audit trail"),
    ("clock.last_good", "last known good time (never-backwards floor)"),
    ("ha.node_id", "Home Assistant device id"),
    ("health.probe", "watchdog health probe"),
    ("metrics.token_hash", "hash of the metrics token (secret)"),
    ("prune.basis", "log pruning bookkeeping"),
    ("compliance.fix_results_seen", "newest background-fix result already in the audit trail"),
    ("hw.last", "the hardware seen at the last start"),
    ("meta.version", "TapKVM version that last used this database"),
    ("meta.known_keys", "settings that version knew, for restoring backups"),
    ("hardening.applied", "hardening fixes an admin applied, kept in place by a job"),
    ("tunnel.foreign_routes", "routes of the tunnel that are not from TapKVM and that the audit trail has already"),
    ("tools.offered", "the security tools were offered to this device once"),
    ("update.reported", "the last update outcome already written to the audit trail"),
    ("update.github_last", "what the last GitHub update check found"),
    ("update.check_reported", "the last update check finding already written to the audit trail"),
    ("update.github_failed", "versions whose update failed here. They are never installed automatically again"),
    ("version.running", "the version that ran last, to notice an install from outside the admin page"),
    ("version.history", "the last 10 version changes and what installed them"),
    ("job.health.data", "the last health check's result"),
    ("job.disk_read.data", "where the next read test of the system disk goes on, and the places it could not read"),
    ("job.hardware.data", "the hardware parts seen at the last watch, to compare with"),
    ("job.packages.data", "the last package-update check"),
    ("sysupdates.state", "the last run of the system updates and the restart that it needs"),
    ("shares.list", "network shares (change on System → Storage & backup → Network shares)"),
];

/// A job's run bookkeeping (`job.<id>.last` etc., D100): kept by TapKVM.
pub fn is_job_record(key: &str) -> bool {
    key.strip_prefix("job.").and_then(|r| r.split_once('.')).is_some_and(|(_, f)| f != "every")
}

/// An accepted risk (`risk.<code>[.<target>]`, D142): kept by TapKVM, reset
/// from the admin page (`POST /api/risk/reset`).
pub fn is_risk_record(key: &str) -> bool {
    key.strip_prefix("risk.").is_some_and(|r| crate::risk::ALL.iter().any(|x| r == x.code || r.starts_with(&format!("{}.", x.code))))
}

pub fn find(key: &str) -> Option<&'static Key> {
    SCHEMA.iter().find(|k| k.key == key)
}

/// Settings that hold web addresses, one or more with commas between them. An
/// address can hold a key (a webhook's path, for example).
const ADDRESSES: &[&str] = &["alerts.webhook_url", "alerts.ntfy_url", "alerts.smtp_url", "audit.forward.target", "clock.https_sources"];

/// The value of a setting for the audit trail and the log: without its secrets.
pub fn shown(key: &str, value: &str) -> String {
    if find(key).is_some_and(|s| s.secret) {
        "(secret)".into()
    } else if ADDRESSES.contains(&key) {
        value.split(',').map(crate::lists::shown_address).collect::<Vec<_>>().join(",")
    } else {
        value.into()
    }
}

/// The time from start to end of the system updates: at least
/// [`crate::os_updates::SHORTEST_MINUTES`]. For a change of one of the two;
/// `vals` are the settings after it (`None`: the default counts).
pub fn check_update_window(vals: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    use crate::os_updates::{KEY_FROM, KEY_TO, SHORTEST_MINUTES, window};
    let at = |k: &str| {
        let default = find(k).map_or("", |s| s.default);
        vals(k).as_deref().and_then(window::parse_time).or_else(|| window::parse_time(default)).unwrap_or(0)
    };
    if window::minutes(at(KEY_FROM), at(KEY_TO)) < SHORTEST_MINUTES {
        return Err(format!("the time from start to end must be at least {SHORTEST_MINUTES} minutes"));
    }
    Ok(())
}

/// Check a value for `key` with the same rules as the admin page. Returns the
/// normalised value to store.
pub fn validate(key: &str, value: &str) -> Result<String, String> {
    let s = find(key).ok_or_else(|| {
        if INTERNAL.iter().any(|(k, _)| *k == key) || is_job_record(key) || is_risk_record(key) {
            format!("{key} is kept by TapKVM itself and cannot be set")
        } else {
            format!("unknown setting {key} (see `tapkvm-server admin config show`)")
        }
    })?;
    // Secrets are kept byte for byte (item 16 F6): edge spaces belong to a
    // password; only line breaks and NUL are refused (line-based files).
    let v = if s.secret { value } else { value.trim() };
    if s.secret {
        if v.contains(['\n', '\r', '\0']) {
            return Err(format!("{key}: line breaks are not allowed"));
        }
    } else if v.chars().any(|c| c.is_control()) {
        return Err(format!("{key}: control characters are not allowed"));
    }
    match s.kind {
        Kind::Bool => match v {
            "1" | "true" | "on" | "yes" => Ok("1".into()),
            "0" | "false" | "off" | "no" => Ok("0".into()),
            _ => Err(format!("{key}: use 1/0 (or on/off)")),
        },
        Kind::Int { min, max } => {
            if v.is_empty() && s.default.is_empty() {
                return Ok(String::new());
            }
            match v.parse::<i64>() {
                Ok(n) if (min..=max).contains(&n) => Ok(n.to_string()),
                _ => Err(format!("{key}: a whole number {min}–{max}")),
            }
        }
        Kind::Float { min, max } => match v.parse::<f64>() {
            Ok(n) if (min..=max).contains(&n) => Ok(n.to_string()),
            _ => Err(format!("{key}: a number {min}–{max}")),
        },
        Kind::Enum { values } => {
            if values.contains(&v) {
                Ok(v.into())
            } else {
                Err(format!("{key}: one of {}", values.join(", ")))
            }
        }
        Kind::Text { rule } => {
            let list = || v.split(',').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>();
            match rule {
                "mac" => match crate::power::parse_mac(v) {
                    _ if v.is_empty() => Ok(String::new()),
                    Some(m) => Ok(crate::power::format_mac(&m)),
                    None => Err(format!("{key}: not a network card address (like 00:1a:2b:3c:4d:5e)")),
                },
                "card_mode" => {
                    if v == "auto" || crate::v4l2::parse_choice(v).is_some() {
                        Ok(v.to_string())
                    } else {
                        Err(format!("{key}: auto, or a size and a frame rate like 1920x1080@30"))
                    }
                }
                "encoder_mode" => match crate::encoders::Mode::parse(v) {
                    Some(_) => Ok(v.to_string()),
                    None => Err(format!("{key}: auto, software, or an encoder like nvh264enc (System → Hardware shows them)")),
                },
                "ipv4" => {
                    if v.is_empty() || v.parse::<std::net::Ipv4Addr>().is_ok() {
                        Ok(v.to_string())
                    } else {
                        Err(format!("{key}: not an IPv4 address"))
                    }
                }
                "gpio_chip" => {
                    if crate::netd_gpio::valid_chip_ref(v) {
                        Ok(v.to_string())
                    } else {
                        Err(format!("{key}: a chip name like gpiochip0, or its label like pinctrl-bcm2835"))
                    }
                }
                "serial_port" => {
                    if v.is_empty() || crate::kvm::adapter::valid_port(v) {
                        Ok(v.to_string())
                    } else {
                        Err(format!(
                            "{key}: not a serial port (use /dev/ttyUSB0, /dev/ttyACM0, /dev/serial0 or a /dev/serial/by-id/… name)"
                        ))
                    }
                }
                "https_sources" => {
                    let l = crate::lists::urls(list());
                    if let Some(b) = l.iter().find(|u| !crate::timefix::valid_source(u)) {
                        return Err(format!("{key}: not an https:// URL: {b}"));
                    }
                    if l.len() > 6 {
                        return Err(format!("{key}: at most 6"));
                    }
                    Ok(l.join(","))
                }
                "ntp_servers" => {
                    let l = crate::lists::hosts(list());
                    if let Some(b) = l.iter().find(|x| !crate::netd_time::valid_server(x)) {
                        return Err(format!("{key}: not a host name or IP: {b}"));
                    }
                    if l.len() > 10 {
                        return Err(format!("{key}: at most 10"));
                    }
                    Ok(l.join(","))
                }
                "update_day" => match crate::os_updates::window::Day::parse(&v.to_lowercase()) {
                    Some(d) => Ok(d.key()),
                    None => Err(format!("{key}: first, second, third, fourth or last with a weekday (first-sunday), or 1 to 31")),
                },
                "clock_time" => match crate::os_updates::window::parse_time(v) {
                    Some(t) => Ok(crate::os_updates::window::time_text(t)),
                    None => Err(format!("{key}: a time from 00:00 to 23:59")),
                },
                "syslog_target" => crate::syslog::normalize_target(v).map(|_| v.to_string()),
                "audit_target" => crate::audit_forward::parse_target(v).map(|_| v.to_string()),
                "fingerprint" => crate::audit_forward::parse_fingerprint(v).map(|_| v.to_string()),
                "ha" => crate::ha::validate(key.trim_start_matches("ha."), value),
                "firewall_rules" => crate::firewall::parse_rules_as_typed(v)
                    .map(|r| if r.is_empty() { String::new() } else { serde_json::to_string(&r).unwrap_or_default() }),
                "kvm_macros" => crate::kvm::typing::validate_macros_json(v),
                "alert" => crate::alerts::validate(key.trim_start_matches("alerts."), v),
                "linux_users" => {
                    let n = v.split_whitespace().count();
                    if n <= crate::terminal::MAX_ACCOUNTS && v.split_whitespace().all(crate::netd_term::valid_name) {
                        Ok(v.split_whitespace().collect::<Vec<_>>().join(" "))
                    } else {
                        Err(format!("{key}: Linux user names separated by spaces, at most {}", crate::terminal::MAX_ACCOUNTS))
                    }
                }
                "linux_user" => {
                    if v.is_empty() || crate::netd_term::valid_name(v) {
                        Ok(v.into())
                    } else {
                        Err(format!("{key}: not a valid Linux user name"))
                    }
                }
                "github_repo" => {
                    if v.is_empty() || v == "off" || crate::update_github::valid_repo(v) {
                        Ok(v.into())
                    } else {
                        Err(format!("{key}: owner/name of a GitHub repository, or off"))
                    }
                }
                "dir" => {
                    if v.is_empty() || (v.starts_with('/') && !v.contains("..") && v.len() <= 200) {
                        Ok(v.into())
                    } else {
                        Err(format!("{key}: an absolute path without .."))
                    }
                }
                other => Err(format!("{key}: no validation rule {other}")),
            }
        }
    }
}

/// Settings of earlier versions that are gone (Remote Desktop and VNC, D186).
pub const RETIRED: [&str; 4] = ["rdp.enabled", "rdp.port", "vnc.enabled", "vnc.port"];

/// Settings that span several keys and have their own combined rules.
/// Rules that span several settings, for every way of changing them: the
/// command line (`admin config`) and the pages (through [`check_change`]).
/// `server_ports` are the admin page's ports from the config file (G14).
pub fn validate_together(vals: &dyn Fn(&str) -> Option<String>, server_ports: &[u16]) -> Result<(), String> {
    // Listening ports must not collide with each other or with the admin page.
    let port = |k: &str, d: u16| vals(k).and_then(|v| v.parse::<u16>().ok()).unwrap_or(d);
    let ports = [
        ("ha.rtsp_port", "camera stream", port("ha.rtsp_port", crate::ha::DEFAULT_RTSP_PORT)),
        (crate::plain::KEY_PORT, "unencrypted video", port(crate::plain::KEY_PORT, crate::plain::DEFAULT_PORT)),
    ];
    for (i, (k, what, p)) in ports.iter().enumerate() {
        if server_ports.iter().any(|s| *s != 0 && s == p) {
            return Err(format!("{k}: port {p} is the admin page's"));
        }
        if let Some((k2, what2, _)) = ports[i + 1..].iter().find(|(_, _, q)| q == p) {
            return Err(format!("{k} and {k2}: {what} and {what2} cannot both use port {p}"));
        }
    }
    // The serial console and a serial keyboard/mouse adapter can't share a port.
    let on = |k: &str| vals(k).as_deref() == Some("1");
    let console = vals("console.port").unwrap_or_default();
    let adapter = vals("kvm.adapter").unwrap_or_else(|| "gadget".into());
    if on("console.enabled")
        && on("kvm.enabled")
        && adapter != "gadget"
        && !console.is_empty()
        && vals("kvm.serial_port").as_deref() == Some(console.as_str())
    {
        return Err(format!(
            "console.port and kvm.serial_port: {console} cannot be both the serial console and the keyboard/mouse adapter"
        ));
    }
    let n = |k: &str, d: i64| vals(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(d);
    if n("session.idle_minutes", 30) > n("session.max_hours", 12) * 60 {
        return Err("session.idle_minutes cannot be longer than session.max_hours".into());
    }
    if vals("backup.schedule").is_some_and(|s| s != "off") && vals("backup.dir").unwrap_or_default().is_empty() {
        return Err("backup.schedule needs backup.dir".into());
    }
    Ok(())
}

/// [`validate_together`] for a page handler: the stored settings with
/// `changes` applied, and the admin page's ports from the config file.
pub fn check_change(app: &crate::app::App, changes: &[(&str, String)]) -> Result<(), String> {
    let vals = |key: &str| match changes.iter().rev().find(|(k, _)| *k == key) {
        Some((_, v)) => Some(v.clone()),
        None => app.db.setting(key).ok().flatten(),
    };
    validate_together(&vals, &[app.cfg.server.https_port, app.cfg.server.http_port])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_and_serial_devices_never_collide() {
        let set =
            |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string());
        assert!(validate_together(&set(&[]), &[443, 80]).is_ok(), "defaults don't clash");
        assert!(
            validate_together(&set(&[("stream.plain_port", "8554")]), &[443]).unwrap_err().contains("camera stream and unencrypted video")
        );
        assert!(validate_together(&set(&[("stream.plain_port", "8443")]), &[8443]).unwrap_err().contains("admin page"));
        static SERIAL: [(&str, &str); 5] = [
            ("console.enabled", "1"),
            ("console.port", "/dev/ttyUSB0"),
            ("kvm.enabled", "1"),
            ("kvm.adapter", "ch9329"),
            ("kvm.serial_port", "/dev/ttyUSB0"),
        ];
        assert!(validate_together(&set(&SERIAL), &[443]).is_err());
        static GADGET: [(&str, &str); 5] = [
            ("console.enabled", "1"),
            ("console.port", "/dev/ttyUSB0"),
            ("kvm.enabled", "1"),
            ("kvm.adapter", "gadget"),
            ("kvm.serial_port", "/dev/ttyUSB0"),
        ];
        assert!(validate_together(&set(&GADGET), &[443]).is_ok(), "the USB gadget doesn't use the serial port");
    }

    /// A new setting that holds an address is shown without its key.
    #[test]
    fn every_setting_with_an_address_is_shown_without_its_key() {
        for k in SCHEMA.iter().filter(|k| (k.help.contains("://") || k.help.contains("URL")) && k.key != "audit.forward.tls_fingerprint") {
            assert_eq!(shown(k.key, "https://u:p@h.example:1/key"), "https://h.example:1/…", "{}", k.key);
        }
        assert_eq!(shown("alerts.smtp_password", "x"), "(secret)");
        assert_eq!(shown("clock.ntp_servers", "a.lan,b.lan"), "a.lan,b.lan");
        for (url, want) in [
            ("https://h.example", "https://h.example"),
            ("https://h.example/", "https://h.example"),
            ("https://[fd00::1]:8443?key", "https://[fd00::1]:8443/…"),
            ("https://u:pa/ss@h.example", "https://…"),
            ("https://key$!", "https://…"),
            ("udp://10.0.0.5:514", "udp://10.0.0.5:514"),
            ("", ""),
        ] {
            assert_eq!(crate::lists::shown_address(url), want, "{url}");
        }
    }

    #[test]
    fn schema_is_consistent() {
        let mut seen = std::collections::HashSet::new();
        for s in SCHEMA {
            assert!(seen.insert(s.key), "duplicate {}", s.key);
            assert!(s.key.contains('.') && !s.help.is_empty(), "{}", s.key);
            if !s.default.is_empty() {
                assert!(validate(s.key, s.default).is_ok(), "{}: default {:?} doesn't validate", s.key, s.default);
            }
        }
        for (k, _) in INTERNAL {
            assert!(find(k).is_none(), "{k} both editable and internal");
        }
        // The ranges match the modules that own them.
        let r = |k: &str| match find(k).unwrap().kind {
            Kind::Int { min, max } => (min as u32, max as u32),
            _ => panic!(),
        };
        assert_eq!(r("session.max_hours"), crate::sessions_cfg::MAX_HOURS_RANGE);
        assert_eq!(r("session.idle_minutes"), crate::sessions_cfg::IDLE_MINUTES_RANGE);
        assert_eq!(r("session.elevated_minutes"), crate::sessions_cfg::ELEVATED_MINUTES_RANGE);
        assert_eq!(r("session.app_token_days"), crate::sessions_cfg::APP_TOKEN_DAYS_RANGE);
        assert_eq!(r("storage.flush_minutes"), crate::storage::FLUSH_MIN_RANGE);
        assert_eq!(r("storage.security_flush_seconds"), crate::storage::SECURITY_FLUSH_RANGE);
        assert_eq!(r("storage.journal_sync_minutes"), crate::storage::JOURNAL_SYNC_RANGE);
        assert_eq!(r("storage.journal_max_mb"), crate::storage::JOURNAL_MAX_RANGE);
        for a in crate::alerts::KEYS {
            assert!(find(&format!("alerts.{a}")).is_some(), "alerts.{a}");
        }
        for p in EDID_CHOICES.iter().skip(2) {
            assert!(crate::edid::EdidProfile::parse(p).is_some(), "{p}");
        }
    }

    #[test]
    fn validation() {
        assert_eq!(validate("kvm.enabled", "on").unwrap(), "1");
        assert!(validate("session.max_hours", "25").is_err());
        assert!(validate("tls.cipher_order", "none").is_err());
        assert!(validate("clock.https_sources", "http://x").is_err());
        assert_eq!(validate("clock.ntp_servers", " a.lan , 10.0.0.1 ").unwrap(), "a.lan,10.0.0.1");
        assert!(validate("backup.dir", "../etc").is_err());
        assert!(validate("clock.last_good", "1").unwrap_err().contains("kept by TapKVM"));
        assert!(validate("nope.key", "1").unwrap_err().contains("unknown"));
        assert!(validate("risk.recording.wear./mnt/x", "{}").unwrap_err().contains("kept by TapKVM"));
        assert!(!is_risk_record("risk.nope"));
        assert!(validate("kvm.rel_scale", "20").is_err());
    }

    /// Every key the code reads must be in the schema (editable or internal).
    #[test]
    fn every_setting_key_is_in_the_schema() {
        // Every .rs file, subfolders included (G13).
        fn files(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    files(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let mut all = vec![];
        files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
        let mut missing = vec![];
        for p in all {
            let src = std::fs::read_to_string(&p).unwrap();
            for pat in ["setting(\"", "setting_bool(\"", "setting_u32(\"", "set_setting(\""] {
                for part in src.split(pat).skip(1) {
                    let key: String = part.chars().take_while(|c| *c != '"').collect();
                    if key.contains('.') && find(&key).is_none() && !INTERNAL.iter().any(|(k, _)| *k == key) && !is_risk_record(&key) {
                        missing.push(format!("{} in {}", key, p.file_name().unwrap().to_string_lossy()));
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "settings used in code but not in config_schema.rs: {missing:#?}");
    }

    /// Home Assistant keys are built with `format!("ha.{k}")`, which the scan
    /// above can't see: check its key list instead (G13).
    #[test]
    fn home_assistant_keys_are_in_the_schema_and_validate_the_same() {
        for k in crate::ha::KEYS {
            let key = format!("ha.{k}");
            assert!(find(&key).is_some(), "{key} missing from the schema");
        }
        assert!(validate("ha.mqtt_host", "bad host!").is_err());
        assert!(validate("ha.rtsp_port", "80").is_err(), "below 1024");
        assert!(find("ha.mqtt_password").unwrap().secret);
    }

    #[test]
    fn json_lists_are_validated_like_their_pages() {
        assert!(validate("firewall.rules", r#"[{"port":8080,"proto":"tcp","from":"192.168.1.0/24","note":"x"}]"#).is_ok());
        assert!(validate("firewall.rules", r#"[{"port":0,"proto":"tcp"}]"#).is_err());
        assert!(validate("firewall.rules", "not json").is_err());
        assert!(validate("kvm.macros", r#"[{"name":"Login","script":"ctrl+alt+delete"}]"#).is_ok());
        assert!(validate("kvm.macros", r#"[{"name":"bad/name","script":"x"}]"#).is_err());
    }
}
