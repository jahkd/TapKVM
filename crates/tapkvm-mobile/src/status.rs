//! Whether each kept box answers, for its chip on the list: on its own address
//! with its pinned certificate (a TLS handshake, as the stream's failover
//! checks, D159), else through its tunnel when it has one (the tunnel must
//! reach that same box). Checked every 20 s while the list shows.

use crate::tls;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How a saved box answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Online,
    Offline,
    /// It does not answer on its address, and its tunnel leads to a box with another
    /// certificate. The box itself can be on.
    OtherBox,
}

/// A box to check: `host:port`, the pinned fingerprint, its tunnel hostname.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub addr: String,
    pub fp: String,
    pub tunnel: Option<String>,
    /// The other private addresses where it can be (D192).
    pub also: Vec<String>,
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

/// One box, now: Online when it answers on its address, at a new address on the private
/// network (D192), or through its tunnel.
pub async fn check(t: &Target) -> Status {
    let (pinned, _) = tls::client_config(Some(&t.fp));
    let hp = crate::live::host_port(&t.addr);
    tapkvm_reach::route::register(&hp, t.tunnel.as_deref(), pinned);
    tapkvm_reach::route::identify(&hp, &t.fp, &t.also);
    // Without this, a box that answered once counts as an answer now.
    tapkvm_reach::route::forget(&hp);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(15), tapkvm_reach::route::address(&hp)).await;
    if tapkvm_reach::route::current(&hp).is_some() {
        Status::Online
    } else if tapkvm_reach::route::tunnel_mismatch(&hp).is_some() {
        Status::OtherBox
    } else {
        Status::Offline
    }
}

/// Check the boxes, some at the same time, and tell `seen` each answer as it comes: a box that
/// is off takes some seconds and does not hold up the others.
async fn round(list: Vec<Target>, mut seen: impl FnMut(String, Status)) {
    use futures_util::StreamExt;
    let checks = list.into_iter().map(|t| async move { (check(&t).await, t.addr) });
    let mut answers = std::pin::pin!(futures_util::stream::iter(checks).buffer_unordered(6));
    while let Some((s, addr)) = answers.next().await {
        seen(addr, s);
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

    /// The box at `old` is saved at `new` now: its last answer goes with it.
    pub fn renamed(&self, old: &str, new: &str) {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = seen.remove(old) {
            seen.insert(new.to_string(), s);
        }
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
    pub fn watch(&mut self, on: bool, targets: Vec<Target>) {
        self.wanted.store(on, Ordering::Relaxed);
        *self.targets.lock().unwrap_or_else(|e| e.into_inner()) = targets;
        if cfg!(test) || !on || self.started {
            return;
        }
        self.started = true;
        let (seen, targets, wanted) = (self.seen.clone(), self.targets.clone(), self.wanted.clone());
        let kick = self.kick.clone();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            loop {
                if wanted.load(Ordering::Relaxed) {
                    let list = targets.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    rt.block_on(round(list, |addr, s| {
                        seen.lock().unwrap_or_else(|e| e.into_inner()).insert(addr, s);
                    }));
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
        let t = |fp: &str, addr: &str| Target { addr: addr.into(), fp: fp.into(), tunnel: None, also: vec![] };
        assert_eq!(rt.block_on(check(&t(&s.fingerprint, &s.addr))), Status::Online);
        assert_eq!(rt.block_on(check(&t(&"00".repeat(32), &s.addr))), Status::Offline, "another certificate answered");
        assert_eq!(rt.block_on(check(&t(&s.fingerprint, "127.0.0.1:9"))), Status::Offline, "nobody there");
    }

    /// The router gave the box another address: the list shows it as online there (D192).
    #[test]
    fn a_box_at_a_new_address_is_online() {
        let s = Server::start(|_| Reply::json(200, serde_json::json!({})));
        let old = crate::fake_server::left_address();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let t = Target { addr: old.clone(), fp: s.fingerprint.clone(), tunnel: None, also: vec![s.addr.clone()] };
        assert_eq!(rt.block_on(check(&t)), Status::Online);
        assert_eq!(tapkvm_reach::route::moved(&old, &s.fingerprint), Some(s.addr.clone()));
        let other = Target { fp: "00".repeat(32), ..t };
        assert_eq!(rt.block_on(check(&other)), Status::Offline, "another certificate at the new address");
    }

    /// An address typed without a port: the box is asked at 443, as the stream does, and the
    /// engine finds the result under the same name.
    #[test]
    fn an_address_without_a_port_is_checked_as_the_stream_uses_it() {
        let s = Server::start(|_| Reply::json(200, serde_json::json!({})));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // Nothing listens there on this computer.
        let t = Target { addr: "127.77.0.9".into(), fp: s.fingerprint.clone(), tunnel: None, also: vec![s.addr.clone()] };
        assert_eq!(rt.block_on(check(&t)), Status::Online);
        assert_eq!(tapkvm_reach::route::moved("127.77.0.9:443", &s.fingerprint), Some(s.addr.clone()));
    }

    /// Boxes that are off do not hold up the others.
    #[test]
    fn a_round_checks_the_boxes_at_the_same_time() {
        let s = Server::start(|_| Reply::json(200, serde_json::json!({})));
        let t = |addr: String| Target { addr, fp: s.fingerprint.clone(), tunnel: None, also: vec![] };
        let mut list: Vec<_> = (0..3).map(|_| t(crate::fake_server::left_address())).collect();
        list.push(t(s.addr.clone()));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (start, mut got) = (std::time::Instant::now(), vec![]);
        rt.block_on(round(list, |a, st| got.push((a, st, start.elapsed()))));
        assert_eq!(got.len(), 4);
        let on = got.iter().find(|g| g.0 == s.addr).unwrap();
        assert!(on.1 == Status::Online && on.2 < std::time::Duration::from_millis(1500), "{got:?}");
        assert!(got.iter().all(|g| g.2 < std::time::Duration::from_secs(4)), "{got:?}");
    }

    /// The tunnel leads to another box (one tunnel token on two boxes): the list says so. The
    /// box can be on, so it is not shown as offline.
    #[test]
    fn a_tunnel_to_another_box_is_not_offline() {
        let other = Server::start(|_| Reply::json(200, serde_json::json!({})));
        let relay = tokio::runtime::Runtime::new().unwrap();
        let url = relay.block_on(crate::live::tests::relay_to(other.addr.clone()));
        let gone = crate::fake_server::left_address();
        let fp = "cd".repeat(32);
        let (pinned, _) = tls::client_config(Some(&fp));
        tapkvm_reach::route::register_local_tunnel(&gone, &url, pinned);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let t = Target { addr: gone, fp, tunnel: Some("kvm.example.com".into()), also: vec![] };
        assert_eq!(rt.block_on(check(&t)), Status::OtherBox);
        assert!(other.log().is_empty(), "nothing was sent to the other box");
        drop(relay);
        assert_eq!(rt.block_on(check(&t)), Status::Offline, "now nothing answers");
    }

    /// Away from home: a box that answered through its tunnel and then lost its power is
    /// Offline at the next check.
    #[test]
    fn a_box_that_stops_behind_its_tunnel_goes_offline() {
        let s = Server::start(|_| Reply::json(200, serde_json::json!({})));
        let relay = tokio::runtime::Runtime::new().unwrap();
        let url = relay.block_on(crate::live::tests::relay_to(s.addr.clone()));
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        let (pinned, _) = tls::client_config(Some(&s.fingerprint));
        tapkvm_reach::route::register_local_tunnel(&gone, &url, pinned);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let t = Target { addr: gone, fp: s.fingerprint.clone(), tunnel: Some("kvm.example.com".into()), also: vec![] };
        assert_eq!(rt.block_on(check(&t)), Status::Online, "through the tunnel");
        assert_eq!(rt.block_on(check(&t)), Status::Online, "and again");
        drop(relay);
        assert_eq!(rt.block_on(check(&t)), Status::Offline, "nothing answers behind the tunnel");
    }
}
