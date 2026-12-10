//! Remote keyboard/mouse (D44) end to end inside the server: admin viewers on
//! the real WebSocket, the settings API, and the HID reports written to plain
//! files standing in for /dev/hidg0 and /dev/hidg1.

use super::stream::{Ws, authed, next_ctl, send, serve};
use super::*;
use axum::http::StatusCode as S;
use serde_json::json;
use tapkvm_proto::Control;

struct Rig {
    app: Arc<App>,
    addr: SocketAddr,
    dir: std::path::PathBuf,
}

impl Rig {
    async fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tapkvm-kvm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::default();
        cfg.network.netd_socket.clear();
        cfg.kvm.keyboard_dev = dir.join("hidg0").to_string_lossy().into_owned();
        cfg.kvm.mouse_dev = dir.join("hidg1").to_string_lossy().into_owned();
        std::fs::write(&cfg.kvm.keyboard_dev, b"").unwrap();
        std::fs::write(&cfg.kvm.mouse_dev, b"").unwrap();
        let (app, _rx) = test_app_with(cfg);
        app.db.create_user("admin2", &auth::hash_password(ADMIN_PW).unwrap(), "admin", "").unwrap();
        let addr = serve(app.clone()).await;
        Self { app, addr, dir }
    }

    fn keyboard(&self) -> Vec<[u8; 8]> {
        std::fs::read(self.dir.join("hidg0")).unwrap().chunks(8).map(|c| c.try_into().unwrap()).collect()
    }

    fn mouse(&self) -> Vec<u8> {
        std::fs::read(self.dir.join("hidg1")).unwrap()
    }

    async fn ws(&self, user: &str, pw: &str, device: &str) -> Ws {
        let mut h = Http::new(&self.app);
        assert_eq!(h.login_device(user, pw, device).await.status, S::OK);
        authed(self.addr, &h.bearer.unwrap()).await
    }

    fn enable(&self, mode: &str) {
        self.app.db.set_setting("kvm.enabled", "1").unwrap();
        self.app.db.set_setting("kvm.mouse_mode", mode).unwrap();
    }
}

/// Next `kvm_state`, skipping status/config updates.
async fn kvm_state(ws: &mut Ws) -> (bool, Option<String>, bool, Option<String>) {
    loop {
        if let Control::KvmState { available, controller, you, note, .. } = next_ctl(ws).await {
            return (available, controller, you, note);
        }
    }
}

fn audited(app: &App, action: &str) -> usize {
    app.db.audit_list(500, None, "").unwrap().iter().filter(|r| r.action == action).count()
}

#[tokio::test]
async fn off_by_default_and_only_admins_get_state() {
    let rig = Rig::new("off").await;
    let mut a = rig.ws("admin", ADMIN_PW, "laptop").await;
    let (available, controller, you, note) = kvm_state(&mut a).await;
    assert!(!available && controller.is_none() && !you);
    assert!(note.unwrap().contains("turned off"));
    send(&mut a, Control::KvmTake).await;
    assert!(!kvm_state(&mut a).await.0, "can't take while off");
    assert!(rig.app.kvm.controller().is_none());

    // A viewer gets no kvm_state at all, and its kvm_take is refused.
    rig.enable("absolute");
    let mut v = rig.ws("viewer", VIEWER_PW, "tv").await;
    send(&mut v, Control::KvmTake).await;
    let (available, _, you, note) = kvm_state(&mut v).await;
    assert!(!available && !you && note.unwrap().contains("remote-control permission"));
    send(&mut v, Control::KvmKey { code: "KeyA".into(), down: true }).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(rig.keyboard().is_empty(), "nothing typed by a viewer");
    assert!(rig.app.kvm.controller().is_none());
}

#[tokio::test]
async fn admin_types_and_clicks_absolute() {
    let rig = Rig::new("abs").await;
    rig.enable("absolute");
    let mut a = rig.ws("admin", ADMIN_PW, "laptop").await;
    assert!(kvm_state(&mut a).await.0, "available once enabled and the devices exist");
    send(&mut a, Control::KvmTake).await;
    let (_, controller, you, _) = kvm_state(&mut a).await;
    assert!(you && controller.as_deref() == Some("admin"));
    eventually("keys released on take", 3, || rig.keyboard() == vec![[0; 8]]).await;

    send(&mut a, Control::KvmKey { code: "ShiftLeft".into(), down: true }).await;
    send(&mut a, Control::KvmKey { code: "KeyA".into(), down: true }).await;
    send(&mut a, Control::KvmKey { code: "KeyA".into(), down: false }).await;
    send(&mut a, Control::KvmKey { code: "ShiftLeft".into(), down: false }).await;
    eventually("Shift+A typed", 3, || rig.keyboard().len() == 5).await;
    assert_eq!(rig.keyboard()[1..], [[2, 0, 0, 0, 0, 0, 0, 0], [2, 0, 4, 0, 0, 0, 0, 0], [2, 0, 0, 0, 0, 0, 0, 0], [0; 8]]);

    // Click in the middle of the picture: one 6-byte absolute report per event.
    let before = rig.mouse().len();
    send(&mut a, Control::KvmPointer { x: 0.5, y: 0.5, buttons: 1, wheel: 0 }).await;
    send(&mut a, Control::KvmPointer { x: 0.5, y: 0.5, buttons: 0, wheel: 0 }).await;
    eventually("click sent", 3, || rig.mouse().len() == before + 12).await;
    let m = rig.mouse();
    assert_eq!(m[before..before + 6], crate::kvm::abs_report(0.5, 0.5, 1, 0));
    assert_eq!(m[before + 6..], crate::kvm::abs_report(0.5, 0.5, 0, 0));

    // Window lost focus: everything up.
    send(&mut a, Control::KvmKey { code: "ControlLeft".into(), down: true }).await;
    send(&mut a, Control::KvmKeysUp).await;
    eventually("all keys up", 3, || rig.keyboard().last() == Some(&[0; 8]) && rig.keyboard().len() == 7).await;

    send(&mut a, Control::KvmRelease).await;
    assert!(!kvm_state(&mut a).await.2);
    assert!(rig.app.kvm.controller().is_none());
    assert_eq!((audited(&rig.app, "kvm.take"), audited(&rig.app, "kvm.release")), (1, 1));
}

#[tokio::test]
async fn take_over_disconnect_and_relative_mouse() {
    let rig = Rig::new("rel").await;
    rig.enable("relative");
    let mut a = rig.ws("admin", ADMIN_PW, "laptop").await;
    let mut b = rig.ws("admin2", ADMIN_PW, "desktop").await;
    kvm_state(&mut a).await;
    kvm_state(&mut b).await;

    send(&mut a, Control::KvmTake).await;
    assert!(kvm_state(&mut a).await.2);
    assert_eq!(kvm_state(&mut b).await.1.as_deref(), Some("admin"), "the other admin sees who controls");

    // Relative mode: first move parks the pointer top-left, then small steps.
    let before = rig.mouse().len();
    send(&mut a, Control::KvmPointer { x: 0.1, y: 0.1, buttons: 0, wheel: 0 }).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let m = rig.mouse()[before..].to_vec();
    assert!(m.len() >= 4 * 10 && m.len() % 4 == 0, "{} bytes", m.len());
    // The take writes one "all buttons up" report; under load it can land
    // after `before` was read, so skip leading all-zero reports.
    let first = m.chunks(4).find(|r| *r != [0; 4]).expect("a movement report");
    assert_eq!(first, [0, 0x81, 0x81, 0], "homing step (-127, -127)");
    // Input from the non-controller is ignored.
    send(&mut b, Control::KvmPointer { x: 0.9, y: 0.9, buttons: 1, wheel: 0 }).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(rig.mouse().len(), before + m.len());

    // Take-over: a loses control and is told so.
    send(&mut b, Control::KvmTake).await;
    let (_, c, you, _) = kvm_state(&mut b).await;
    assert!(you && c.as_deref() == Some("admin2"));
    let (_, c, you, _) = kvm_state(&mut a).await;
    assert!(!you && c.as_deref() == Some("admin2"));
    assert!(
        rig.app.db.audit_list(50, None, "").unwrap().iter().any(|r| r.action == "kvm.take" && r.target.contains("took over from admin"))
    );

    // The controller disconnects: control is released and keys go up.
    send(&mut b, Control::KvmKey { code: "KeyZ".into(), down: true }).await;
    eventually("Z down", 3, || rig.keyboard().last().is_some_and(|r| r[2] == 29)).await;
    drop(b);
    eventually("released on disconnect", 5, || rig.app.kvm.controller().is_none()).await;
    eventually("keys up after disconnect", 3, || rig.keyboard().last() == Some(&[0; 8])).await;
    assert_eq!(kvm_state(&mut a).await.1, None);
}

#[tokio::test]
async fn settings_api_is_elevated_and_validated() {
    let rig = Rig::new("api").await;
    let mut h = Http::new(&rig.app);
    assert_eq!(h.login_web("admin", ADMIN_PW, None).await.status, S::OK);
    let g = h.get("/api/kvm").await;
    assert_eq!(g.status, S::OK);
    assert_eq!((g.json["enabled"].clone(), g.json["mouse_mode"].clone()), (json!(false), json!("relative")));
    assert_eq!(g.json["rel_step"], 8, "small steps by default (below pointer acceleration)");
    assert_eq!(h.post("/api/kvm", json!({ "enabled": true })).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW })).await.status, S::OK);
    for bad in [
        json!({ "mouse_mode": "tablet" }),
        json!({ "rel_scale": 0 }),
        json!({ "rel_step": 500 }),
        json!({ "x": 1 }),
        json!({ "enabled": "yes" }),
    ] {
        assert_eq!(h.post("/api/kvm", bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    let r = h.post("/api/kvm", json!({ "enabled": true, "mouse_mode": "relative", "rel_scale": 2.0 })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(r.json["enabled"], true);
    assert_eq!(r.json["rel_scale"], 2.0);
    assert!(r.json["gadget"]["error"].as_str().unwrap().contains("tapkvm-netd"), "no root helper here: reported, settings still saved");
    assert_eq!(audited(&rig.app, "kvm.change"), 1);

    // Viewers can't read it; an admin can end a session.
    let mut v = Http::from_ip(&rig.app, "10.9.9.9");
    v.login_device("viewer", VIEWER_PW, "tv").await;
    assert_eq!(v.get("/api/kvm").await.status, S::FORBIDDEN);
    let mut a = rig.ws("admin2", ADMIN_PW, "pc").await;
    send(&mut a, Control::KvmTake).await;
    while !kvm_state(&mut a).await.2 {}
    assert_eq!(h.post("/api/kvm/release", json!({})).await.json["released"], true);
    assert!(!kvm_state(&mut a).await.2, "told it lost control");
    assert_eq!(audited(&rig.app, "kvm.end"), 1);
}

/// USB speed, power source and current reach the root helper (D44); invalid
/// values are refused; switching to bus power defaults the request to 500 mA.
#[tokio::test]
async fn usb_speed_power_and_current_reach_netd() {
    let n = FakeNetd::start("kvmusb", |_| crate::netctl::NetdResponse::ok(json!({ "enabled": true })));
    let (app, _rx, _dir) = test_app_netd("kvmusb", &n);
    let mut h = Http::new(&app);
    assert_eq!(h.login_web("admin", ADMIN_PW, None).await.status, S::OK);
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW })).await.status, S::OK);
    let g = h.get("/api/kvm").await.json;
    assert_eq!(
        (g["usb_speed"].clone(), g["usb_power"].clone(), g["usb_ma"].clone()),
        (json!("full"), json!("self"), json!(100)),
        "defaults"
    );
    for bad in [json!({ "usb_speed": "ultra" }), json!({ "usb_power": "battery" }), json!({ "usb_ma": 0 }), json!({ "usb_ma": 1000 })] {
        assert_eq!(h.post("/api/kvm", bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    // Bus power without a current: the request defaults to 500 mA.
    let r = h.post("/api/kvm", json!({ "enabled": true, "usb_power": "bus" })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(r.json["usb_ma"], 500);
    let last = |n: &FakeNetd| n.requests.lock().unwrap().iter().rev().find(|r| r["cmd"] == "hid_gadget").cloned().expect("gadget request");
    let q = last(&n);
    assert_eq!((q["speed"].clone(), q["bus_powered"].clone(), q["max_ma"].clone()), (json!("full"), json!(true), json!(500)));
    // Super speed with 900 mA (USB 3 OTG ports).
    assert_eq!(h.post("/api/kvm", json!({ "usb_speed": "super", "usb_ma": 900 })).await.status, S::OK);
    let q = last(&n);
    assert_eq!((q["speed"].clone(), q["max_ma"].clone()), (json!("super"), json!(900)));
    // Changing only the pointer scale doesn't rebuild the gadget.
    let before = n.requests.lock().unwrap().len();
    assert_eq!(h.post("/api/kvm", json!({ "rel_scale": 1.5 })).await.status, S::OK);
    assert_eq!(n.requests.lock().unwrap().len(), before, "no gadget rebuild for a pointer setting");
}
