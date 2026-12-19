//! What Android's threads (the Java activity: links, camera frames, pictures)
//! hand the screens, which take it every frame. A camera frame with no code
//! replaces the one before it, so a slow frame never queues the camera's.

use crate::mock::Inbound;
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
pub struct Inbox {
    events: Mutex<Vec<Inbound>>,
}

impl Inbox {
    pub const fn new() -> Self {
        Inbox { events: Mutex::new(Vec::new()) }
    }

    pub fn post(&self, ev: Inbound) {
        let mut v = self.events.lock().unwrap();
        let plain = |e: &Inbound| matches!(e, Inbound::Frame(_, c) if c.is_empty());
        if plain(&ev) {
            v.retain(|e| !plain(e));
        }
        v.push(ev);
    }

    pub fn take(&self) -> Vec<Inbound> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

/// The app's inbox, and the screens to wake when something arrives.
pub static INBOX: Inbox = Inbox::new();
static REPAINT: OnceLock<eframe::egui::Context> = OnceLock::new();

pub fn post(ev: Inbound) {
    INBOX.post(ev);
    if let Some(c) = REPAINT.get() {
        c.request_repaint();
    }
}

pub fn wake(ctx: &eframe::egui::Context) {
    let _ = REPAINT.set(ctx.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::scan::Gray;

    /// Frames without a code are not queued: only the newest is kept; everything else arrives in order.
    #[test]
    fn only_the_newest_plain_frame_waits() {
        let g = |v| Gray { w: 1, h: 1, px: vec![v] };
        let b = Inbox::new();
        b.post(Inbound::Frame(g(1), vec![]));
        b.post(Inbound::Link("tapkvm://a".into()));
        b.post(Inbound::Frame(g(2), vec!["code".into()]));
        b.post(Inbound::Frame(g(3), vec![]));
        b.post(Inbound::Frame(g(4), vec![]));
        b.post(Inbound::CameraDenied);
        assert_eq!(
            b.take(),
            [
                Inbound::Link("tapkvm://a".into()),
                Inbound::Frame(g(2), vec!["code".into()]),
                Inbound::Frame(g(4), vec![]),
                Inbound::CameraDenied
            ]
        );
        assert!(b.take().is_empty());
        post(Inbound::Picture(vec![]));
        assert_eq!(INBOX.take(), [Inbound::Picture(vec![])]);
    }
}
