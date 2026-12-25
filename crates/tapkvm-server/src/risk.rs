//! Accepted risks (D142): actions that used to be refused outright because they
//! can do harm, but that an admin may still want, ask first instead.
//!
//! * The server answers 409 `{code: "risk_required", risk: <code>, reason}`.
//! * The page shows the reason with an "I understand the risk" box; Confirm
//!   resends the same request with `risk_ack: <code>`.
//!   Another question can follow: `risk_ack` then has all accepted codes, with
//!   commas between them.
//! * The acknowledgement is audited (`risk.accepted`). Codes that are
//!   [`Remember::Saved`] are kept in the setting `risk.<code>` or
//!   `risk.<code>.<target>` (a folder, say) and asked again only after a reset
//!   (`POST /api/risk/reset`, audited as `risk.reset`); [`Remember::Once`]
//!   codes are asked every time.
//!
//! What stays a hard refusal (never a risk to accept) is listed in
//! docs/DECISIONS.md D142 "Accepted risks".

use crate::api::ApiErr;
use crate::app::App;
use serde_json::{Value, json};

/// How long an acknowledgement lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remember {
    /// This request only: asked again next time.
    Once,
    /// Saved (per target, if the check names one) until it is reset.
    Saved,
}

pub struct Risk {
    pub code: &'static str,
    /// Short name, for the list of accepted risks.
    pub title: &'static str,
    /// What can go wrong, in words (the check may add specifics).
    pub reason: &'static str,
    pub remember: Remember,
}

pub const RECORDING_WEAR: &str = "recording.wear";
pub const RECORDING_RAM: &str = "recording.ram_cap";
pub const REBOOT_UNSAVED: &str = "reboot.unsaved";
pub const REBOOT_UPDATES: &str = "reboot.updates";
pub const REBOOT_IN_USE: &str = "reboot.in_use";
pub const UPDATE_DOWNGRADE: &str = "update.downgrade";
pub const UPDATE_PACKAGED: &str = "update.package_managed";
pub const PASSWORD_WEAK: &str = "password.weak";
pub const VIDEO_BOARD_LIMIT: &str = "video.board_limit";
pub const FORWARD_CLEARTEXT: &str = "forward.cleartext";

pub const ALL: &[Risk] = &[
    Risk {
        code: RECORDING_WEAR,
        title: "Recordings on a disk that wears out",
        reason: "Recording writes several megabytes a minute. On an SD card, eMMC or a disk of unknown kind that wears the \
                 flash out within months and can corrupt the system disk.",
        remember: Remember::Saved,
    },
    Risk {
        code: RECORDING_RAM,
        title: "Recordings in memory above 100 MB",
        reason: "Recordings in memory take RAM the video and the system need. When memory runs out, the system can \
                 stop the server. They are lost at a restart.",
        remember: Remember::Saved,
    },
    Risk {
        code: REBOOT_UNSAVED,
        title: "Restart without saving first",
        reason: "Logs, audit entries and settings changed since the last save are still only in memory and are lost \
                 at the restart.",
        remember: Remember::Once,
    },
    Risk {
        code: REBOOT_UPDATES,
        title: "Restart while system updates are installed",
        reason: "The restart waits up to 30 minutes for the step that runs, and then stops it. This can leave \
                 packages half installed. The next run of the system updates repairs them, but until then the system may not start correctly.",
        remember: Remember::Once,
    },
    Risk {
        code: REBOOT_IN_USE,
        title: "Restart while someone uses the device",
        reason: "A restart ends every stream, and a recording stops. The device is back after some minutes.",
        remember: Remember::Once,
    },
    Risk {
        code: UPDATE_DOWNGRADE,
        title: "Install an older version",
        reason: "An older version may not read the settings and database of the newer one, and brings back fixed bugs \
                 and security holes.",
        remember: Remember::Once,
    },
    Risk {
        code: UPDATE_PACKAGED,
        title: "Update a package-managed install from the admin page",
        reason: "TapKVM was installed with the system's package manager. Updating it here leaves the package manager \
                 with an out-of-date record: its next upgrade can overwrite or remove these files.",
        remember: Remember::Saved,
    },
    Risk {
        code: PASSWORD_WEAK,
        title: "A weak password",
        reason: "This password is easy to guess: it is a common or default one, contains the user name or is a straight \
                 run of keys. Anyone who tries it can sign in.",
        remember: Remember::Once,
    },
    Risk {
        code: VIDEO_BOARD_LIMIT,
        title: "Video above this board's limit",
        reason: "This board is known to drop frames, overheat or stall the encoder above this bitrate.",
        remember: Remember::Saved,
    },
    Risk {
        code: FORWARD_CLEARTEXT,
        title: "Alerts or audit entries sent unencrypted",
        reason: "Alert messages and audit entries name users and network addresses. Sent without encryption, anyone on \
                 the network path can read them and change them on the way. Use https:// or tls:// where the receiver \
                 supports it.",
        remember: Remember::Once,
    },
];

pub fn find(code: &str) -> Option<&'static Risk> {
    ALL.iter().find(|r| r.code == code)
}

/// The setting that keeps a saved acknowledgement.
pub fn key(code: &str, target: Option<&str>) -> String {
    match target.filter(|t| !t.is_empty()) {
        Some(t) => format!("risk.{code}.{t}"),
        None => format!("risk.{code}"),
    }
}

/// Is the risk already accepted (saved, for this target)?
pub fn accepted(app: &App, code: &str, target: Option<&str>) -> bool {
    find(code).is_some_and(|r| r.remember == Remember::Saved) && app.db.setting(&key(code, target)).ok().flatten().is_some()
}

/// Does `risk_ack` name this code? It can have more than one: `a.b,c.d`.
pub fn acked(ack: Option<&str>, code: &str) -> bool {
    ack.is_some_and(|a| a.split(',').any(|c| c.trim() == code))
}

/// The gate an action passes before it does something risky: Ok when the risk
/// was accepted earlier (saved) or is accepted now (`ack` names this code; the
/// acceptance is audited and, for saved codes, kept); otherwise the 409 that
/// asks. `detail` is the specific reason, added after the code's general one.
pub fn check(
    app: &App,
    code: &'static str,
    target: Option<&str>,
    ack: Option<&str>,
    detail: &str,
    who: (&str, &str),
) -> Result<(), ApiErr> {
    let Some(r) = find(code) else {
        return Err(ApiErr::bad(format!("unknown risk {code}")));
    };
    if accepted(app, code, target) {
        return Ok(());
    }
    let reason = if detail.is_empty() { r.reason.to_string() } else { format!("{detail} {}", r.reason) };
    if !acked(ack, code) {
        return Err(ApiErr::risk(code, reason));
    }
    if r.remember == Remember::Saved {
        let v = json!({ "by": who.0, "at": crate::db::unix_now(), "reason": reason });
        app.db.set_setting(&key(code, target), &v.to_string())?;
    }
    let what = match target.filter(|t| !t.is_empty()) {
        Some(t) => format!("{code} {t}"),
        None => code.to_string(),
    };
    crate::api::audit(app, who.0, who.1, "risk.accepted", &format!("{what}: {}", r.title), "ok");
    Ok(())
}

/// A refusal from the root helper that names a risk (`[code] message`, see
/// `update::refuse_if_package_managed`) becomes the question; any other
/// message is left alone.
pub fn from_helper(msg: &str) -> Option<ApiErr> {
    let rest = msg.strip_prefix('[')?;
    let (code, text) = rest.split_once("] ")?;
    let r = find(code)?;
    Some(ApiErr::risk(r.code, format!("{} {}", upper_first(text.trim()), r.reason)))
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => {
            let t = format!("{}{}", f.to_uppercase(), c.as_str());
            if t.ends_with('.') { t } else { format!("{t}.") }
        }
        None => String::new(),
    }
}

/// The saved acknowledgements, for the admin page.
pub fn list(app: &App) -> Vec<Value> {
    let all = app.db.all_settings().unwrap_or_default();
    let mut out = vec![];
    for (k, v) in all {
        let Some(rest) = k.strip_prefix("risk.") else { continue };
        // The longest code that matches (codes contain dots, targets may too).
        let Some(r) = ALL.iter().filter(|r| rest == r.code || rest.starts_with(&format!("{}.", r.code))).max_by_key(|r| r.code.len())
        else {
            continue;
        };
        let target = rest.strip_prefix(r.code).and_then(|t| t.strip_prefix('.')).unwrap_or("");
        let saved: Value = serde_json::from_str(&v).unwrap_or(Value::Null);
        out.push(json!({
            "code": r.code,
            "title": r.title,
            "target": target,
            "by": saved["by"],
            "at": saved["at"],
            "reason": saved["reason"],
        }));
    }
    out
}

/// Forget an acknowledgement; the next time the action asks again. Whether
/// there was one to forget.
pub fn reset(app: &App, code: &str, target: Option<&str>) -> bool {
    let k = key(code, target);
    if app.db.setting(&k).ok().flatten().is_none() {
        return false;
    }
    app.db.delete_setting(&k).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_risk_is_named_explained_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for r in ALL {
            assert!(!r.title.is_empty() && r.reason.len() > 40, "{}: title and reason", r.code);
            assert!(r.code.contains('.') && r.code.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '_'), "{}", r.code);
            assert!(seen.insert(r.code), "{} twice", r.code);
            assert!(!r.reason.contains('—'), "{}: no em dash in user text", r.code);
        }
        assert_eq!(find(PASSWORD_WEAK).unwrap().remember, Remember::Once);
        assert_eq!(find(REBOOT_UNSAVED).unwrap().remember, Remember::Once);
        assert_eq!(find(RECORDING_WEAR).unwrap().remember, Remember::Saved);
        assert!(find("nope").is_none());
    }

    #[test]
    fn a_helper_refusal_naming_a_risk_becomes_the_question() {
        let e = from_helper("[update.downgrade] this package is TapKVM 1.0.0, older than the running 1.0.14").unwrap();
        assert_eq!(e.status(), axum::http::StatusCode::CONFLICT);
        assert!(
            e.message().starts_with("This package is TapKVM 1.0.0, older than the running 1.0.14. An older version"),
            "{}",
            e.message()
        );
        assert!(from_helper("[nope] x").is_none());
        assert!(from_helper("plain error").is_none());
    }

    #[test]
    fn the_setting_key_is_the_code_and_the_target() {
        assert_eq!(key("recording.wear", Some("/mnt/x")), "risk.recording.wear./mnt/x");
        assert_eq!(key("update.package_managed", None), "risk.update.package_managed");
        assert_eq!(key("update.package_managed", Some("")), "risk.update.package_managed");
    }

    #[test]
    fn acknowledgements_are_kept_only_for_saved_codes_and_their_target() {
        let (app, _rx) = crate::tests::test_app();
        let who = ("admin", "127.0.0.1");
        // Not acknowledged: the question.
        let e = check(&app, RECORDING_WEAR, Some("/a"), None, "", who).unwrap_err();
        assert_eq!(e.status(), axum::http::StatusCode::CONFLICT);
        // Another code in the ack does not count.
        assert!(check(&app, RECORDING_WEAR, Some("/a"), Some(PASSWORD_WEAK), "", who).is_err());
        // Accepted: saved for /a, audited.
        check(&app, RECORDING_WEAR, Some("/a"), Some(RECORDING_WEAR), "On the SD card.", who).unwrap();
        assert!(app.db.setting("risk.recording.wear./a").unwrap().is_some());
        assert!(check(&app, RECORDING_WEAR, Some("/a"), None, "", who).is_ok(), "asked once per target");
        assert!(check(&app, RECORDING_WEAR, Some("/b"), None, "", who).is_err(), "another target asks again");
        // Once: never saved.
        check(&app, PASSWORD_WEAK, None, Some(PASSWORD_WEAK), "", who).unwrap();
        assert!(app.db.setting("risk.password.weak").unwrap().is_none());
        assert!(check(&app, PASSWORD_WEAK, None, None, "", who).is_err());
        let rows = app.db.audit_list(0, None, "risk.accepted").unwrap().into_iter().filter(|r| r.action == "risk.accepted").count();
        assert_eq!(rows, 2);
        // Listed, then reset.
        let l = list(&app);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0]["code"].as_str(), l[0]["target"].as_str()), (Some(RECORDING_WEAR), Some("/a")));
        assert!(l[0]["reason"].as_str().unwrap().starts_with("On the SD card."));
        assert!(reset(&app, RECORDING_WEAR, Some("/a")));
        assert!(!reset(&app, RECORDING_WEAR, Some("/a")));
        assert!(check(&app, RECORDING_WEAR, Some("/a"), None, "", who).is_err());
    }
}
