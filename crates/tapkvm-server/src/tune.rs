//! Changes a viewer may make to what the box does for everyone (D125): the
//! mouse type it presents to the source, and the picture quality.
//!
//! App sign-ins can otherwise only watch (the admin API needs the admin
//! page). These two ride on the stream connection, like remote control and
//! power do, each with its own rule:
//!
//! * **Mouse type**: only the connection that holds remote control (so it has
//!   `kvm.control`), because only that connection uses the mouse.
//! * **Quality**: `settings.manage`, the permission the admin page asks for
//!   the same setting, because every viewer gets the same picture.
//!
//! Never on the unencrypted link. Every change is in the audit trail.

use crate::app::App;
use crate::perm::{Perm, PermSet};
use std::sync::Arc;
use tapkvm_proto::{Control, QualityLevel};

/// What this connection may change, and the current values.
pub fn options(app: &App, perms: &PermSet, plain: bool, viewer: u64) -> Control {
    let (levels, level) = {
        let q = app.quality.lock().unwrap();
        (
            q.ladder()
                .iter()
                .map(|l| QualityLevel { width: l.width, height: l.height, fps: l.fps, bitrate_kbps: l.bitrate_kbps })
                .collect::<Vec<_>>(),
            q.level(),
        )
    };
    Control::TuneOptions {
        quality: !plain && perms.contains(&Perm::SettingsManage),
        mouse: !plain && perms.contains(&Perm::KvmControl) && app.kvm.controller().is_some_and(|c| c.viewer == viewer),
        quality_auto: app.setting_bool("quality.auto", app.cfg.quality.auto),
        level: level as u8,
        levels,
        mouse_mode: crate::kvm::KvmSettings::load(app).mode.as_str().into(),
    }
}

/// Apply a `tune` message. `Ok` = what happened, in words for the viewer.
#[allow(clippy::too_many_arguments)]
pub async fn set(
    app: &Arc<App>,
    viewer: u64,
    user: &str,
    ip: &str,
    perms: &PermSet,
    plain: bool,
    mouse_mode: Option<&str>,
    quality: Option<&str>,
) -> Result<String, String> {
    if plain {
        return Err("not on the unencrypted video link".into());
    }
    let mut done = vec![];
    if let Some(q) = quality {
        if !perms.contains(&Perm::SettingsManage) {
            return Err("your account may not change the picture quality (it needs the permission to change settings)".into());
        }
        let levels = app.quality.lock().unwrap().ladder().len();
        let changes: Vec<(&str, String)> = match q {
            "auto" => vec![("quality.auto", "1".into())],
            n => match n.parse::<usize>() {
                Ok(l) if l < levels => vec![("quality.auto", "0".into()), ("quality.pinned_level", l.to_string())],
                _ => return Err(format!("quality: expected auto or a level from 0 to {}", levels.saturating_sub(1))),
            },
        };
        crate::config_schema::check_change(app, &changes)?;
        for (k, v) in &changes {
            app.db.set_setting(k, v).map_err(|e| e.to_string())?;
        }
        let what = changes.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
        crate::api::audit(app, user, ip, "settings.change", &format!("{what} (from a viewer)"), "ok");
        let _ = app.sup_tx.send(crate::app::SupervisorCmd::ApplyQuality).await;
        done.push(if q == "auto" {
            "The box chooses the quality again.".to_string()
        } else {
            format!("Quality fixed at level {q} for everyone watching.")
        });
    }
    if let Some(m) = mouse_mode {
        let Some(mode) = crate::kvm::MouseMode::parse(m) else { return Err("mouse_mode: expected absolute or relative".into()) };
        if !perms.contains(&Perm::KvmControl) || !app.kvm.controller().is_some_and(|c| c.viewer == viewer) {
            return Err("take control first: the mouse type can be changed by whoever is controlling the source".into());
        }
        if crate::kvm::KvmSettings::load(app).mode == mode {
            done.push(format!("The box already presents {} mouse.", article(mode.as_str())));
        } else {
            crate::config_schema::check_change(app, &[("kvm.mouse_mode", mode.as_str().to_string())])?;
            app.db.set_setting("kvm.mouse_mode", mode.as_str()).map_err(|e| e.to_string())?;
            crate::api::audit(app, user, ip, "kvm.change", &format!("mouse_mode={} (from a viewer)", mode.as_str()), "ok");
            // The mouse is part of the USB device the source sees: it is
            // plugged in again as the other kind, which ends control.
            app.kvm.release(app, None, "mouse type changed");
            let applied = crate::kvm::apply_gadget(app).await;
            app.kvm.broadcast(app);
            applied.map_err(|e| format!("saved, but the USB device could not be set up again: {e}"))?;
            done.push(format!(
                "The box now presents {} mouse. The source sees it plugged in again. Take control again.",
                article(mode.as_str())
            ));
        }
    }
    if done.is_empty() {
        return Err("nothing to change".into());
    }
    Ok(done.join(" "))
}

fn article(mode: &str) -> String {
    format!("{} {mode}", if mode.starts_with('a') { "an" } else { "a" })
}
