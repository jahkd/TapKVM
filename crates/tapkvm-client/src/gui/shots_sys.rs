//! Debug builds only: the real window `shots.rs` draws its scenes in
//! (`TAPKVM_UI_SHOTS=<folder>`). The scenes and the stepping are in
//! `shots.rs` and tested there.

use super::shots::Shots;
use eframe::egui;
use std::path::PathBuf;

impl eframe::App for Shots {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.step(ui);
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
            super::bundled_fonts(&cc.egui_ctx);
            let light = std::env::var("TAPKVM_UI_SHOTS_THEME").is_ok_and(|t| t == "light");
            let theme = if light { crate::config::Theme::Light } else { crate::config::Theme::Dark };
            super::apply_prefs(&cc.egui_ctx, &crate::config::AppPrefs { theme, ..Default::default() });
            Ok(Box::new(Shots::new(dir)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI failed: {e}"))
}
