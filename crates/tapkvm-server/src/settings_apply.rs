//! What the running server does after settings change (D64, G27).
//!
//! One place for every way a setting changes: the command line (`admin
//! config`), the security checks' Fix buttons, and pages that write settings
//! directly. Each feature either reads its setting when it needs it (nothing
//! to do here) or needs a nudge, listed below.

use crate::app::App;

/// Apply changed settings in the running server (D64): the same effects the
/// admin page has. `keys` are the settings that changed.
pub async fn apply(a: &App, keys: &[String]) -> anyhow::Result<()> {
    let db = &a.db;
    let has = |p: &str| keys.iter().any(|k| k.starts_with(p));
    if has("quality.") || has("audio.") || has("video.") {
        let _ = a.sup_tx.send(crate::app::SupervisorCmd::ApplyQuality).await;
    }
    if has("video.edid_profile") || has("video.edid_color") || has("video.edid_force") {
        db.set_setting("video.edid_fallback", "")?;
        let _ = a.sup_tx.send(crate::app::SupervisorCmd::Rescan).await;
    }
    if has(crate::encoders::KEY_MODE) {
        let _ = a.sup_tx.send(crate::app::SupervisorCmd::Encoder).await;
    }
    if has("video.card_mode") {
        let _ = a.sup_tx.send(crate::app::SupervisorCmd::Restart).await;
    }
    if has("kvm.") {
        a.kvm.release(a, None, "settings changed");
        if let Err(e) = crate::kvm::apply_gadget(a).await {
            tracing::warn!("remote keyboard/mouse: {e}");
        }
        a.kvm.broadcast(a);
    }
    // The camera stream and the MQTT status card wait for this (G27).
    if has("ha.") {
        a.ha.notify_changed();
    }
    if has("session.") {
        crate::sessions_cfg::SessionTimes::load(a).apply(a);
    }
    if has("tls.cipher_order") {
        let o = crate::tls_server::CipherOrder::parse(&db.setting("tls.cipher_order")?.unwrap_or_default())
            .unwrap_or(crate::tls_server::CipherOrder::Auto);
        crate::tls_server::reload(o)?;
    }
    // "Automatic" decides on the system log too.
    if (has("storage.journal") || has("storage.auto")) && a.netd.enabled() {
        let s = crate::storage::StorageSettings::load(a);
        let r = a
            .netd
            .request(&crate::netctl::NetdRequest::SetJournal {
                on_sd: s.journal_on_sd,
                sync_minutes: s.journal_sync_minutes,
                max_mb: s.journal_max_mb,
            })
            .await?;
        anyhow::ensure!(r.ok, "system log setting: {}", r.error.unwrap_or_default());
    }
    if has("clock.ntp_servers") && a.netd.enabled() {
        let _ = crate::timefix::push_ntp(a, false).await;
    }
    Ok(())
}

/// Store settings and apply them like any other change (the Fix buttons).
pub async fn set_and_apply(a: &App, pairs: &[(&str, &str)]) -> anyhow::Result<()> {
    for (k, v) in pairs {
        a.db.set_setting(k, v)?;
    }
    let keys: Vec<String> = pairs.iter().map(|(k, _)| k.to_string()).collect();
    apply(a, &keys).await
}
