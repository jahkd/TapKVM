//! The app in known states without a server: for the tests, and for the
//! screenshots a debug build can take of every screen (`shots.rs`).

use super::{ConnInfo, Frame, KvmView, Screen, TapKvmApp};
use crate::config::{ClientConfig, ServerEntry};
use tapkvm_proto::{Control, VideoConfig};
use tokio::sync::mpsc;

pub fn server(name: &str, address: &str) -> ServerEntry {
    ServerEntry {
        name: name.into(),
        address: address.into(),
        fingerprint: "ab".repeat(32),
        username: "viewer".into(),
        token: "t".into(),
        ..Default::default()
    }
}

/// The app at its server list, with two saved servers.
pub fn listing() -> TapKvmApp {
    let mut cfg = ClientConfig::default();
    // Not the name of the computer that runs the tests: a build computer at GitHub had one of 59 letters.
    cfg.device_name = Some("desk".into());
    cfg.upsert(server("Rack DVR", "10.0.0.5:443"));
    cfg.upsert(server("Lab PC", "lab.local:8443"));
    TapKvmApp::build(cfg)
}

/// A picture to look at: colour bars with a grid, like a test card.
pub fn test_card(w: usize, h: usize) -> Vec<u8> {
    const BARS: [[u8; 3]; 7] =
        [[235, 235, 235], [235, 235, 16], [16, 235, 235], [16, 235, 16], [235, 16, 235], [235, 16, 16], [16, 16, 235]];
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let c = if y % 90 == 0 || x % 160 == 0 { [40, 40, 40] } else { BARS[(x * 7 / w.max(1)).min(6)] };
            v.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    v
}

/// The app on the picture screen of its first server, as if connected;
/// what it sends to the server arrives on the receiver.
pub fn playing(encrypted: bool) -> (TapKvmApp, mpsc::UnboundedReceiver<Control>) {
    let mut a = listing();
    let (tx, rx) = mpsc::unbounded_channel();
    a.out = Some(tx);
    a.current = Some(a.cfg.servers[0].clone());
    a.screen = Screen::Player;
    {
        let mut s = a.shared.lock().unwrap();
        s.connected = true;
        s.connection = "Rack DVR · viewer".into();
        s.conn = ConnInfo { version: env!("CARGO_PKG_VERSION").into(), role: "operator".into(), encrypted: Some(encrypted), tunnel: false };
        s.video = Some(VideoConfig { codec: "avc1.640028".into(), width: 1280, height: 720, fps: 60, bitrate_kbps: 4000, level: 0 });
        s.input = Some(tapkvm_proto::InputState::Locked);
        s.kvm = Some(KvmView { available: true, mode: "absolute".into(), macros: vec!["Login".into()], ..Default::default() });
        s.viewers = 2;
        s.level = Some(1);
        s.auto_quality = true;
        s.tune = Some(super::TuneView {
            may_quality: true,
            may_mouse: false,
            quality_auto: true,
            level: 1,
            levels: [(1280, 720, 60, 6000), (1280, 720, 60, 4000), (1280, 720, 60, 3000), (1280, 720, 30, 2000)]
                .map(|(width, height, fps, bitrate_kbps)| tapkvm_proto::QualityLevel { width, height, fps, bitrate_kbps })
                .to_vec(),
        });
        s.fps = 60.0;
        s.mbps = 3.8;
        s.frame = Some(Frame { w: 1280, h: 720, rgba: test_card(1280, 720), seq: 1 });
    }
    (a, rx)
}
