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

const SCENES: &[Scene] = &[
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
    ("20-type-text", || with(Dialog::TypeText { text: "sudo systemctl restart nginx".into() })),
];

struct Shots {
    dir: PathBuf,
    scene: usize,
    frames: u32,
    app: TapKvmApp,
    pending: Arc<Mutex<u32>>,
}

impl eframe::App for Shots {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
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

pub fn run(dir: PathBuf) -> anyhow::Result<()> {
    std::fs::create_dir_all(&dir)?;
    // SAFETY: nothing else runs yet; the app's settings go to this folder.
    unsafe { std::env::set_var("TAPKVM_CLIENT_CONFIG", dir.join("client.toml")) };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("TapKVM (screenshots)").with_inner_size([1180.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "TapKVM",
        opts,
        Box::new(move |cc| {
            super::apply_prefs(&cc.egui_ctx, &Default::default());
            Ok(Box::new(Shots { dir, scene: 0, frames: 0, app: SCENES[0].1(), pending: Arc::new(Mutex::new(0)) }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI failed: {e}"))
}
