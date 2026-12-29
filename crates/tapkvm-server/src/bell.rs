//! The bell (D161): long actions run as tasks the admin page can follow, and
//! important warnings and errors become alerts, each shown to its starter and to
//! whoever holds the permission it needs (db/notices.rs).

use crate::app::App;
use crate::events::Event;
use crate::netctl::NetdRequest;
use crate::perm::Perm;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// How long finished items stay, and how many at most.
pub const KEEP_DAYS: i64 = 30;
pub const KEEP_ITEMS: i64 = 200;

/// Which events become alerts, for whom: a warning or error the people with
/// that permission act on. Routine warnings (an unstable input, a viewer that
/// left) stay in the event log only.
pub fn alert_for(e: &Event) -> Option<(Perm, &'static str)> {
    let level = if e.level.eq_ignore_ascii_case("error") {
        "error"
    } else if e.level.eq_ignore_ascii_case("warn") || e.level.eq_ignore_ascii_case("warning") {
        "warn"
    } else {
        return None;
    };
    let (s, m) = (e.source.to_ascii_lowercase(), e.message.to_ascii_lowercase());
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    let perm = if s.contains("tunnel")
        || m.starts_with("remote access")
        || m.starts_with("audit trail")
        || has(&["firewall", "fail2ban", "lynis", "compliance", "harden", "tls", "cert", "auth", "security"])
    {
        Perm::SecurityManage
    } else if s == "health" || m.starts_with("health:") {
        Perm::DashboardView
    } else if has(&["update", "backup", "jobs", "storage", "netd"])
        || (level == "error" && !has(&["monitor", "input", "stream", "hub", "viewer", "ws"]))
    {
        Perm::SystemManage
    } else {
        return None;
    };
    Some((perm, level))
}

/// The same problem again: its source and wording with the numbers taken out
/// ("96% of / used" and "95% of / used" are one alert).
pub fn alert_key(e: &Event) -> String {
    let mut k = format!("{}:", e.source);
    let mut digit = false;
    for c in e.message.chars() {
        if c.is_ascii_digit() {
            if !digit {
                k.push('#');
            }
            digit = true;
        } else {
            digit = false;
            k.push(c);
        }
    }
    k
}

pub fn alert(app: &App, e: &Event) {
    if let Some((perm, level)) = alert_for(e) {
        let _ = app.db.notice_alert(perm.key(), level, &e.message, &alert_key(e));
    }
}

/// At start: tasks a restart cut off are marked so; then alerts from what the start
/// `found` before the bell listened, and from the event stream, and finished items pruned hourly.
pub fn start(app: Arc<App>, found: &[Event]) {
    let _ = app.db.notices_interrupted();
    let mut rx = app.events.subscribe();
    found.iter().for_each(|e| alert(&app, e));
    let a = app.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(e) => alert(&a, &e),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
    tokio::spawn(async move {
        loop {
            let _ = app.db.notices_prune(crate::events::now_ms(), KEEP_DAYS, KEEP_ITEMS);
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

/// Run `work` as a task: answered at once with the task's id (and whether it is
/// new: the same key already running is handed back instead of starting again).
/// While it runs the helper's step is copied in every second; its result
/// (`Ok(message)` or `Err(reason)`) ends it.
pub fn task<F>(app: &Arc<App>, actor: &str, perm: Perm, key: &str, title: &str, link: &str, work: F) -> anyhow::Result<(i64, bool)>
where
    F: Future<Output = Result<String, String>> + Send + 'static,
{
    let (id, new) = app.db.notice_task_keyed(actor, perm.key(), key, title, link)?;
    if !new {
        return Ok((id, false));
    }
    let a = app.clone();
    let away = crate::tunnel::tunnelled();
    tokio::spawn(async move {
        // The mark of the tunnel does not follow into a new task by itself.
        let job = if away { tokio::spawn(crate::tunnel::as_tunnelled(work)) } else { tokio::spawn(work) };
        tokio::pin!(job);
        let r = loop {
            tokio::select! {
                r = &mut job => break r,
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    if let Ok(p) = a.netd.request(&NetdRequest::Progress).await
                        && let Some(step) = p.data["step"].as_str()
                    {
                        let pct = p.data["progress"].as_u64().map(|v| v.min(100) as u8);
                        let _ = a.db.notice_step(id, step, pct);
                    }
                }
            }
        };
        let (ok, msg) = match r {
            Ok(Ok(m)) => (true, m),
            Ok(Err(e)) => (false, e),
            Err(_) => (false, "the task stopped unexpectedly".to_string()),
        };
        let _ = a.db.notice_finish(id, ok, &msg);
    });
    Ok((id, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(level: &str, source: &str, message: &str) -> Event {
        Event { ts: 0, level: level.into(), source: source.into(), message: message.into() }
    }

    #[test]
    fn which_events_are_alerts_and_for_whom() {
        assert_eq!(alert_for(&ev("WARN", "monitor", "input unstable: no frame for 805 ms")), None);
        assert_eq!(alert_for(&ev("info", "tunnel", "remote access: connected")), None);
        assert_eq!(alert_for(&ev("warn", "netd_tunnel", "the tunnel lost its connection")), Some((Perm::SecurityManage, "warn")));
        assert_eq!(alert_for(&ev("warn", "health", "health: Storage nearly full: 95% of / used")), Some((Perm::DashboardView, "warn")));
        assert_eq!(alert_for(&ev("error", "update", "update failed")), Some((Perm::SystemManage, "error")));
        assert_eq!(alert_for(&ev("error", "server", "the database could not be saved")), Some((Perm::SystemManage, "error")));
        assert_eq!(alert_for(&ev("error", "ws", "a viewer's socket closed")), None, "routine for viewers");
        assert_eq!(
            alert_key(&ev("warn", "health", "Storage nearly full: 95% of / used")),
            alert_key(&ev("warn", "health", "Storage nearly full: 96% of / used"))
        );
    }
}
