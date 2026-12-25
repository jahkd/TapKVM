//! Debug builds only: draw every screen and dialog in a real window and save
//! each as a PNG, so the look can be checked without a server (D124).
//!
//! ```text
//! TAPKVM_UI_SHOTS=/tmp/shots cargo run -p tapkvm-client
//! ```
//! The settings file used is `<folder>/client.toml`, never the user's own.

use super::dialogs::{Dialog, Pending};
use super::{TapKvmApp, fixtures};
use crate::config::{Profile, Scaling};
use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

type Scene = (&'static str, fn() -> TapKvmApp);

fn with(d: Dialog) -> TapKvmApp {
    let (mut a, _) = fixtures::playing(true);
    a.dialog = Some(d);
    a
}

fn server_tab(tab: usize) -> TapKvmApp {
    let (a, _) = fixtures::playing(true);
    let s = a.cfg.servers[0].clone();
    let mut a = a;
    a.dialog = Some(Dialog::Server {
        address: s.address,
        name: s.name,
        draft: Profile { volume: Some(0.6), ..Default::default() },
        error: None,
        tab,
    });
    a
}

pub(super) const SCENES: &[Scene] = &[
    ("01-servers", fixtures::listing),
    ("02-servers-empty", || {
        let mut a = fixtures::listing();
        a.cfg.servers.clear();
        a.error = Some("cannot reach server: connection timed out".into());
        a
    }),
    ("03-picture", || fixtures::playing(true).0),
    ("04-picture-in-control", || {
        let (a, _) = fixtures::playing(true);
        a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
        let mut a = a;
        a.show_stats = true;
        a
    }),
    ("05-picture-unencrypted-fill", || {
        let (mut a, _) = fixtures::playing(false);
        a.current.as_mut().unwrap().profile.scaling = Scaling::Fill;
        a
    }),
    ("06-no-signal", || {
        let (a, _) = fixtures::playing(true);
        {
            let mut s = a.shared.lock().unwrap();
            s.input = Some(tapkvm_proto::InputState::Lost);
            s.hint = Some("The source sends no signal. Check that it is switched on and the HDMI cable is in.".into());
        }
        a
    }),
    ("07-connection-lost", || {
        let (a, _) = fixtures::playing(true);
        {
            let mut s = a.shared.lock().unwrap();
            s.connected = false;
            s.connection = "connection lost (error sending request for url (https://a-long-name-of-a-box.example.com:8443/api/stream), no answer after a long wait), retrying in 30 s".into();
        }
        a
    }),
    ("08-update", || {
        let mut a = fixtures::listing();
        a.update_notice = Some("Version 9.9.9 is installed. It runs from the next start.".into());
        a.update_ready = Some(crate::update::Outcome::Restart { version: "9.9.9".into() });
        a
    }),
    ("09-update-later", || {
        let mut a = fixtures::listing();
        a.update_notice = Some("Update 9.9.9 available on GitHub: Help → Install update".into());
        a.notice_shown = a.update_notice.clone();
        a
    }),
    ("10-about", || with(Dialog::About)),
    ("11-shortcuts", || with(Dialog::Shortcuts)),
    ("12-connection-details", || with(Dialog::ConnectionDetails)),
    ("13-preferences", || {
        let (a, _) = fixtures::playing(true);
        let d = Dialog::Preferences { draft: a.cfg.app.clone(), device: a.cfg.device_name(), default: a.cfg.default.clone() };
        let mut a = a;
        a.dialog = Some(d);
        a
    }),
    ("14-server-settings", || server_tab(0)),
    ("15-server-connection", || server_tab(1)),
    ("16-server-picture", || server_tab(2)),
    ("17-server-sound", || server_tab(3)),
    ("18-server-control", || server_tab(4)),
    ("19-confirm", || {
        with(Dialog::Confirm {
            title: "Press the power button?".into(),
            text: "The box presses the source's power button briefly: a running computer usually shuts down or sleeps, one that is off starts.".into(),
            ok: "Press it".into(),
            then: Pending::Do(super::actions::Action::Power("press")),
        })
    }),
    ("21-page-remote", || {
        let s = tapkvm_reach::page::PageStatus { remote: false, tunnel: true, can_open: true, can_change: true };
        with(Dialog::PageRemote { status: Some(Ok(s)) })
    }),
    ("22-page-confirm", || {
        with(Dialog::PageConfirm {
            ask: super::admin_page::PageAsk::Open,
            totp: true,
            text: String::new(),
            error: Some("That code is wrong. Try again.".into()),
            busy: false,
        })
    }),
    ("23-restart-of-the-box", || {
        let (a, _) = fixtures::playing(true);
        let notice = tapkvm_reach::restart::Restart::told(Some(300), "System updates are installed.", true, std::time::Instant::now());
        a.shared.lock().unwrap().restart = notice;
        a
    }),
    ("20-type-text", || with(Dialog::TypeText { text: "sudo systemctl restart nginx".into() })),
];

pub(super) struct Shots {
    dir: PathBuf,
    scene: usize,
    frames: u32,
    app: TapKvmApp,
    pending: Arc<Mutex<u32>>,
}

impl Shots {
    pub(super) fn new(dir: PathBuf) -> Self {
        Shots { dir, scene: 0, frames: 0, app: SCENES[0].1(), pending: Arc::new(Mutex::new(0)) }
    }

    /// One frame: draw the scene; after a few frames ask for its picture,
    /// then go on to the next; close the window when every picture is saved.
    pub(super) fn step(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.app.draw(ui);
        self.frames += 1;
        // A few frames so every size has settled, then the picture of this scene.
        if self.frames == 6 {
            let path = self.dir.join(format!("{}.png", SCENES[self.scene].0));
            let pending = self.pending.clone();
            *pending.lock().unwrap() += 1;
            ctx.request_screenshot(move |img| {
                let _ = crate::png::encode_rgba(img.width(), img.height(), img.as_raw()).map(|p| std::fs::write(&path, p));
                *pending.lock().unwrap() -= 1;
            });
        }
        if self.frames >= 9 {
            self.frames = 0;
            self.scene += 1;
            match SCENES.get(self.scene) {
                Some((_, make)) => self.app = make(),
                None => {
                    self.scene = SCENES.len() - 1;
                    if *self.pending.lock().unwrap() == 0 {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }
        ctx.request_repaint();
    }
}
