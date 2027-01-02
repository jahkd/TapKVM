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
        let dir = crate::testtmp::dir(&format!("kvm-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::default();
        cfg.network.netd_socket.clear();
        cfg.kvm.keyboard_dev = dir.join("hidg0").to_string_lossy().into_owned();
        cfg.kvm.mouse_dev = dir.join("hidg1").to_string_lossy().into_owned();
        std::fs::write(&cfg.kvm.keyboard_dev, b"").unwrap();
        std::fs::write(&cfg.kvm.mouse_dev, b"").unwrap();
        let (app, _rx) = test_app_with(cfg);
        app.db.create_user("admin2", &auth::hash_password(ADMIN_PW.as_str()).unwrap(), "admin", "").unwrap();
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
    let mut a = rig.ws("admin", ADMIN_PW.as_str(), "laptop").await;
    let (available, controller, you, note) = kvm_state(&mut a).await;
    assert!(!available && controller.is_none() && !you);
    assert!(note.unwrap().contains("turned off"));
    send(&mut a, Control::KvmTake).await;
    assert!(!kvm_state(&mut a).await.0, "can't take while off");
    assert!(rig.app.kvm.controller().is_none());

    // A viewer gets no kvm_state at all, and its kvm_take is refused.
    rig.enable("absolute");
    let mut v = rig.ws("viewer", VIEWER_PW.as_str(), "tv").await;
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
    let mut a = rig.ws("admin", ADMIN_PW.as_str(), "laptop").await;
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
    let mut a = rig.ws("admin", ADMIN_PW.as_str(), "laptop").await;
    let mut b = rig.ws("admin2", ADMIN_PW.as_str(), "desktop").await;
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
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let g = h.get("/api/kvm").await;
    assert_eq!(g.status, S::OK);
    assert_eq!((g.json["enabled"].clone(), g.json["mouse_mode"].clone()), (json!(false), json!("relative")), "relative by default (D240)");
    assert_eq!(g.json["rel_step"], 8, "small steps by default (below pointer acceleration)");
    assert_eq!(h.post("/api/kvm", json!({ "enabled": true })).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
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
    v.login_device("viewer", VIEWER_PW.as_str(), "tv").await;
    assert_eq!(v.get("/api/kvm").await.status, S::FORBIDDEN);
    let mut a = rig.ws("admin2", ADMIN_PW.as_str(), "pc").await;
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
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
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

/// Next `kvm_typed`, skipping everything else.
async fn kvm_typed(ws: &mut Ws) -> (u32, String, Option<String>) {
    loop {
        if let Control::KvmTyped { typed, skipped, error } = next_ctl(ws).await {
            return (typed, skipped, error);
        }
    }
}

/// D73: text is typed by the server in the source's layout, only for whoever
/// holds control, and what has no key is reported back.
#[tokio::test]
async fn text_is_typed_in_the_sources_layout() {
    let rig = Rig::new("text").await;
    rig.enable("absolute");
    rig.app.db.set_setting("kvm.type_delay_ms", "0").unwrap();
    let mut a = rig.ws("admin", ADMIN_PW.as_str(), "laptop").await;
    kvm_state(&mut a).await;
    send(&mut a, Control::KvmText { text: "x".into() }).await;
    assert_eq!(kvm_typed(&mut a).await.2.as_deref(), Some("take control first"));
    send(&mut a, Control::KvmTake).await;
    eventually("keys released on take", 3, || rig.keyboard() == vec![[0; 8]]).await;

    // US: "aB" = a, Shift+b.
    send(&mut a, Control::KvmText { text: "aBé".into() }).await;
    assert_eq!(kvm_typed(&mut a).await, (2, "é".into(), None));
    eventually("aB typed", 3, || rig.keyboard().len() == 7).await;
    assert_eq!(
        rig.keyboard()[1..],
        [[0, 0, 4, 0, 0, 0, 0, 0], [0; 8], [2, 0, 0, 0, 0, 0, 0, 0], [2, 0, 5, 0, 0, 0, 0, 0], [2, 0, 0, 0, 0, 0, 0, 0], [0; 8]]
    );

    // German source: z is the key US calls Y (usage 0x1c), @ is AltGr+Q.
    rig.app.db.set_setting("kvm.layout", "de").unwrap();
    send(&mut a, Control::KvmText { text: "z@".into() }).await;
    assert_eq!(kvm_typed(&mut a).await, (2, String::new(), None));
    eventually("z@ typed", 3, || rig.keyboard().len() == 13).await;
    let k = rig.keyboard();
    assert_eq!(k[7], [0, 0, 0x1c, 0, 0, 0, 0, 0]);
    assert_eq!(k[9..12], [[0x40, 0, 0, 0, 0, 0, 0, 0], [0x40, 0, 0x14, 0, 0, 0, 0, 0], [0x40, 0, 0, 0, 0, 0, 0, 0]]);

    let long = "a".repeat(crate::kvm::typing::MAX_TEXT + 1);
    send(&mut a, Control::KvmText { text: long }).await;
    assert!(kvm_typed(&mut a).await.2.unwrap().contains("too long"));
}

/// D73: macros are saved by those who may change security settings (elevated,
/// audited by name), run by whoever holds control, and stop when control ends.
#[tokio::test]
async fn macros_are_saved_run_and_stopped() {
    let rig = Rig::new("macro").await;
    rig.enable("absolute");
    rig.app.db.set_setting("kvm.type_delay_ms", "0").unwrap();
    let mut h = Http::new(&rig.app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let body = json!({ "name": "Open menu", "script": "Ctrl+Alt+Delete\nwait 20\ntype ok\nEnter" });
    assert_eq!(h.post("/api/kvm/macros", body.clone()).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(h.post("/api/kvm/macros", body).await.status, S::OK);
    let bad = h.post("/api/kvm/macros", json!({ "name": "Bad", "script": "Ctrl+Nope" })).await;
    assert_eq!(bad.status, S::BAD_REQUEST);
    assert!(bad.json["error"].as_str().unwrap().contains("line 1"), "{:?}", bad.json);
    assert_eq!(h.post("/api/kvm/macros", json!({ "name": "../x", "script": "Enter" })).await.status, S::BAD_REQUEST);
    assert_eq!(h.post("/api/kvm/macros", json!({ "name": "Slow", "script": "Enter\nwait 5000\nF5" })).await.status, S::OK);
    let list = h.get("/api/kvm/macros").await;
    assert_eq!(list.json["macros"].as_array().unwrap().len(), 2);
    assert_eq!(list.json["macros"][0]["name"], "Open menu");
    assert!(list.json["macros"][0]["script"].as_str().unwrap().starts_with("Ctrl+Alt"));
    assert_eq!(audited(&rig.app, "kvm.macro_save"), 2);
    let trail = rig.app.db.audit_list(500, None, "").unwrap();
    assert!(trail.iter().all(|r| !r.target.contains("type ok")), "the audit trail has names, not content");

    let mut a = rig.ws("admin", ADMIN_PW.as_str(), "laptop").await;
    // Apps learn the macro names from kvm_state (G17), so they can run them.
    let names = loop {
        if let Control::KvmState { macros, .. } = next_ctl(&mut a).await {
            break macros;
        }
    };
    assert_eq!(names, vec!["Open menu".to_string(), "Slow".to_string()]);
    send(&mut a, Control::KvmMacro { name: "Open menu".into() }).await;

    assert_eq!(kvm_typed(&mut a).await.2.as_deref(), Some("take control first"));
    send(&mut a, Control::KvmTake).await;
    eventually("keys released on take", 3, || rig.keyboard() == vec![[0; 8]]).await;
    send(&mut a, Control::KvmMacro { name: "Nope".into() }).await;
    assert!(kvm_typed(&mut a).await.2.unwrap().contains("no macro"));
    send(&mut a, Control::KvmMacro { name: "Open menu".into() }).await;
    assert_eq!(kvm_typed(&mut a).await.2, None);
    // Ctrl, Ctrl+Alt, Ctrl+Alt+Del, then released in reverse; o, k, Enter.
    eventually("macro typed", 3, || rig.keyboard().len() == 13).await;
    let k = rig.keyboard();
    assert_eq!(k[1..4], [[1, 0, 0, 0, 0, 0, 0, 0], [5, 0, 0, 0, 0, 0, 0, 0], [5, 0, 76, 0, 0, 0, 0, 0]]);
    assert_eq!(k[6], [0; 8]);
    assert_eq!((k[7][2], k[9][2], k[11][2]), (0x12, 0x0e, 40));
    assert_eq!(audited(&rig.app, "kvm.macro_run"), 1);

    // Releasing control stops a macro that is waiting: F5 (usage 62) never arrives.
    send(&mut a, Control::KvmMacro { name: "Slow".into() }).await;
    kvm_typed(&mut a).await;
    eventually("Enter typed", 3, || rig.keyboard().len() >= 15).await;
    send(&mut a, Control::KvmRelease).await;
    assert!(!kvm_state(&mut a).await.2);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(rig.keyboard().iter().all(|r| r[2] != 62) && rig.keyboard().last() == Some(&[0; 8]));

    // A viewer without the security permission gets names only; deleting is audited.
    assert_eq!(h.req("DELETE", "/api/kvm/macros/Slow", None).await.status, S::OK);
    assert_eq!(h.req("DELETE", "/api/kvm/macros/Slow", None).await.status, S::BAD_REQUEST);
    assert_eq!(audited(&rig.app, "kvm.macro_delete"), 1);
    let s = h.post("/api/kvm", json!({ "layout": "de", "type_delay_ms": 25 })).await;
    assert_eq!((s.json["layout"].clone(), s.json["type_delay_ms"].clone()), (json!("de"), json!(25)));
    assert_eq!(h.post("/api/kvm", json!({ "layout": "xx" })).await.status, S::BAD_REQUEST);
    assert_eq!(s.json["layouts"].as_array().unwrap().len(), crate::kvm::layout::LAYOUTS.len());
}

/// D74: virtual media needs its own permission, elevation to insert, and goes
/// to the root helper by image name only.
#[tokio::test]
async fn virtual_media_goes_through_the_helper_with_permission_and_elevation() {
    let n = FakeNetd::start("kvmmedia", |_| crate::netctl::NetdResponse::ok(json!({})));
    let (app, _rx, _dir) = test_app_netd("kvmmedia", &n);
    let dir = crate::kvm::media::dir(&app.cfg);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rescue.iso"), b"iso").unwrap();
    std::fs::write(dir.join("disk.img"), b"img").unwrap();
    let mut h = Http::new(&app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let g = h.get("/api/kvm/media").await;
    assert_eq!(g.status, S::OK);
    assert_eq!(
        (g.json["enabled"].clone(), g.json["available"].clone(), g.json["inserted"].clone()),
        (json!(false), json!(false), json!(null))
    );
    assert!(g.json["note"].as_str().unwrap().contains("turned off"));
    assert_eq!(
        g.json["images"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect::<Vec<_>>(),
        ["disk.img", "rescue.iso"]
    );

    assert_eq!(h.post("/api/kvm/media/insert", json!({ "name": "rescue.iso" })).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let off = h.post("/api/kvm/media/insert", json!({ "name": "rescue.iso" })).await;
    assert_eq!(off.status, S::BAD_REQUEST);
    assert!(off.json["error"].as_str().unwrap().contains("turned off"));

    // Turning it on rebuilds the gadget with the drive.
    assert_eq!(h.post("/api/kvm", json!({ "media": "yes" })).await.status, S::BAD_REQUEST);
    let r = h.post("/api/kvm", json!({ "enabled": true, "media": true })).await;
    assert_eq!((r.status, r.json["media"].clone()), (S::OK, json!(true)));
    let last = |n: &FakeNetd, cmd: &str| {
        n.requests.lock().unwrap().iter().rev().find(|r| r["cmd"] == cmd).cloned().unwrap_or_else(|| panic!("no {cmd}"))
    };
    assert_eq!(last(&n, "hid_gadget")["media"], true);

    // .iso → CD-ROM, read-only; a disk is read-only unless asked.
    assert_eq!(h.post("/api/kvm/media/insert", json!({ "name": "rescue.iso" })).await.status, S::OK);
    let q = last(&n, "media_set");
    assert_eq!((q["image"].clone(), q["cdrom"].clone(), q["read_only"].clone()), (json!("rescue.iso"), json!(true), json!(true)));
    assert_eq!(h.post("/api/kvm/media/insert", json!({ "name": "disk.img" })).await.status, S::OK);
    assert_eq!(last(&n, "media_set")["read_only"], true);
    assert_eq!(h.post("/api/kvm/media/insert", json!({ "name": "disk.img", "read_only": false })).await.status, S::OK);
    let q = last(&n, "media_set");
    assert_eq!((q["cdrom"].clone(), q["read_only"].clone()), (json!(false), json!(false)));
    assert_eq!(h.post("/api/kvm/media/insert", json!({ "name": "rescue.iso", "mode": "cdrom", "read_only": false })).await.status, S::OK);
    assert_eq!(last(&n, "media_set")["read_only"], true, "a CD-ROM is never writable");
    assert_eq!(h.post("/api/kvm/media/insert", json!({ "name": "rescue.iso", "mode": "floppy" })).await.status, S::BAD_REQUEST);
    assert_eq!(h.post("/api/kvm/media/eject", json!({})).await.status, S::OK);
    assert_eq!(last(&n, "media_set")["image"], json!(null));
    assert_eq!((audited(&app, "kvm.media_insert"), audited(&app, "kvm.media_eject")), (5, 1), "every attempt is in the audit trail");

    // Gap G1: turning virtual media off on its own (remote control stays on, as
    // the page sends the whole form) must take the image out and rebuild the USB
    // device without the drive; turning it back on adds the drive again.
    assert_eq!(h.post("/api/kvm/media/insert", json!({ "name": "rescue.iso" })).await.status, S::OK);
    let gadgets = |n: &FakeNetd| n.requests.lock().unwrap().iter().filter(|r| r["cmd"] == "hid_gadget").count();
    let g0 = gadgets(&n);
    assert_eq!(h.post("/api/kvm", json!({ "enabled": true, "media": false })).await.status, S::OK);
    assert_eq!(last(&n, "media_set")["image"], json!(null), "the image is ejected first");
    assert_eq!(gadgets(&n), g0 + 1, "the USB device is rebuilt");
    assert_eq!(last(&n, "hid_gadget")["media"], false, "without the drive");
    assert_eq!(h.post("/api/kvm", json!({ "enabled": true, "media": true })).await.status, S::OK);
    assert_eq!((gadgets(&n), last(&n, "hid_gadget")["media"].clone()), (g0 + 2, json!(true)), "and back with it");

    assert_eq!(h.req("DELETE", "/api/kvm/media/images/disk.img", None).await.status, S::OK);
    assert!(!dir.join("disk.img").exists());
    assert_eq!(h.req("DELETE", "/api/kvm/media/images/disk.img", None).await.status, S::BAD_REQUEST);
    assert_eq!(h.req("DELETE", "/api/kvm/media/images/..%2Ftapkvm.db", None).await.status, S::BAD_REQUEST);
    assert_eq!(audited(&app, "kvm.media_delete"), 1);

    // An operator may control but not touch media; a system administrator may.
    super::perms::user_in(&app, &h, "op", &[2]).await;
    super::perms::user_in(&app, &h, "sys", &[7]).await;
    let mut op = Http::new(&app);
    assert_eq!(op.login_web("op", "user-password-1", None).await.status, S::OK);
    assert_eq!(op.get("/api/kvm/media").await.status, S::FORBIDDEN);
    assert_eq!(op.post("/api/kvm/media/eject", json!({})).await.status, S::FORBIDDEN);
    let mut sys = Http::new(&app);
    assert_eq!(sys.login_web("sys", "user-password-1", None).await.status, S::OK);
    assert_eq!(sys.get("/api/kvm/media").await.status, S::OK);
}

/// D75: power control needs its permission, the disruptive actions need
/// elevation, pins are driven only through the root helper, all audited.
#[tokio::test]
async fn power_control_goes_through_the_helper_with_permission_and_audit() {
    let _turn = super::POWER_BUTTON.lock().await;
    let n = FakeNetd::start("power", |r| match r["cmd"].as_str() {
        Some("gpio_read") => crate::netctl::NetdResponse::ok(json!({ "active": true })),
        _ => crate::netctl::NetdResponse::ok(json!({})),
    });
    let (app, _rx, _dir) = test_app_netd("power", &n);
    let mut h = Http::new(&app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let g = h.get("/api/power").await;
    assert_eq!((g.status, g.json["state"].clone(), g.json["can_edit"].clone()), (S::OK, json!("unknown"), json!(true)));
    assert!(g.json["actions"].as_array().unwrap().iter().all(|a| a["available"] == false), "nothing works until set up");
    // Nothing is set up: actions say so and the helper is never asked.
    let r = h.post("/api/power/action", json!({ "action": "press" })).await;
    assert_eq!(r.status, S::BAD_REQUEST);
    assert!(r.json["error"].as_str().unwrap().contains("not wired"));
    assert_eq!(h.post("/api/power/action", json!({ "action": "explode" })).await.status, S::BAD_REQUEST);
    assert!(n.requests.lock().unwrap().iter().all(|r| r["cmd"] != "gpio_pulse"));

    // Settings: elevated, validated, pins must differ.
    let wiring = json!({ "wol_mac": "00-1A-2B-3C-4D-5E", "button_line": 17, "reset_line": 27, "led_line": 22, "button_active_low": true });
    assert_eq!(h.post("/api/power", wiring.clone()).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    for bad in [
        json!({ "wol_mac": "not-a-mac" }),
        json!({ "gpio_chip": "/dev/mem" }),
        json!({ "button_line": 9999 }),
        json!({ "long_ms": 600000 }),
        json!({ "wol_broadcast": "example.com" }),
        json!({ "colour": "red" }),
    ] {
        assert_eq!(h.post("/api/power", bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    let r = h.post("/api/power", wiring).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(
        (r.json["wol_mac"].clone(), r.json["button_line"].clone(), r.json["state"].clone()),
        (json!("00:1a:2b:3c:4d:5e"), json!(17), json!("on"))
    );
    let twice = h.post("/api/power", json!({ "led_line": 17 })).await;
    assert_eq!(twice.status, S::BAD_REQUEST);
    assert_eq!(h.get("/api/power").await.json["led_line"], 22, "a refused change is not kept");

    let last = |n: &FakeNetd| n.requests.lock().unwrap().iter().rev().find(|r| r["cmd"] == "gpio_pulse").cloned().expect("pulse");
    assert_eq!(h.post("/api/power/action", json!({ "action": "press" })).await.status, S::OK);
    let q = last(&n);
    assert_eq!(
        (q["chip"].clone(), q["line"].clone(), q["active_low"].clone(), q["ms"].clone()),
        (json!("gpiochip0"), json!(17), json!(true), json!(300))
    );
    assert_eq!(h.post("/api/power/action", json!({ "action": "force_off" })).await.status, S::OK);
    assert_eq!((last(&n)["line"].clone(), last(&n)["ms"].clone()), (json!(17), json!(6000)));
    assert_eq!(h.post("/api/power/action", json!({ "action": "reset" })).await.status, S::OK);
    assert_eq!(last(&n)["line"], 27);
    // Clearing a line turns its action off again.
    assert_eq!(h.post("/api/power", json!({ "reset_line": null })).await.status, S::OK);
    assert_eq!(h.post("/api/power/action", json!({ "action": "reset" })).await.status, S::BAD_REQUEST);
    assert_eq!(
        (audited(&app, "power.press"), audited(&app, "power.force_off"), audited(&app, "power.reset")),
        (2, 1, 2),
        "failed attempts are audited too"
    );
    assert!(audited(&app, "power.settings") >= 2);

    // An operator may wake and press, but not force off without elevation;
    // a viewer may do nothing.
    super::perms::user_in(&app, &h, "op", &[2]).await;
    super::perms::user_in(&app, &h, "aud", &[3]).await;
    let mut op = Http::new(&app);
    assert_eq!(op.login_web("op", "user-password-1", None).await.status, S::OK);
    assert_eq!(op.post("/api/power/action", json!({ "action": "press" })).await.status, S::OK);
    assert_eq!(op.post("/api/power/action", json!({ "action": "force_off" })).await.status, S::FORBIDDEN);
    assert_eq!(op.post("/api/power", json!({ "button_line": 4 })).await.status, S::FORBIDDEN);
    assert_eq!(op.get("/api/power").await.json["can_edit"], false);
    let mut aud = Http::new(&app);
    assert_eq!(aud.login_web("aud", "user-password-1", None).await.status, S::OK);
    // Gap G11: an auditor may read the power state and wiring, not act or edit.
    let r = aud.get("/api/power").await;
    assert_eq!((r.status, r.json["can_edit"].clone()), (S::OK, json!(false)));
    assert_eq!(aud.post("/api/power/action", json!({ "action": "wake" })).await.status, S::FORBIDDEN);
}

/// D76: the serial console is off until set up, needs its own permission and
/// elevation, refuses anything that is not a serial port, and never shares
/// the keyboard/mouse adapter's port.
#[tokio::test]
async fn serial_console_settings_permission_and_token() {
    let n = FakeNetd::start("console", |_| crate::netctl::NetdResponse::ok(json!({})));
    let (app, _rx, _dir) = test_app_netd("console", &n);
    let mut h = Http::new(&app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let g = h.get("/api/console").await;
    assert_eq!(
        (g.status, g.json["enabled"].clone(), g.json["ready"].clone(), g.json["baud"].clone()),
        (S::OK, json!(false), json!(false), json!(115200))
    );
    let on = json!({ "enabled": true, "port": "/dev/ttyUSB7", "baud": 9600 });
    assert_eq!(h.post("/api/console", on.clone()).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(h.post("/api/console/token", json!({})).await.status, S::FORBIDDEN, "needs elevation");
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let off = h.post("/api/console/token", json!({})).await;
    assert_eq!(off.status, S::BAD_REQUEST);
    assert!(off.json["error"].as_str().unwrap().contains("off"));
    for bad in [
        json!({ "enabled": true, "port": "/dev/sda" }),
        json!({ "enabled": true, "port": "/etc/shadow" }),
        json!({ "enabled": true, "port": "" }),
        json!({ "enabled": true, "port": "/dev/ttyUSB7", "baud": 1234 }),
    ] {
        assert_eq!(h.post("/api/console", bad.clone()).await.status, S::BAD_REQUEST, "{bad}");
    }
    let r = h.post("/api/console", on).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    assert_eq!(
        (r.json["ready"].clone(), r.json["port"].clone(), r.json["baud"].clone()),
        (json!(true), json!("/dev/ttyUSB7"), json!(9600))
    );
    assert_eq!(audited(&app, "console.settings"), 1);
    // The keyboard/mouse adapter's port can't be the console's: the page
    // refuses it (G14) …
    let refused = h.post("/api/kvm", json!({ "enabled": true, "adapter": "ch9329", "serial_port": "/dev/ttyUSB7" })).await;
    assert_eq!(refused.status, S::BAD_REQUEST);
    assert!(refused.json["error"].as_str().unwrap().contains("keyboard/mouse adapter"), "{}", refused.json);
    // … and a clash stored before that rule existed is still caught when a session opens.
    for (k, v) in [("kvm.enabled", "1"), ("kvm.adapter", "ch9329"), ("kvm.serial_port", "/dev/ttyUSB7")] {
        app.db.set_setting(k, v).unwrap();
    }
    let clash = h.post("/api/console/token", json!({})).await;
    assert_eq!(clash.status, S::BAD_REQUEST);
    assert!(clash.json["error"].as_str().unwrap().contains("keyboard/mouse adapter"));
    assert_eq!(h.post("/api/kvm", json!({ "serial_port": "/dev/ttyUSB8" })).await.status, S::OK);
    // A token is single-purpose: it is no sign-in for the API.
    let t = h.post("/api/console/token", json!({})).await;
    assert_eq!(t.status, S::OK);
    let token = t.json["token"].as_str().unwrap().to_string();
    assert_eq!(app.sessions.lookup(&token).unwrap().kind, "console");
    // The security checks page notices.
    let c = h.get("/api/compliance").await.json;
    let chk = c["checks"].as_array().unwrap().iter().find(|x| x["id"] == "serial_console").expect("check").clone();
    assert_eq!(chk["status"], "warn");

    // An operator controls the source but has no serial console; a system administrator has.
    super::perms::user_in(&app, &h, "op", &[2]).await;
    let mut op = Http::new(&app);
    assert_eq!(op.login_web("op", "user-password-1", None).await.status, S::OK);
    assert_eq!(op.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
    assert_eq!(op.post("/api/console/token", json!({})).await.status, S::FORBIDDEN);
    assert_eq!(op.post("/api/console", json!({ "enabled": false })).await.status, S::FORBIDDEN);
}

/// D77: the keep-awake movement ends where it started and never happens
/// while somebody is controlling.
#[tokio::test]
async fn keep_awake_moves_a_hair_and_back_only_when_nobody_controls() {
    let (app, _rx) = test_app();
    let mut h = Http::new(&app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    assert_eq!(h.get("/api/kvm").await.json["jiggle_secs"], 0, "off by default");
    assert_eq!(h.post("/api/kvm", json!({ "jiggle_secs": 99999 })).await.status, S::BAD_REQUEST);
    let r = h.post("/api/kvm", json!({ "jiggle_secs": 120 })).await;
    assert_eq!((r.status, r.json["jiggle_secs"].clone()), (S::OK, json!(120)));
    assert!(app.kvm.jiggle(&app), "nobody controls: it moves");
    // Relative mode: one count right and one back; absolute: away and back to the same point.
    let rel = (crate::kvm::rel_report(0, 1, 0, 0), crate::kvm::rel_report(0, -1, 0, 0));
    assert_eq!(rel.0[1] as i8 + rel.1[1] as i8, 0);
}

/// Next `tune_options`, skipping everything else.
async fn tune_options(ws: &mut Ws) -> (bool, bool, bool, u8, usize, String) {
    loop {
        if let Control::TuneOptions { quality, mouse, quality_auto, level, levels, mouse_mode } = next_ctl(ws).await {
            return (quality, mouse, quality_auto, level, levels.len(), mouse_mode);
        }
    }
}

async fn tune_result(ws: &mut Ws) -> (bool, String) {
    loop {
        if let Control::TuneResult { ok, message } = next_ctl(ws).await {
            return (ok, message);
        }
    }
}

#[tokio::test]
async fn a_viewer_app_changes_the_mouse_type_only_while_it_controls() {
    let rig = Rig::new("tune-mouse").await;
    rig.enable("absolute");
    let mut a = rig.ws("admin", ADMIN_PW.as_str(), "laptop").await;
    let (quality, mouse, auto, _, levels, mode) = tune_options(&mut a).await;
    assert!(quality && !mouse && auto && levels >= 1 && mode == "absolute", "an admin may set quality; the mouse type only in control");

    // Not controlling: refused, nothing changed, nothing audited.
    send(&mut a, Control::Tune { mouse_mode: Some("relative".into()), quality: None }).await;
    let (ok, msg) = tune_result(&mut a).await;
    assert!(!ok && msg.contains("take control first"), "{msg}");
    assert_eq!(rig.app.db.setting("kvm.mouse_mode").unwrap().as_deref(), Some("absolute"));
    assert_eq!(audited(&rig.app, "kvm.change"), 0);

    send(&mut a, Control::KvmTake).await;
    eventually("in control", 3, || rig.app.kvm.controller().is_some()).await;
    loop {
        if tune_options(&mut a).await.1 {
            break; // told that it may now change the mouse type
        }
    }
    send(&mut a, Control::Tune { mouse_mode: Some("sideways".into()), quality: None }).await;
    assert!(!tune_result(&mut a).await.0, "an unknown mouse type is refused");

    send(&mut a, Control::Tune { mouse_mode: Some("relative".into()), quality: None }).await;
    let (ok, msg) = tune_result(&mut a).await;
    // No root helper in this test, so the USB device itself can't be set up
    // again: the answer says so; everything else has happened.
    assert!(!ok && msg.starts_with("saved, but the USB device could not be set up again"), "{msg}");
    assert_eq!(rig.app.db.setting("kvm.mouse_mode").unwrap().as_deref(), Some("relative"));
    assert!(rig.app.kvm.controller().is_none(), "the mouse is plugged in again: control ended");
    let row = rig.app.db.audit_list(50, None, "").unwrap().into_iter().find(|r| r.action == "kvm.change").expect("audited");
    assert!(row.actor == "admin" && row.target.contains("mouse_mode=relative") && row.target.contains("from a viewer"), "{}", row.target);
    loop {
        let (_, mouse, _, _, _, mode) = tune_options(&mut a).await;
        if mode == "relative" && !mouse {
            break;
        }
    }
}

#[tokio::test]
async fn a_viewer_app_sets_the_quality_only_with_the_settings_permission() {
    let rig = Rig::new("tune-quality").await;
    rig.enable("absolute");
    // A viewer account: may watch, may change nothing.
    let mut v = rig.ws("viewer", VIEWER_PW.as_str(), "tv").await;
    let (quality, mouse, ..) = tune_options(&mut v).await;
    assert!(!quality && !mouse);
    send(&mut v, Control::Tune { mouse_mode: None, quality: Some("2".into()) }).await;
    let (ok, msg) = tune_result(&mut v).await;
    assert!(!ok && msg.contains("may not change the picture quality"), "{msg}");
    send(&mut v, Control::Tune { mouse_mode: Some("relative".into()), quality: None }).await;
    assert!(!tune_result(&mut v).await.0);
    assert_eq!(rig.app.db.setting("quality.auto").unwrap(), None);
    assert_eq!(rig.app.db.setting("kvm.mouse_mode").unwrap().as_deref(), Some("absolute"));

    let mut a = rig.ws("admin", ADMIN_PW.as_str(), "laptop").await;
    tune_options(&mut a).await;
    for bad in ["9", "-1", "best", ""] {
        send(&mut a, Control::Tune { mouse_mode: None, quality: Some(bad.into()) }).await;
        assert!(!tune_result(&mut a).await.0, "quality {bad:?} is refused");
    }
    send(&mut a, Control::Tune { mouse_mode: None, quality: None }).await;
    assert!(!tune_result(&mut a).await.0, "an empty change is refused");
    assert_eq!(rig.app.db.setting("quality.auto").unwrap(), None);

    send(&mut a, Control::Tune { mouse_mode: None, quality: Some("2".into()) }).await;
    let (ok, msg) = tune_result(&mut a).await;
    assert!(ok && msg.contains("level 2"), "{msg}");
    assert_eq!(rig.app.db.setting("quality.auto").unwrap().as_deref(), Some("0"));
    assert_eq!(rig.app.db.setting("quality.pinned_level").unwrap().as_deref(), Some("2"));
    let (_, _, auto, ..) = tune_options(&mut a).await;
    assert!(!auto, "the answer carries the new state");
    let row = rig.app.db.audit_list(50, None, "").unwrap().into_iter().find(|r| r.action == "settings.change").expect("audited");
    assert!(
        row.actor == "admin" && row.target.contains("quality.pinned_level=2") && row.target.contains("from a viewer"),
        "{}",
        row.target
    );

    send(&mut a, Control::Tune { mouse_mode: None, quality: Some("auto".into()) }).await;
    assert!(tune_result(&mut a).await.0);
    assert_eq!(rig.app.db.setting("quality.auto").unwrap().as_deref(), Some("1"));
}

/// D142: the USB keyboard/mouse needs a USB device controller, found by a probe,
/// not by the board file. Missing: the API says so with the reason (and the
/// capabilities list shows it); plugged in later: seen without a restart.
#[tokio::test]
async fn turning_the_gadget_on_needs_a_probed_usb_controller() {
    let root = crate::testtmp::dir("caps-kvm");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut cfg = Config::default();
    cfg.network.netd_socket.clear();
    let caps = crate::capabilities::Capabilities::in_tree(&root);
    let (app, _rx) = test_app_with_caps(cfg, db::Db::open_in_memory().unwrap(), caps);
    let h = super::perms::elevated_admin(&app).await;
    let c = h.get("/api/capabilities").await;
    assert_eq!(c.status, S::OK, "{:?}", c.json);
    for k in ["usb", "capture", "encoder", "audio", "hotspot"] {
        assert_eq!(c.json[k]["present"], false, "{k}: {:?}", c.json);
        assert!(!c.json[k]["reason"].as_str().unwrap().is_empty(), "{k} says why");
    }
    let r = h.post("/api/kvm", json!({ "enabled": true })).await;
    assert_eq!(r.status, S::BAD_REQUEST, "{:?}", r.json);
    assert_eq!(r.json["code"], "missing_hardware");
    assert_eq!(r.json["feature"], "usb");
    assert!(r.json["error"].as_str().unwrap().starts_with("Not available on this hardware: no USB device controller"), "{:?}", r.json);
    assert_eq!(app.db.setting("kvm.enabled").unwrap().as_deref(), None, "nothing saved");
    // An external adapter doesn't need the controller.
    let r = h.post("/api/kvm", json!({ "enabled": false })).await;
    assert_eq!(r.status, S::OK, "turning it off always works: {:?}", r.json);
    // The controller appears (a dtoverlay and reboot, or a USB-C board): seen at once.
    std::fs::create_dir_all(root.join("sys/class/udc/fe980000.usb")).unwrap();
    let c = h.get("/api/capabilities").await;
    assert_eq!(c.json["usb"]["present"], true, "{:?}", c.json);
    let r = h.post("/api/kvm", json!({ "enabled": true })).await;
    assert_eq!(r.status, S::OK, "{:?}", r.json);
    let _ = std::fs::remove_dir_all(&root);
}

/// D193: the card is in another board. The pins that were right there stay off on every way
/// in, until someone who may change the wiring confirms them. Wake-on-LAN needs no pin.
#[tokio::test]
async fn power_pins_wait_for_a_confirmation_on_another_board() {
    let _turn = super::POWER_BUTTON.lock().await;
    use crate::power::{Action, Settings, act, led};
    let n = FakeNetd::start("power-moved", |_| crate::netctl::NetdResponse::ok(json!({ "active": true })));
    let (app, _rx, _dir) = test_app_netd("power-moved", &n);
    let mut h = Http::new(&app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let wiring =
        json!({ "wol_mac": "00:1a:2b:3c:4d:5e", "wol_broadcast": "127.0.0.1", "button_line": 17, "reset_line": 27, "led_line": 22 });
    let r = h.post("/api/power", wiring).await;
    assert_eq!((r.status, r.json["pins_paused"].clone()), (S::OK, json!(null)), "set on this board");
    assert_eq!(led(&app).await, Some(true));

    app.db.set_setting("power.pins_board", "Raspberry Pi Zero W").unwrap();
    n.requests.lock().unwrap().clear();
    let g = h.get("/api/power").await.json;
    assert_eq!(g["pins_paused"]["was"], "Raspberry Pi Zero W");
    let on: Vec<_> = g["actions"].as_array().unwrap().iter().filter(|a| a["available"] == true).map(|a| a["id"].clone()).collect();
    assert_eq!((on, g["state"].clone()), (vec![json!("wake")], json!("unknown")));
    for a in ["press", "force_off", "reset"] {
        let r = h.post("/api/power/action", json!({ "action": a })).await;
        assert_eq!(r.status, S::BAD_REQUEST);
        assert!(r.json["error"].as_str().unwrap().contains("Raspberry Pi Zero W"), "{:?}", r.json);
        // The command line, the stream and Home Assistant all come through here.
        assert!(act(&app, Action::parse(a).unwrap()).await.is_err());
    }
    assert_eq!(h.post("/api/power/action", json!({ "action": "wake" })).await.status, S::OK);
    assert!(n.requests.lock().unwrap().iter().all(|r| !r["cmd"].as_str().unwrap().starts_with("gpio_")), "no pin is touched");

    // Saving something else confirms nothing.
    assert_eq!(
        h.post("/api/power", json!({ "press_ms": 400, "button_line": 18 })).await.json["pins_paused"]["was"],
        "Raspberry Pi Zero W (changed since)"
    );
    // These lines are for this board and nobody confirmed them: they wait in the first board too.
    let r = h.post("/api/power", json!({ "press_ms": 410, "button_line": 18 })).await;
    assert_eq!(r.json["pins_paused"]["was"], "Raspberry Pi Zero W (changed since)", "said one time");
    assert_eq!(h.post("/api/power", json!({ "confirm_pins": "yes" })).await.status, S::BAD_REQUEST);
    // Not for an operator, and not without the password check.
    super::perms::user_in(&app, &h, "op3", &[2]).await;
    let mut op = Http::new(&app);
    assert_eq!(op.login_web("op3", "user-password-1", None).await.status, S::OK);
    assert_eq!(op.post("/api/power", json!({ "confirm_pins": true })).await.status, S::FORBIDDEN);
    let mut plain = Http::new(&app);
    assert_eq!(plain.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(plain.post("/api/power", json!({ "confirm_pins": true })).await.status, S::FORBIDDEN, "needs elevation");
    assert!(Settings::load(&app).paused.is_some());

    let r = h.post("/api/power", json!({ "confirm_pins": true })).await;
    assert_eq!((r.status, r.json["pins_paused"].clone()), (S::OK, json!(null)));
    assert_eq!(audited(&app, "power.pins_confirmed"), 1);
    let entry = app.db.audit_list(1, None, "").unwrap().remove(0);
    assert!(
        entry.target.starts_with("Raspberry Pi Zero W (changed since) -> ")
            && entry.target.ends_with("button=gpiochip0/18 reset=gpiochip0/27 led=gpiochip0/22"),
        "{}",
        entry.target
    );
    assert_eq!(h.post("/api/power/action", json!({ "action": "press" })).await.status, S::OK);
    assert_eq!(h.post("/api/power", json!({ "confirm_pins": true })).await.status, S::BAD_REQUEST, "nothing to confirm");

    // Together with a change of the pins it is one request: a second confirmation is no error
    // after the change is already saved.
    let r = h.post("/api/power", json!({ "button_line": 23, "confirm_pins": true })).await;
    assert_eq!((r.status, r.json["button_line"].clone()), (S::OK, json!(23)));
    app.db.set_setting("power.pins_board", "Raspberry Pi Zero W").unwrap();
    let r = h.post("/api/power", json!({ "button_line": 24, "confirm_pins": true })).await;
    assert_eq!((r.status, r.json["button_line"].clone(), r.json["pins_paused"].clone()), (S::OK, json!(24), json!(null)));
    app.db.set_setting("power.pins_board", "Raspberry Pi Zero W").unwrap();
    let r = h.post("/api/power", json!({ "button_line": null, "reset_line": null, "led_line": null, "confirm_pins": true })).await;
    assert_eq!(r.status, S::OK, "no pin is left to confirm");
    assert_eq!(h.post("/api/power", json!({ "button_line": 17 })).await.status, S::OK);

    // A save that changes no pin keeps the name of the board: back there, nothing to confirm.
    app.db.set_setting("power.pins_board", "Raspberry Pi Zero W").unwrap();
    let r = h.post("/api/power", json!({ "press_ms": 420, "button_line": 17, "wol_mac": "00:1a:2b:3c:4d:5e" })).await;
    assert_eq!(r.json["pins_paused"]["was"], "Raspberry Pi Zero W");

    // Back in the first board without a confirmation in between: nothing to do.
    app.db.set_setting("power.pins_board", "Raspberry Pi Zero W").unwrap();
    app.db.set_setting("power.pins_board", crate::boxid::this_board()).unwrap();
    assert!(Settings::load(&app).paused.is_none());
}

/// A serial line: the adapter's end, and the port that TapKVM opens. The port
/// goes away with the adapter's end, as with a USB-serial adapter.
fn serial_line() -> (std::fs::File, String) {
    use std::os::fd::FromRawFd;
    let (mut m, mut s, mut name) = (0, 0, [0 as libc::c_char; 128]);
    // SAFETY: openpty fills two fds and the name buffer, all valid for the call.
    assert_eq!(unsafe { libc::openpty(&mut m, &mut s, name.as_mut_ptr(), std::ptr::null(), std::ptr::null()) }, 0, "openpty");
    // SAFETY: both fds were just returned by openpty and are owned here; openpty wrote a NUL-terminated path.
    let (far, near, port) =
        unsafe { (std::fs::File::from_raw_fd(m), std::fs::File::from_raw_fd(s), std::ffi::CStr::from_ptr(name.as_ptr())) };
    std::mem::forget(near); // stays open: without it, the far end reports a hang-up
    (far, port.to_string_lossy().into_owned())
}

/// D246: the USB device for a computer, clicks from the second mouse, and the speed of a CH9329.
#[tokio::test(flavor = "multi_thread")]
async fn the_computer_device_and_the_module_speed_over_the_api() {
    let rig = Rig::new("computer").await;
    let (_far, port) = serial_line();
    rig.enable("relative");
    let mut h = Http::new(&rig.app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let g = h.get("/api/kvm").await.json;
    assert_eq!((&g["usb_layout"], &g["split_clicks"]), (&json!("device"), &json!(false)), "nothing changes for a DVR");
    for bad in [json!({ "usb_layout": "pc" }), json!({ "split_clicks": 1 })] {
        assert_eq!(h.post("/api/kvm", bad).await.status, S::BAD_REQUEST);
    }
    // Only a CH9329 has a speed that TapKVM can change.
    assert_eq!(h.post("/api/kvm/speed", json!({ "baud": 57600 })).await.status, S::BAD_REQUEST);
    let on = json!({ "adapter": "ch9329", "serial_port": port, "serial_baud": 9600, "usb_layout": "computer", "split_clicks": true });
    let r = h.post("/api/kvm", on).await;
    assert_eq!((r.status, &r.json["usb_layout"], &r.json["split_clicks"]), (S::OK, &json!("computer"), &json!(true)), "{:?}", r.json);
    let s = crate::kvm::KvmSettings::load(&rig.app);
    assert!(matches!(s.output(&rig.app), crate::kvm::Output::Serial { shape, .. } if shape.computer && shape.split && shape.relative));
    rig.app.db.set_setting("kvm.mouse_mode", "absolute").unwrap();
    let s = crate::kvm::KvmSettings::load(&rig.app);
    assert!(
        matches!(s.output(&rig.app), crate::kvm::Output::Serial { shape, .. } if !shape.relative),
        "a change of the type reaches the adapter"
    );
    assert_eq!(h.post("/api/kvm/speed", json!({ "baud": 1200 })).await.status, S::BAD_REQUEST);
    // A module that says nothing: TapKVM changes nothing, and says what to do.
    let r = h.post("/api/kvm/speed", json!({ "baud": 57600 })).await;
    assert_eq!(r.status, S::BAD_REQUEST);
    assert!(r.json["error"].as_str().is_some_and(|e| e.contains("changed nothing")), "{:?}", r.json);
    assert_eq!(h.get("/api/kvm").await.json["serial_baud"], 9600);
}

/// What the test of an adapter says about wires and settings that are wrong. Control stays
/// available each time: typing needs only the wire to the adapter.
#[tokio::test(flavor = "multi_thread")]
async fn the_adapter_test_tells_what_is_wrong() {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
    const SILENT: u8 = 0;
    const ECHO: u8 = 1;
    const CHIP: u8 = 2;
    const PICO: u8 = 3;
    const PICO_LOSES_ONE: u8 = 4;
    let rig = Rig::new("detect").await;
    let (mut far, port) = serial_line();
    rig.enable("relative");
    rig.app.db.set_setting("kvm.adapter", "bridge").unwrap();
    rig.app.db.set_setting("kvm.serial_port", &port).unwrap();
    let what = Arc::new(AtomicU8::new(SILENT));
    let line = what.clone();
    std::thread::spawn(move || {
        let mut b = [0u8; 256];
        while let Ok(n) = far.read(&mut b) {
            let got = &b[..n];
            let question = crate::kvm::adapter::bridge::frame(tapkvm_hid_proto::T_PING, &[]);
            let ping = got.windows(question.len()).any(|w| w == question);
            let answer = match line.load(SeqCst) {
                ECHO => got.to_vec(),
                CHIP if got.starts_with(&[0x57, 0xAB, 0, 1]) => vec![0x57, 0xAB, 0, 0x81, 8, 0x31, 1, 0, 0, 0, 0, 0, 0, 0xBD],
                PICO if ping => crate::kvm::adapter::bridge::frame(tapkvm_hid_proto::T_PONG, &[1, 1]),
                PICO_LOSES_ONE if ping => {
                    line.store(PICO, SeqCst);
                    vec![]
                }
                _ => vec![],
            };
            far.write_all(&answer).unwrap();
        }
    });
    let mut h = Http::new(&rig.app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    let cases = [
        (SILENT, "silent", "one-way wiring"),
        (ECHO, "error", "touch each other"),
        (CHIP, "error", "CH9329 serial-to-USB module answers here at 9600 baud"),
        (PICO_LOSES_ONE, "ok", "TapKVM HID bridge"),
        // It answered before, so the wires are there: silence is a fault now.
        (SILENT, "error", "is silent now"),
    ];
    for (kind, key, text) in cases {
        what.store(kind, SeqCst);
        let r = h.post("/api/kvm/test", json!({})).await.json;
        assert!(r[key] != Value::Null && r[key] != false && r.to_string().contains(text), "{kind}: {r}");
        let g = h.get("/api/kvm").await.json;
        assert_eq!((&g["available"], &g["adapter"]), (&json!(true), &json!("bridge")), "{kind}: {g}");
    }
}

/// D248 over the API: only the packaged firmware, only with elevation, never while somebody has
/// control. The version on the Pico shows without a question from a person.
#[tokio::test(flavor = "multi_thread")]
async fn the_firmware_of_a_pico_over_the_api() {
    use crate::kvm::firmware::packaged;
    use tapkvm_hid_proto::{Parser, T_PING, T_PONG, encode, update::*};
    let rig = Rig::new("firmware").await;
    let (mut far, port) = serial_line();
    rig.enable("relative");
    rig.app.db.set_setting("kvm.adapter", "bridge").unwrap();
    rig.app.db.set_setting("kvm.serial_port", &port).unwrap();
    let mut h = Http::new(&rig.app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    let path = "/api/kvm/firmware";
    assert_eq!(h.post(path, json!({ "action": "update" })).await.status, S::FORBIDDEN, "not elevated");
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);
    for bad in [json!({}), json!({ "action": "flash" }), json!({ "file": "/tmp/a.uf2" })] {
        assert!(h.post(path, bad).await.status.is_client_error());
    }
    // One-way wiring: a clear message, and the attempt is in the audit trail.
    let r = h.post(path, json!({ "action": "update" })).await;
    assert!(r.status == S::BAD_REQUEST && r.json["error"].as_str().unwrap().contains("return wire"), "{:?}", r.json);
    assert_eq!(
        h.get("/api/kvm").await.json["firmware"],
        json!({ "packaged": packaged(), "busy": false, "percent": null, "asked": false, "pico": null })
    );

    // The return wire is there now, with firmware 1.0.0.
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut p, mut b) = (Parser::new(), [0u8; 1]);
        while far.read_exact(&mut b).is_ok() {
            let answer = match p.push(b[0]) {
                Some((T_PING, _)) => (T_PONG, vec![1, 1, 0]),
                Some((T_ASK, d)) => {
                    let version = version_number("1.0.0").unwrap();
                    let h = Here { yours: d.try_into().unwrap(), mine: [7; 8], who: WHO_FIRMWARE, chip: CHIP_RP2040, version };
                    (T_HERE, h.write().to_vec())
                }
                _ => continue,
            };
            let mut f = [0; tapkvm_hid_proto::MAX_FRAME];
            let n = encode(answer.0, &answer.1, &mut f);
            far.write_all(&f[..n]).unwrap();
        }
    });
    assert_eq!(h.post("/api/kvm/test", json!({})).await.json["ok"], true);
    let f = h.get("/api/kvm").await.json["firmware"].clone();
    assert_eq!((&f["asked"], &f["pico"]["version"], &f["pico"]["current"]), (&json!(true), &json!("1.0.0"), &json!(false)), "{f}");
    let r = h.post(path, json!({ "action": "check" })).await;
    assert_eq!((r.status, &r.json["board"], &r.json["packaged"]), (S::OK, &json!("Pico"), &json!(packaged())));

    // Somebody has control: nothing starts.
    rig.app.kvm.take(&rig.app, 1, "admin", "192.0.2.7").unwrap();
    let r = h.post(path, json!({ "action": "update" })).await;
    assert!(r.status == S::BAD_REQUEST && r.json["error"].as_str().unwrap().contains("Release control first"), "{:?}", r.json);
    let r = h.post(path, json!({ "action": "newest" })).await;
    assert!(r.status == S::BAD_REQUEST && r.json["error"].as_str().unwrap().contains("Release control first"), "{:?}", r.json);
    rig.app.kvm.release(&rig.app, None, "test");

    // D275: the Pico says which board it is, and only then the download starts. A download that
    // fails its checks sends nothing. Each attempt is in the trail with its version.
    let fails = async |board: &str| {
        assert_eq!(board, "Pico");
        Err("SHA256SUMS is not signed".to_string())
    };
    assert!(crate::kvm::firmware_from(&rig.app, "admin", "192.0.2.7", fails).await.unwrap_err().contains("not signed"));
    let wrong = async |_: &str| Ok(crate::kvm::firmware_github::Ready { version: "9.9.9".into(), image: vec![0; 300] });
    assert!(crate::kvm::firmware_from(&rig.app, "admin", "192.0.2.7", wrong).await.unwrap_err().contains("changed nothing"));
    // No repository is set: a clear message, and no request goes out.
    rig.app.db.set_setting("update.github_repo", "off").unwrap();
    let r = h.post(path, json!({ "action": "newest" })).await;
    assert!(r.status == S::BAD_REQUEST && r.json["error"].as_str().unwrap().contains("No GitHub repository"), "{:?}", r.json);

    let log = rig.app.db.audit_list(50, None, "").unwrap();
    let mine: Vec<_> = log.iter().filter(|e| e.action == "kvm.firmware_update").collect();
    assert!(mine.len() == 6 && mine.iter().all(|e| e.result != "ok"), "each refusal is in the trail: {mine:?}");
    assert_eq!(mine.iter().filter(|e| e.target == "9.9.9 from GitHub").count(), 1);
}

/// One-way and two-way wiring as the page and the command line see them (D201):
/// a silent line is "ready" with a plain note, an answer is "found", and an
/// adapter that was unplugged leaves nothing of either behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_serial_adapter_from_silent_to_found_to_unplugged() {
    use std::io::Write;
    let rig = Rig::new("wiring").await;
    let (mut far, port) = serial_line();
    rig.enable("relative");
    rig.app.db.set_setting("kvm.adapter", "bridge").unwrap();
    rig.app.db.set_setting("kvm.serial_port", &port).unwrap();
    let mut h = Http::new(&rig.app);
    assert_eq!(h.login_web("admin", ADMIN_PW.as_str(), None).await.status, S::OK);
    assert_eq!(h.post("/api/elevate", json!({ "password": ADMIN_PW.as_str() })).await.status, S::OK);

    // One-way: nothing comes back.
    let t = h.post("/api/kvm/test", json!({})).await;
    assert_eq!((t.status, &t.json["silent"], &t.json["error"]), (S::OK, &json!(true), &json!(null)), "{:?}", t.json);
    let g = h.get("/api/kvm").await.json;
    assert_eq!((&g["available"], &g["unconfirmed"], &g["adapter_info"]["silent"]), (&json!(true), &json!(true), &json!(true)), "{g}");
    let help = g["help"].as_str().unwrap();
    assert!(help.contains("3.3 V") && help.contains("logic level converter"), "{help}");
    assert!(g["adapter_advice"].as_str().is_some_and(|t| t.contains("Pico")) && g["adapter_needed"].is_boolean(), "{g}");
    assert_eq!((&g["port_warning"], &g["board_usb_ports"].is_array()), (&json!(null), &true), "{g}");
    let ctl = || crate::control::Ctl::Kvm { test: true };
    let c = crate::control::execute(&rig.app.db, Some(&rig.app), ctl()).await.unwrap();
    assert_eq!((&c["available"], &c["help"], &c["adapter_info"]["silent"]), (&json!(true), &g["help"], &json!(true)), "{c}");
    assert_eq!((&c["adapter_advice"], &c["adapter_needed"]), (&g["adapter_advice"], &g["adapter_needed"]), "{c}");

    // Two-way: the answer arrives, and the note goes.
    let mut pong = [0; tapkvm_hid_proto::MAX_FRAME];
    let n = tapkvm_hid_proto::encode(tapkvm_hid_proto::T_PONG, &[tapkvm_hid_proto::VERSION, 1], &mut pong);
    let answer = std::thread::spawn(move || {
        for _ in 0..40 {
            far.write_all(&pong[..n]).unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        far
    });
    let t = h.post("/api/kvm/test", json!({})).await.json;
    assert_eq!((&t["ok"], &t["usb_connected"]), (&json!(true), &json!(true)), "{t}");
    let g = h.get("/api/kvm").await.json;
    assert_eq!((&g["unconfirmed"], &g["note"], &g["help"]), (&json!(false), &json!(null), &json!(null)), "{g}");
    let far = tokio::task::spawn_blocking(|| answer.join().unwrap()).await.unwrap();

    // Unplugged while the server runs.
    let task = tokio::spawn(crate::kvm::run(rig.app.clone()));
    drop(far);
    eventually("the old answer is forgotten", 12, || rig.app.kvm.adapter_info().is_null()).await;
    let g = h.get("/api/kvm").await.json;
    assert_eq!((&g["available"], &g["unconfirmed"], &g["help"]), (&json!(false), &json!(false), &json!(null)), "{g}");
    assert!(g["note"].as_str().unwrap().contains("not found"), "{g}");
    task.abort();
}
