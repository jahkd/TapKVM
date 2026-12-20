//! Whether each kept box answers, for its chip on the list: on its own address
//! with its pinned certificate (a TLS handshake, as the stream's failover
//! checks, D159), else through its tunnel when it has one (the tunnel must
//! reach that same box). Checked every 20 s while the list shows.

use crate::mock::tls;
use crate::touch_theme::Status;
use eframe::egui::Context;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A box to check: `host:port`, the pinned fingerprint, its tunnel hostname.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub addr: String,
    pub fp: String,
    pub tunnel: Option<String>,
}

#[derive(Default)]
pub struct Checker {
    seen: Arc<Mutex<HashMap<String, Status>>>,
    targets: Arc<Mutex<Vec<Target>>>,
    wanted: Arc<AtomicBool>,
    /// Check again now (pull to refresh), without waiting for the next round.
    kick: Arc<AtomicBool>,
    started: bool,
}

/// One box, now: Online when it answers on its address or (failing that) through its tunnel.
pub async fn check(t: &Target) -> Status {
    let (pinned, _) = tls::client_config(Some(&t.fp));
    if tapkvm_reach::route::probe(&t.addr, pinned.clone()).await {
        return Status::Online;
    }
    let Some(tunnel) = &t.tunnel else { return Status::Offline };
    tapkvm_reach::route::register(&t.addr, Some(tunnel), pinned);
    let way = tokio::time::timeout(std::time::Duration::from_secs(12), tapkvm_reach::route::address(&t.addr)).await;
    match way {
        Ok((_, tapkvm_reach::route::Way::Tunnel)) => Status::Online,
        _ => Status::Offline,
    }
}

impl Checker {
    /// The last answer for `addr`; none yet while the first check runs.
    pub fn get(&self, addr: &str) -> Option<Status> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).get(addr).copied()
    }

    #[cfg(test)]
    pub fn put(&self, addr: &str, s: Status) {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).insert(addr.to_string(), s);
    }

    /// Check every box again now, showing them as checking meanwhile (pull to refresh).
    pub fn refresh(&self) {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.kick.store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn kicked(&self) -> bool {
        self.kick.load(Ordering::Relaxed)
    }

    /// Check `targets` while `on` (the list shows). Tests never start the thread.
    pub fn watch(&mut self, on: bool, targets: Vec<Target>, repaint: &Context) {
        self.wanted.store(on, Ordering::Relaxed);
        *self.targets.lock().unwrap_or_else(|e| e.into_inner()) = targets;
        if cfg!(test) || !on || self.started {
            return;
        }
        self.started = true;
        let (seen, targets, wanted, ctx) = (self.seen.clone(), self.targets.clone(), self.wanted.clone(), repaint.clone());
        let kick = self.kick.clone();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            loop {
                if wanted.load(Ordering::Relaxed) {
                    let list = targets.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    for t in list {
                        let s = rt.block_on(check(&t));
                        seen.lock().unwrap_or_else(|e| e.into_inner()).insert(t.addr.clone(), s);
                        ctx.request_repaint();
                    }
                    crate::nearby::rest(20, &kick);
                } else {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_server::{Reply, Server};

    /// Against a stand-in box on this computer: its own certificate answers; another
    /// pinned certificate, or nobody listening, is Offline.
    #[test]
    fn online_only_with_the_pinned_certificate() {
        let s = Server::start(|_| Reply::json(200, serde_json::json!({})));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let t = |fp: &str, addr: &str| Target { addr: addr.into(), fp: fp.into(), tunnel: None };
        assert_eq!(rt.block_on(check(&t(&s.fingerprint, &s.addr))), Status::Online);
        assert_eq!(rt.block_on(check(&t(&"00".repeat(32), &s.addr))), Status::Offline, "another certificate answered");
        assert_eq!(rt.block_on(check(&t(&s.fingerprint, "127.0.0.1:9"))), Status::Offline, "nobody there");
    }
}
