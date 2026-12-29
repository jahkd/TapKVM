//! Operational event log (DECISIONS.md D32).
//!
//! Every `tracing` event at INFO/WARN/ERROR from this crate is captured by
//! [`EventLayer`], broadcast to live (SSE) subscribers and queued; a task moves
//! the queue into the **RAM** database every 2 s. The database itself reaches
//! the SD card only through the verified periodic flush (D31), so logging never
//! writes to the SD card directly. Console/journal output (journald is volatile
//! on the Pi) is handled by the normal fmt layer.

use serde::Serialize;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::{Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Event {
    /// Unix milliseconds.
    pub ts: i64,
    pub level: String,
    pub source: String,
    pub message: String,
}

/// Bound for the pending queue if the DB writer stalls (oldest dropped).
const MAX_PENDING: usize = 20_000;

pub struct EventLog {
    tx: broadcast::Sender<Event>,
    pending: Mutex<Vec<Event>>,
    /// Errors until [`Self::take_start_errors`]; then `None`.
    start: Mutex<Option<Vec<Event>>>,
}

const MAX_START_ERRORS: usize = 50;

impl EventLog {
    pub fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(512);
        Arc::new(Self { tx, pending: Mutex::new(Vec::new()), start: Mutex::new(Some(vec![])) })
    }

    pub fn push(&self, e: Event) {
        {
            let mut p = self.pending.lock().unwrap();
            if p.len() >= MAX_PENDING {
                p.remove(0);
            }
            p.push(e.clone());
        }
        if e.level == "error"
            && let Some(v) = self.start.lock().unwrap().as_mut()
            && v.len() < MAX_START_ERRORS
        {
            v.push(e.clone());
        }
        let _ = self.tx.send(e);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    /// The errors since the program started, once: what the database and the audit trail
    /// said before the bell and the alert channels listened.
    pub fn take_start_errors(&self) -> Vec<Event> {
        self.start.lock().unwrap().take().unwrap_or_default()
    }

    /// Take events not yet stored in the database.
    pub fn take_pending(&self) -> Vec<Event> {
        std::mem::take(&mut *self.pending.lock().unwrap())
    }
}

/// Format unix milliseconds as RFC 3339 UTC (`2026-12-01T17:10:05.175Z`), no chrono needed.
pub fn fmt_ts(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z", sod / 3600, sod % 3600 / 60, sod % 60)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// `tracing` layer forwarding this crate's INFO+ events into an [`EventLog`].
pub struct EventLayer {
    pub log: Arc<EventLog>,
}

#[derive(Default)]
struct MsgVisitor {
    message: String,
    fields: String,
}

impl MsgVisitor {
    fn field(&mut self, name: &str, value: String) {
        if name == "message" {
            self.message = value;
        } else {
            if !self.fields.is_empty() {
                self.fields.push(' ');
            }
            self.fields.push_str(&format!("{name}={value}"));
        }
    }
}

impl Visit for MsgVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.field(field.name(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.field(field.name(), value.to_string());
    }
}

impl<S: Subscriber> Layer<S> for EventLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let lvl = *meta.level();
        if lvl > Level::INFO || !meta.target().starts_with("tapkvm") {
            return;
        }
        let mut v = MsgVisitor::default();
        event.record(&mut v);
        let message = if v.fields.is_empty() { v.message } else { format!("{} ({})", v.message, v.fields) };
        let source = meta.target().rsplit("::").next().unwrap_or("server").to_string();
        let level = match lvl {
            Level::ERROR => "error",
            Level::WARN => "warn",
            _ => "info",
        };
        self.log.push(Event { ts: now_ms(), level: level.into(), source, message });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::prelude::*;

    #[test]
    fn timestamps() {
        assert_eq!(fmt_ts(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(fmt_ts(1_796_145_005_175), "2026-12-01T17:10:05.175Z");
        assert_eq!(fmt_ts(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn layer_captures_all_levels_of_our_crate() {
        let log = EventLog::new();
        let sub = tracing_subscriber::registry().with(EventLayer { log: log.clone() });
        tracing::subscriber::with_default(sub, || {
            tracing::info!(target: "tapkvm_server::input", "started");
            tracing::warn!(target: "tapkvm_server::input", code = 7, "signal lost");
            tracing::debug!(target: "tapkvm_server::input", "too verbose");
            tracing::error!(target: "other_crate", "not ours");
        });
        let p = log.take_pending();
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].level.as_str(), p[0].source.as_str()), ("info", "input"));
        assert_eq!(p[1].message, "signal lost (code=7)");
        assert!(log.take_pending().is_empty());
    }
}
