//! Boxes on this network, found with mDNS like the desktop clients
//! (`_tapkvm._tcp.local.`, crates/tapkvm-client/src/discover.rs). While the
//! list of boxes shows, a background thread browses for 3 s every 15 s; the
//! activity holds Android's multicast lock meanwhile, without which Wi-Fi
//! drops the replies.

#[path = "../../crates/tapkvm-client/src/discover.rs"]
mod discover;
#[cfg(target_os = "android")]
pub use discover::find;
pub use discover::{Found, Known, unsaved};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Nearby {
    found: Arc<Mutex<Vec<Found>>>,
    wanted: Arc<AtomicBool>,
    /// Look again now (pull to refresh), without waiting for the next round.
    kick: Arc<AtomicBool>,
    started: bool,
}

/// Wait up to `secs` seconds between rounds, or until `kick` asks for a round now.
pub fn rest(secs: u32, kick: &AtomicBool) {
    for _ in 0..secs * 4 {
        if kick.swap(false, Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

impl Nearby {
    /// What the last search found.
    pub fn get(&self) -> Vec<Found> {
        self.found.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Replace the results (tests; the search thread writes them itself).
    #[cfg(test)]
    pub fn put(&self, v: Vec<Found>) {
        *self.found.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }

    /// Look again now (pull to refresh).
    pub fn refresh(&self) {
        self.kick.store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn kicked(&self) -> bool {
        self.kick.load(Ordering::Relaxed)
    }

    /// Search while `on` (the list of boxes shows). Tests never search: unit
    /// tests do not touch the network.
    pub fn watch(&mut self, on: bool) {
        self.wanted.store(on, Ordering::Relaxed);
        if cfg!(test) || !on || self.started {
            return;
        }
        self.started = true;
        let (found, wanted, kick) = (self.found.clone(), self.wanted.clone(), self.kick.clone());
        std::thread::spawn(move || {
            loop {
                if wanted.load(Ordering::Relaxed) {
                    match discover::browse(std::time::Duration::from_secs(3)) {
                        Ok(v) => *found.lock().unwrap_or_else(|e| e.into_inner()) = v,
                        Err(e) => log::warn!("tapkvm-android: looking for boxes: {e:#}"),
                    }
                    rest(12, &kick);
                } else {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        });
    }
}
