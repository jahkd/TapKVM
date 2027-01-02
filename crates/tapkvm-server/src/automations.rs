//! Automations (DECISIONS.md D100): things TapKVM does by itself when something
//! happens (as opposed to jobs, which run on a timer; see `jobs.rs`). Listed
//! on System → Automations with what each one does and whether it is on.
//!
//! * Switchable ones have an on/off setting the page toggles here
//!   ([`Ctl::Toggle`]); the change is audited like any setting.
//! * The others are configured on their own page ([`Ctl::Linked`]): the list
//!   shows their state and links there, so there is one place to change each.
//! * A few protect the device and are always on ([`Ctl::Always`]): the Wi-Fi
//!   watchdog, power and clock warnings (they feed alerts and the audit trail,
//!   so switching them off would hide problems).

use crate::app::App;
use serde_json::{Value, json};

pub enum Ctl {
    /// A boolean setting (key, default on?).
    Toggle(&'static str, bool),
    /// Configured on its own page; the function says whether it is on and how.
    Linked(fn(&App) -> (bool, String)),
    Always,
}

pub struct Automation {
    pub id: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    pub ctl: Ctl,
    pub link: Option<&'static str>,
}

fn s(app: &App, k: &str) -> String {
    app.db.setting(k).ok().flatten().unwrap_or_default()
}

pub const AUTOMATIONS: &[Automation] = &[
    Automation {
        id: "quality",
        title: "Adapt video quality",
        what: "Lowers or raises the resolution and bitrate when viewers join or leave and when Wi-Fi gets slower or faster.",
        ctl: Ctl::Toggle("quality.auto", true),
        link: Some("#settings/video"),
    },
    Automation {
        id: "hdmi_rate",
        title: "Find the HDMI rate",
        what: "When a cable is plugged in but no picture arrives, tries 30, 60 and 50 Hz at 720p and remembers the one the source sends.",
        ctl: Ctl::Linked(|app| {
            let p = s(app, "video.edid_profile");
            let on = p.is_empty() || p == crate::input::RATE_AUTO;
            let learned = s(app, "video.edid_learned");
            (
                on,
                if !on {
                    format!("off: fixed mode {p}")
                } else if learned.is_empty() {
                    "on".into()
                } else {
                    format!("on, learned {learned}")
                },
            )
        }),
        link: Some("#settings/video"),
    },
    Automation {
        id: "black_picture",
        title: "Spot a black picture",
        what: "Tells viewers when the source is connected but sends an all-black picture, so the source is checked first.",
        ctl: Ctl::Toggle("auto.black_picture", true),
        link: Some("#preview"),
    },
    Automation {
        id: "keep_awake",
        title: "Keep the source awake",
        what: "Moves the mouse by one pixel and back now and then while nobody is controlling, so the source does not sleep.",
        ctl: Ctl::Linked(|app| {
            let n: u32 = s(app, "kvm.jiggle_secs").parse().unwrap_or(0);
            (n > 0, if n > 0 { format!("every {n} s") } else { "off".into() })
        }),
        link: Some("#settings/remote"),
    },
    Automation {
        id: "firewall_ports",
        title: "Open ports for enabled features",
        what: "With the firewall on, opens and closes the ports of features as they are switched on and off.",
        ctl: Ctl::Linked(|app| {
            let on = app.setting_bool(crate::firewall::KEY_ENABLED, false);
            (on, if on { "on (firewall enabled)".into() } else { "off (firewall disabled)".into() })
        }),
        link: Some("#settings/network"),
    },
    Automation {
        id: "tunnel_watch",
        title: "Watch the Cloudflare tunnel",
        what: "Every 3 minutes, looks at the routes that Cloudflare gives the tunnel and at its connection. Warns about a route that is not from TapKVM.",
        ctl: Ctl::Linked(|app| {
            let on = crate::tunnel::enabled(app);
            (on, if on { "on (remote access is on)".into() } else { "off (remote access is off)".into() })
        }),
        link: Some("#settings/network"),
    },
    Automation {
        id: "usb_mount",
        title: "Mount USB drives",
        what: "Mounts the USB drives you chose to use whenever they are plugged in, safely (nothing on them can run).",
        ctl: Ctl::Linked(|_| (true, "for the drives marked Use".into())),
        link: Some("#system/storage"),
    },
    Automation {
        id: "clock_browser",
        title: "Correct the clock from an admin's browser",
        what: "If the clock is not synchronised (no NTP, no internet), an administrator's sign-in corrects it from the browser's time.",
        ctl: Ctl::Toggle("clock.browser_fix", true),
        link: Some("#settings/network"),
    },
    Automation {
        id: "alerts",
        title: "Send alerts",
        what: "Sends warnings and errors to your webhook, ntfy or e-mail as they happen (rate-limited).",
        ctl: Ctl::Linked(|app| {
            use crate::alerts::{AlertCfg, Channel};
            let to: Vec<&str> = AlertCfg::load(app)
                .channels()
                .into_iter()
                .map(|c| match c {
                    Channel::Webhook => "webhook",
                    Channel::Ntfy => "ntfy",
                    Channel::Email => "e-mail",
                })
                .collect();
            (!to.is_empty(), if to.is_empty() { "no destination set".into() } else { format!("to {}", to.join(", ")) })
        }),
        link: Some("#settings/integrations"),
    },
    Automation {
        id: "log_forward",
        title: "Forward the log",
        what: "Sends log lines to your syslog server as they happen.",
        ctl: Ctl::Linked(|app| {
            let t = s(app, "syslog.target");
            (!t.is_empty(), if t.is_empty() { "no server set".into() } else { "on".into() })
        }),
        link: Some("#settings/integrations"),
    },
    Automation {
        id: "hardening",
        title: "Keep hardening applied",
        what: "Puts back hardening fixes from Security checks that changed back (a package upgrade replacing a file, say). Runs as a daily job.",
        ctl: Ctl::Linked(|app| {
            let n = crate::jobs::hardening_applied(app).len();
            let every = crate::jobs::every(app, crate::jobs::find("hardening").unwrap());
            (n > 0 && every != "off", if every == "off" { "job switched off".into() } else { format!("{n} item(s), {every}") })
        }),
        link: Some("#system/jobs"),
    },
    Automation {
        id: "wifi_watchdog",
        title: "Repair Wi-Fi",
        what: "If the Wi-Fi chip stops answering, restarts its driver, and reboots the device if that does not help.",
        ctl: Ctl::Always,
        link: None,
    },
    Automation {
        id: "warnings",
        title: "Warn about power, heat and the clock",
        what: "Logs a warning (and alerts, if set up) on undervoltage, overheating, or a clock that is not synchronised.",
        ctl: Ctl::Always,
        link: None,
    },
];

pub fn find(id: &str) -> Option<&'static Automation> {
    AUTOMATIONS.iter().find(|a| a.id == id)
}

pub fn view(app: &App, a: &Automation) -> Value {
    let (on, state, key) = match &a.ctl {
        Ctl::Toggle(k, d) => {
            let on = app.setting_bool(k, *d);
            (on, if on { "on" } else { "off" }.to_string(), Some(*k))
        }
        Ctl::Linked(f) => {
            let (on, st) = f(app);
            (on, st, None)
        }
        Ctl::Always => (true, "always on".to_string(), None),
    };
    // P-B2: what switching it needs, so the page offers the switch exactly to those the API lets in.
    let set_perm = key.map(|k| crate::jobs::set_perm(k).key());
    json!({ "id": a.id, "title": a.title, "what": a.what, "on": on, "state": state, "switch": key.is_some(), "set_perm": set_perm, "link": a.link })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_switch_is_a_known_boolean_setting_with_the_same_default() {
        for a in AUTOMATIONS {
            if let Ctl::Toggle(k, d) = &a.ctl {
                let key = crate::config_schema::find(k).unwrap_or_else(|| panic!("{k} not in the schema"));
                assert_eq!(key.default, if *d { "1" } else { "0" }, "{k}");
                assert!(crate::config_schema::validate(k, "0").is_ok(), "{k} is a boolean");
            }
            assert!(!a.what.is_empty() && a.link.is_none_or(|l| l.starts_with('#')), "{}", a.id);
        }
    }

    /// The list names every way that alerts really go out.
    #[test]
    fn alerts_name_their_destinations() {
        let (app, _rx) = crate::tests::test_app();
        let alerts = || {
            let v = view(&app, find("alerts").unwrap());
            (v["on"].as_bool().unwrap(), v.to_string())
        };
        assert!(!alerts().0);
        let set = |k: &str, v: &str| app.db.set_setting(&format!("alerts.{k}"), v).unwrap();
        set("ntfy_url", "https://ntfy.example/topic");
        let (on, text) = alerts();
        assert!(on && text.contains("to ntfy"), "{text}");
        set("webhook_url", "https://hook.example/");
        set("email_to", "me@example.com");
        assert!(alerts().1.contains("to webhook, ntfy\""), "no mail server, no e-mail: {}", alerts().1);
        set("smtp_url", "smtps://mail.example");
        assert!(alerts().1.contains("to webhook, ntfy, e-mail\""), "{}", alerts().1);
    }

    #[test]
    fn switching_one_off_shows_off() {
        let (app, _rx) = crate::tests::test_app();
        let a = find("black_picture").unwrap();
        assert_eq!(view(&app, a)["on"], true, "on by default");
        app.db.set_setting("auto.black_picture", "0").unwrap();
        assert_eq!(view(&app, a)["on"], false);
    }
}
