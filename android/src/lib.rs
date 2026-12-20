//! TapKVM for Android, a preview (docs/ANDROID.md): the touch interface of
//! android/DESIGN.md, with first contact, sign-in and the live picture from a
//! real box (live.rs). The box list still holds sample boxes and several
//! entries only say what they will do (mock.rs).
//!
//! The APK: scripts/build-android.sh. The screens and the stream also build on
//! a PC, where `cargo test -p tapkvm-android` tests them (tests.rs); only the
//! entry point, the phone's settings and JNI below are Android's.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[path = "../../crates/tapkvm-client/src/touch_theme.rs"]
mod touch_theme;

mod mock;

/// What Android's threads hand the screens.
mod inbox;

/// Boxes on this network (mDNS).
mod nearby;

/// The boxes this phone knows, kept between runs.
mod store;

/// Whether each kept box answers (its chip on the list).
mod status;

/// Where the screens may draw (system bars, cut-out, keyboard).
mod safe_area;

/// JNI: the Java activity's calls in, and the app's calls out.
#[cfg(target_os = "android")]
mod jni_sys;

/// The desktop client's stand-in box (HTTPS and the stream WebSocket, played from a script).
#[cfg(test)]
#[path = "../../crates/tapkvm-client/src/tests/fake_server.rs"]
mod fake_server;

#[cfg(target_os = "android")]
use eframe::egui;
#[cfg(target_os = "android")]
use egui_winit::winit::platform::android::activity::AndroidApp;

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info));
    let opts = eframe::NativeOptions { android_app: Some(app.clone()), renderer: eframe::Renderer::Glow, ..Default::default() };
    let _ = eframe::run_native(
        "TapKVM",
        opts,
        Box::new(move |cc| {
            inbox::start(&cc.egui_ctx);
            let mock = if cfg!(feature = "samples") {
                mock::Mock::new(report())
            } else {
                // The kept boxes: the app's private storage, the tokens sealed in the Keystore.
                let m = mock::Mock::real(report());
                match app.internal_data_path() {
                    Some(d) => m.with_store(d.join("boxes.json"), Box::new(jni_sys::KeystoreSealer(app.clone()))),
                    None => m,
                }
            };
            Ok(Box::new(App {
                landscape: None,
                take_back: None,
                night: None,
                dark: None,
                ime: None,
                paster: mock::Paster::default(),
                app,
                mock,
            }))
        }),
    );
}

/// Reads the phone's night mode and content area, then draws the screens (mock.rs).
#[cfg(target_os = "android")]
struct App {
    landscape: Option<bool>,
    /// Whether the activity hands Back to the app (last told).
    take_back: Option<bool>,
    /// The phone's night mode, as last seen (logged when it changes).
    night: Option<Option<bool>>,
    /// The theme last told to the activity.
    dark: Option<bool>,
    ime: Option<mock::ImeKept>,
    paster: mock::Paster,
    app: AndroidApp,
    mock: mock::Mock,
}

#[cfg(target_os = "android")]
impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        use egui_winit::winit::platform::android::activity::ndk::configuration::UiModeNight;
        // The activity's report first: android-activity's configuration went stale.
        let system_dark = inbox::night().or(match self.app.config().ui_mode_night() {
            UiModeNight::Yes => Some(true),
            UiModeNight::No => Some(false),
            _ => None,
        });
        if self.night != Some(system_dark) {
            self.night = Some(system_dark);
            log::info!("tapkvm-android: system night mode {system_dark:?}, theme choice {:?}", self.mock.choice);
        }
        let dark = touch_theme::resolve(self.mock.choice, system_dark);
        if self.dark != Some(dark) {
            self.dark = Some(dark);
            self.mock.requests.push(mock::Request::Dark(dark));
        }
        let p = touch_theme::apply(ui, dark);
        // Where the screens may draw: the window minus status bar, navigation bar,
        // cut-out and on-screen keyboard (safe_area.rs).
        let ppp = ui.ctx().pixels_per_point();
        let full = ui.max_rect();
        let cr = self.app.content_rect();
        let (w, h) = ((full.max.x * ppp).round() as i32, (full.max.y * ppp).round() as i32);
        let a = safe_area::area(w, h, [cr.left, cr.top, cr.right, cr.bottom], safe_area::insets());
        let inner =
            egui::Rect::from_min_max(egui::pos2(a[0] as f32 / ppp, a[1] as f32 / ppp), egui::pos2(a[2] as f32 / ppp, a[3] as f32 / ppp))
                .intersect(full);
        let l = format!(
            "screen {:.0}×{:.0} dp, content {:.0}×{:.0} dp at {:?}",
            full.width(),
            full.height(),
            inner.width(),
            inner.height(),
            inner.min
        );
        if self.mock.report.last() != Some(&l) {
            log::info!("tapkvm-android: {l}");
            self.mock.report.retain(|x| !x.starts_with("screen "));
            self.mock.report.push(l);
        }
        // Links, camera frames and pictures from Android, before the screens draw.

        let now = ui.input(|i| i.time);
        for ev in inbox::INBOX.take() {
            self.mock.receive(ev, now);
        }
        // Paste (mock::Paster): focus back to the field, then the text into it.
        let ctx = ui.ctx().clone();
        let text_focus = if ctx.egui_wants_keyboard_input() { ctx.memory(|m| m.focused()) } else { None };
        let (refocus, paste) = self.paster.frame(text_focus);
        if let Some(id) = refocus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if let Some(t) = paste {
            ctx.input_mut(|i| i.events.push(egui::Event::Paste(t)));
        }
        self.mock.ui(ui, &p, dark, full, inner);
        // Inside the right end of the focused field, where it covers nothing else.
        if let Some(field) = text_focus.and_then(|id| ctx.read_response(id)) {
            egui::Area::new(egui::Id::NULL.with("tapkvm-paste"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::RIGHT_CENTER)
                .fixed_pos(egui::pos2(field.rect.right() - 6.0, field.rect.center().y))
                .show(&ctx, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    if ui.add(touch_theme::tonal(&p, "Paste")).clicked()
                        && let Some(t) = jni_sys::clip_text(&self.app)
                    {
                        self.paster.paste(t);
                    }
                });
        }
        let take = !self.mock.at_root();
        if self.take_back != Some(take) {
            self.take_back = Some(take);
            self.mock.requests.push(mock::Request::TakeBack(take));
        }
        for r in std::mem::take(&mut self.mock.requests) {
            jni_sys::request(&self.app, &r);
        }
        let want = self.mock.wants_landscape();
        if self.landscape != Some(want) {
            self.landscape = Some(want);
            // sensorLandscape (either way up) while watching; otherwise the person's choice.
            jni_sys::set_orientation(&self.app, if want { 6 } else { -1 });
        }
        // egui drops its keyboard request on some frames while a text field keeps focus; winit
        // then hides and re-shows Android's keyboard many times a second. Keep the request
        // while the same widget has focus.
        let foc = ui.ctx().memory(|m| m.focused());
        let now = ui.ctx().output(|o| o.ime);
        let t = ui.input(|i| i.time);
        if let Some(ime) = mock::steady_ime(&mut self.ime, foc, now, t)
            && now.is_none()
        {
            ui.ctx().output_mut(|o| o.ime = Some(ime));
        }
    }
}

/// Diagnostics: one line per part of the stack, as it runs on this device.
#[cfg(target_os = "android")]
fn report() -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let mut v = vec![format!("TapKVM {} (protocol {})", env!("CARGO_PKG_VERSION"), tapkvm_proto::PROTOCOL_VERSION)];
    let h264 = openh264::decoder::Decoder::new().is_ok();
    v.push(format!("openh264 decoder: {}", if h264 { "ok" } else { "FAILED" }));
    let _ = opus_decoder::OpusDecoder::new(48000, 2);
    let host = cpal::default_host();
    v.push(format!("sound: {:?}, {} output devices", host.id(), host.output_devices().map(|d| d.count()).unwrap_or(0)));
    v.push(match host.default_output_device().map(|d| d.default_output_config()) {
        Some(Ok(c)) => format!("default output: {} Hz, {} ch, {:?}", c.sample_rate(), c.channels(), c.sample_format()),
        Some(Err(e)) => format!("default output: error {e}"),
        None => "default output: none".into(),
    });
    for l in &v {
        log::info!("tapkvm-android: {l}");
    }
    v
}
