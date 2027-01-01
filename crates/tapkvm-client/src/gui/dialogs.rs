//! The client's dialog boxes (D124): preferences, a server's settings,
//! connection details, shortcuts, about, questions and messages.

use super::TapKvmApp;
use super::actions::{Action, shortcuts};
use super::admin_page::{PageAsk, remote_words};
use crate::config::{AppPrefs, LocalCursor, Profile, Scaling, Theme, VideoDecoding};
use crate::tls;
use eframe::egui;

pub enum Dialog {
    About,
    Shortcuts,
    ConnectionDetails,
    Preferences {
        draft: AppPrefs,
        device: String,
        default: Option<String>,
        /// What the dialog showed when it opened: only a difference from it is saved.
        shown: Box<ShownPrefs>,
    },
    /// One server's name and profile.
    Server {
        address: String,
        name: String,
        draft: Profile,
        error: Option<String>,
        /// The page shown: 0 server, 1 connection, 2 picture, 3 sound, 4 keyboard and mouse.
        tab: usize,
        /// The name and the profile when the dialog opened, as in Preferences.
        shown: Box<(String, Profile)>,
    },
    /// A question before something that can't be taken back.
    Confirm {
        title: String,
        text: String,
        ok: String,
        then: Pending,
    },
    /// Text to type on the source (D73).
    TypeText {
        text: String,
    },
    Message {
        title: String,
        text: String,
    },
    /// The update that the app tells about now (its notice), with its button.
    Update,
    /// The admin page over the internet: the switch (D185). `None`: the box is asked.
    PageRemote {
        status: Option<Result<tapkvm_reach::page::PageStatus, String>>,
    },
    /// The check before the admin page opens from away, or the switch changes.
    PageConfirm {
        ask: PageAsk,
        totp: bool,
        text: String,
        error: Option<String>,
        busy: bool,
    },
}

/// The values of Preferences.
#[derive(Debug, Clone, Default)]
pub struct ShownPrefs {
    pub app: AppPrefs,
    pub device: String,
    pub default: Option<String>,
}

/// What the box gets with *Share device details* (D259): each part of `State::about`.
const SHARED_DETAILS: &str = "An admin of the box can then see the version of this app, the system and the processor. They also see what decodes the video, and what the video hardware can do. Each ten seconds, the app also sends numbers about the stream, such as its speed and lost pictures. It sends no picture. It has no names, addresses or files. The box forgets it when you disconnect.";

/// The values of *Video decoding* with their texts. Automatic depends on the system.
fn decoding_choices(automatic_uses_hardware: bool) -> [(VideoDecoding, &'static str, &'static str); 3] {
    let automatic = if automatic_uses_hardware {
        "The app selects the decoder. On this system, it uses the graphics chip if it works and is fast enough."
    } else {
        "The app selects the decoder. On this system, it uses software."
    };
    [
        (VideoDecoding::Automatic, "Automatic", automatic),
        (VideoDecoding::Hardware, "Hardware", "The graphics chip decodes the video. If it fails, the app continues in software."),
        (VideoDecoding::Software, "Software", "The processor decodes the video. Select this if the picture is wrong or stops."),
    ]
}

impl Dialog {
    /// Preferences, with the settings of now.
    pub fn preferences(cfg: &crate::config::ClientConfig) -> Self {
        let shown = ShownPrefs { app: cfg.app.clone(), device: cfg.device_name(), default: cfg.default.clone() };
        let ShownPrefs { app: draft, device, default } = shown.clone();
        Dialog::Preferences { draft, device, default, shown: shown.into() }
    }
}

/// What a confirmed question does.
#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    Do(Action),
    /// Forget the server at this address.
    Forget(String),
    /// Install the program that this box offers (its release signature is not checked).
    InstallFromBox(Box<(crate::config::ServerEntry, crate::update::UpdateInfo)>),
}

/// What a dialog asks the app to do when it closes.
enum Outcome {
    Keep(Dialog),
    Close,
    Run(Pending),
    SavePreferences(AppPrefs, String, Option<String>, Box<ShownPrefs>),
    SaveServer {
        address: String,
        name: String,
        profile: Profile,
        /// The internet address as typed (D159); checked when saved.
        tunnel: String,
        /// Remove the saved internet address (the Remove button).
        remove_tunnel: bool,
        shown: Box<(String, Profile)>,
    },
    Type(String),
    /// Ask the box about its admin page; the dialog waits for the answer.
    Page(PageAsk, Option<tapkvm_reach::page::Confirm>, Dialog),
    Open(Dialog),
    /// Full screen at login on or off for a server; the dialog stays open.
    Kiosk(bool, Option<String>, Dialog),
}

/// The pages of a server's settings.
pub const SERVER_TABS: [&str; 5] = ["Server", "Connection", "Picture", "Sound", "Keyboard and mouse"];

/// The question before a saved box is forgotten.
pub(super) fn forget_question(name: &str, address: &str) -> Dialog {
    let mut text = "Its address, certificate and sign-in are removed from this computer. To connect again you add it and sign in again. \
         The device stays listed on the box until an admin removes it there. Its sign-in stays valid on the box until then.\n\n\
         If full screen at login shows this box, turn it off in Preferences."
        .to_string();
    // The sign-in is also in a settings file that did not read and was kept.
    let kept = crate::config::damaged_copies(&crate::config::path());
    if !kept.is_empty() {
        text += "\n\nA damaged settings file was kept and can still hold the sign-in. Delete it when you do not need it:";
        kept.iter().for_each(|p| text += &format!("\n{}", p.display()));
    }
    Dialog::Confirm { title: format!("Forget \"{name}\"?"), text, ok: "Forget".into(), then: Pending::Forget(address.to_string()) }
}

fn buttons(ui: &mut egui::Ui, ok: &str, cancel: Option<&str>) -> (bool, bool) {
    ui.add_space(10.0);
    let (mut yes, mut no) = (false, false);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        yes = ui.add(super::look::primary(ok)).clicked();
        if let Some(c) = cancel {
            no = ui.button(c).clicked();
        }
    });
    (yes, no)
}

/// The long part of a dialog: in a low window it scrolls, and the title and the buttons stay in view.
fn scrolling(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let room = (ui.ctx().content_rect().height() - 210.0).max(120.0);
    egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, add);
}

/// The switch for the admin page over the internet (D185).
fn page_remote_ui(ui: &mut egui::Ui, name: &str, status: Option<Result<tapkvm_reach::page::PageStatus, String>>) -> Outcome {
    ui.heading("Admin page over the internet");
    ui.weak(name);
    ui.add_space(4.0);
    let mut button = None;
    match &status {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Asking the box…");
            });
        }
        Some(Err(e)) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        Some(Ok(s)) => {
            let (text, b) = remote_words(s);
            ui.label(text);
            ui.add_space(4.0);
            ui.weak("Cloudflare cannot read the page: it goes through the encrypted connection of this app. From the internet, the page has all its functions, also the terminal and the files. Use an authenticator on each administrator account.");
            button = b;
        }
    }
    match (button, buttons(ui, button.map_or("Close", |b| b.0), button.map(|_| "Close"))) {
        (Some((_, on)), (true, _)) => Outcome::Page(PageAsk::Remote(on), None, Dialog::PageRemote { status }),
        (None, (true, _)) | (_, (_, true)) => Outcome::Close,
        _ => Outcome::Keep(Dialog::PageRemote { status }),
    }
}

/// The check of Elevate: the authenticator code, or the password.
fn page_confirm_ui(
    ui: &mut egui::Ui,
    name: &str,
    ask: PageAsk,
    totp: bool,
    mut text: String,
    error: Option<String>,
    busy: bool,
) -> Outcome {
    ui.heading(if ask == PageAsk::Open { "Open the admin page" } else { "Admin page over the internet" });
    ui.weak(name);
    ui.add_space(4.0);
    ui.label(if totp { "Enter the 6-digit code from your authenticator app." } else { "Enter your TapKVM password." });
    let field = egui::TextEdit::singleline(&mut text).password(!totp).desired_width(240.0).char_limit(256);
    let r = ui.add_enabled(!busy, field);
    if !busy && ui.memory(|m| m.focused().is_none()) && !r.lost_focus() {
        r.request_focus();
    }
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if let Some(e) = &error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    if busy {
        ui.spinner();
    }
    let (yes, no) = buttons(ui, "Continue", Some("Cancel"));
    if no {
        return Outcome::Close;
    }
    if (yes || enter) && !busy && !text.trim().is_empty() {
        let c = tapkvm_reach::page::Confirm::typed(totp, if totp { text.trim() } else { &text });
        return Outcome::Page(ask, Some(c), Dialog::PageConfirm { ask, totp, text: String::new(), error: None, busy: true });
    }
    Outcome::Keep(Dialog::PageConfirm { ask, totp, text, error, busy })
}

/// The title and the text of a dialog for an error.
pub(super) fn error_words(e: &str, signing_in: bool) -> (&'static str, String) {
    let (title, text) = if let Some(why) = e.strip_prefix("cannot reach server: ") {
        ("Cannot reach the box", why)
    } else if e.starts_with("could not save") || e.contains("settings file") {
        ("Settings file", e)
    } else if signing_in {
        ("Could not sign in", e)
    } else {
        ("Not connected", e)
    };
    (title, sentence(text))
}

/// The title and the text of the dialog for an update notice. A notice names the menu; the
/// dialog has the button itself.
pub(super) fn update_words(n: &str) -> (&'static str, String) {
    let text = n
        .replace(" Help → Install update tries again.", "")
        .replace(": Help → Install update shows the last step.", ". One step is left.")
        .replace(": Help → Install update", ".");
    if let Some(why) = text.strip_prefix("Update not installed: ") {
        ("Update not installed", sentence(why))
    } else if text.contains(" is installed") {
        ("Update installed", text)
    } else if text.contains(" is downloaded") {
        ("Update downloaded", text)
    } else {
        ("Update available", text)
    }
}

/// A reason as a sentence: a capital letter first.
fn sentence(s: &str) -> String {
    let mut c = s.trim().chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    super::look::title(ui, text);
    ui.add_space(2.0);
}

fn row(ui: &mut egui::Ui, name: &str, value: impl Into<egui::WidgetText>) {
    ui.label(name);
    ui.label(value);
    ui.end_row();
}

impl TapKvmApp {
    /// Show the open dialog, if any, and act on its answer.
    pub(super) fn dialogs_ui(&mut self, ctx: &egui::Context) {
        let Some(d) = self.dialog.take() else { return };
        // Each kind of dialog keeps its own size.
        let id = egui::Id::unique(match &d {
            Dialog::About => "tapkvm-about",
            Dialog::Shortcuts => "tapkvm-shortcuts",
            Dialog::ConnectionDetails => "tapkvm-connection",
            Dialog::Preferences { .. } => "tapkvm-preferences",
            Dialog::Server { .. } => "tapkvm-server",
            Dialog::Confirm { .. } => "tapkvm-confirm",
            Dialog::TypeText { .. } => "tapkvm-type",
            Dialog::Message { .. } => "tapkvm-message",
            Dialog::Update => "tapkvm-update",
            Dialog::PageRemote { .. } => "tapkvm-page-remote",
            Dialog::PageConfirm { .. } => "tapkvm-page-confirm",
        });
        let mut out = None;
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::same(20));
        let resp = egui::Modal::new(id).frame(frame).show(ctx, |ui| {
            // The margins of the frame, and a border of the window that stays in view.
            ui.set_max_width((ctx.content_rect().width() - 56.0).min(560.0));
            out = Some(match d {
                Dialog::About => self.about_ui(ui),
                Dialog::Shortcuts => Self::shortcuts_ui(ui),
                Dialog::ConnectionDetails => self.details_ui(ui),
                Dialog::Preferences { draft, device, default, shown } => self.preferences_ui(ui, draft, device, default, shown),
                Dialog::Server { address, name, draft, error, tab, shown } => {
                    self.server_ui(ui, address, name, draft, (error, tab), shown)
                }
                Dialog::Confirm { title, text, ok, then } => {
                    ui.heading(&title);
                    ui.add_space(4.0);
                    ui.label(&text);
                    match buttons(ui, &ok, Some("Cancel")) {
                        (true, _) => Outcome::Run(then),
                        (_, true) => Outcome::Close,
                        _ => Outcome::Keep(Dialog::Confirm { title, text, ok, then }),
                    }
                }
                Dialog::TypeText { mut text } => {
                    ui.heading("Type text on the source");
                    ui.label("The box types this text on the source key by key, in the keyboard layout of the source. Use it for passwords and commands. The text is not kept.");
                    ui.add(egui::TextEdit::multiline(&mut text).desired_rows(4).desired_width(f32::INFINITY).char_limit(4096));
                    ui.weak(format!("{} of 4096 characters", text.chars().count()));
                    match buttons(ui, "Type it", Some("Cancel")) {
                        (true, _) if !text.is_empty() => Outcome::Type(text),
                        (_, true) => Outcome::Close,
                        _ => Outcome::Keep(Dialog::TypeText { text }),
                    }
                }
                Dialog::PageRemote { status } => page_remote_ui(ui, &self.page_box_name(), status),
                Dialog::PageConfirm { ask, totp, text, error, busy } => page_confirm_ui(ui, &self.page_box_name(), ask, totp, text, error, busy),
                Dialog::Update => match self.update_notice.clone() {
                    None => Outcome::Close,
                    Some(n) => {
                        let (title, text) = update_words(&n);
                        ui.heading(title);
                        ui.add_space(4.0);
                        ui.label(text);
                        match buttons(ui, self.update_button(), Some("Later")) {
                            (true, _) => Outcome::Run(Pending::Do(Action::InstallUpdate)),
                            (_, true) => Outcome::Close,
                            _ => Outcome::Keep(Dialog::Update),
                        }
                    }
                },
                Dialog::Message { title, text } => {
                    ui.heading(&title);
                    ui.add_space(4.0);
                    ui.label(&text);
                    if buttons(ui, "OK", None).0 { Outcome::Close } else { Outcome::Keep(Dialog::Message { title, text }) }
                }
            });
        });
        let out = out.unwrap_or(Outcome::Close);
        // Escape or a click beside the box closes it (a question is then not confirmed).
        let out = if resp.should_close() && matches!(out, Outcome::Keep(_)) { Outcome::Close } else { out };
        match out {
            Outcome::Keep(d) | Outcome::Open(d) => self.dialog = Some(d),
            Outcome::Close => {}
            Outcome::Run(Pending::Do(a)) => self.perform_now(a, ctx),
            Outcome::Run(Pending::Forget(address)) => {
                self.forget(&address, ctx);
            }
            Outcome::Run(Pending::InstallFromBox(o)) => self.start_install(super::UpdateOffer::Box(Box::new(o.0), o.1), true, ctx),
            Outcome::Page(ask, confirm, d) => {
                self.dialog = Some(d);
                self.admin_page_ask(ask, confirm, ctx);
            }
            Outcome::Type(text) => self.kvm_send(tapkvm_proto::Control::KvmText { text }),
            Outcome::SavePreferences(prefs, device, default, shown) => {
                let prefs = prefs.sanitized();
                // Only what the person changed here: another window can have saved the rest.
                self.change_cfg(move |c| {
                    c.app.take_changes(&shown.app, &prefs);
                    if device.trim() != shown.device {
                        c.name_device(&device);
                    }
                    if default != shown.default {
                        c.default = default.clone().filter(|d| c.servers.iter().any(|s| s.name == *d));
                    }
                });
                super::apply_prefs(ctx, &self.cfg.app);
            }
            Outcome::SaveServer { address, name, profile, tunnel, remove_tunnel, shown } => {
                if self.save_tunnel(&address, &tunnel, remove_tunnel) {
                    self.save_server(&address, &name, profile, *shown);
                } else {
                    let error = tapkvm_reach::tunnel_host(&tunnel).err().map(str::to_string);
                    self.dialog = Some(Dialog::Server { address, name, draft: profile, error, tab: 0, shown });
                }
            }
            Outcome::Kiosk(on, server, d) => {
                self.dialog = Some(d);
                self.set_kiosk(on, server, ctx);
            }
        }
    }

    fn about_ui(&self, ui: &mut egui::Ui) -> Outcome {
        ui.heading("TapKVM client");
        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
        ui.add_space(6.0);
        ui.label(
            "Watch a TapKVM box's HDMI picture with sound and, when the box allows it, use this window as the source's keyboard and mouse.",
        );
        ui.add_space(6.0);
        super::look::form(ui, "about", 4.0, |ui| {
            row(ui, "Runs on", format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH));
            row(ui, "Settings file", egui::RichText::new(crate::config::path().display().to_string()).monospace());
            row(ui, "Licence", "MIT. Open-source parts are listed in THIRD_PARTY_NOTICES.md.");
            row(ui, "Video", "H.264, decoded by the graphics chip or in software (OpenH264 by Cisco)");
            row(ui, "Security", "TLS to the box with its certificate pinned on first use");
        });
        ui.add_space(4.0);
        ui.weak(
            "The box itself (users, video settings, updates) is managed in its admin page in a browser: the ⋯ menu of the box, or the File menu.",
        );
        if buttons(ui, "Close", None).0 { Outcome::Close } else { Outcome::Keep(Dialog::About) }
    }

    fn shortcuts_ui(ui: &mut egui::Ui) -> Outcome {
        ui.heading("Keyboard shortcuts");
        ui.weak(
            "While this window controls the source, every key goes to the source. Only the shortcuts marked ● still belong to the client.",
        );
        ui.add_space(4.0);
        scrolling(ui, |ui| {
            if super::look::narrow(ui) {
                for s in shortcuts().into_iter().filter(|s| s.listed) {
                    ui.monospace(if s.in_control { format!("{} ●", s.label()) } else { s.label() });
                    ui.label(s.what);
                }
                return;
            }
            egui::Grid::new("keys").num_columns(3).min_row_height(20.0).spacing([16.0, 4.0]).striped(true).show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 20.0;
                for s in shortcuts().into_iter().filter(|s| s.listed) {
                    ui.monospace(s.label());
                    ui.label(s.what);
                    ui.label(if s.in_control { "●" } else { "" });
                    ui.end_row();
                }
            });
        });
        if buttons(ui, "Close", None).0 { Outcome::Close } else { Outcome::Keep(Dialog::Shortcuts) }
    }

    fn details_ui(&self, ui: &mut egui::Ui) -> Outcome {
        ui.heading("Connection details");
        let s = self.shared.lock().unwrap();
        let Some(server) = &self.current else {
            drop(s);
            ui.label("Not connected.");
            return if buttons(ui, "Close", None).0 { Outcome::Close } else { Outcome::Keep(Dialog::ConnectionDetails) };
        };
        let mut copy = false;
        scrolling(ui, |ui| {
            super::look::form(ui, "conn", 4.0, |ui| {
                row(ui, "Server", server.name.as_str());
                row(ui, "Address", egui::RichText::new(server.host_port()).monospace());
                if !s.conn.version.is_empty() {
                    row(ui, "Server version", s.conn.version.as_str());
                }
                row(
                    ui,
                    "Signed in as",
                    if s.conn.role.is_empty() { server.username.clone() } else { format!("{} ({})", server.username, s.conn.role) },
                );
                row(ui, "This device", self.cfg.device_name());
                row(ui, "State", if s.connected { "connected".to_string() } else { s.connection.clone() });
                row(ui, "Encryption", super::encryption_words(s.conn.encrypted));
                if s.connected {
                    row(
                        ui,
                        "Route",
                        if s.conn.tunnel { "over the internet, through the box's tunnel (encrypted end to end)" } else { "this network" },
                    );
                }
                ui.label("Certificate");
                ui.horizontal(|ui| {
                    // It wraps: on one line it is wider than a small window.
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - 60.0).min(400.0));
                        ui.add(egui::Label::new(egui::RichText::new(tls::pretty(&server.fingerprint)).monospace()).wrap());
                    });
                    copy = ui.small_button("Copy").clicked();
                });
                ui.end_row();
                if let Some(v) = &s.video {
                    row(ui, "Picture", format!("{}×{} at {} fps, {} kbit/s target", v.width, v.height, v.fps, v.bitrate_kbps));
                }
                row(ui, "Received", format!("{:.1} fps, {:.2} Mbit/s", s.fps, s.mbps));
                if let Some(l) = s.level {
                    let what = s.tune.as_ref().and_then(|t| t.levels.get(l as usize)).map(super::level_words);
                    let who = if s.auto_quality { "chosen by the box" } else { "fixed" };
                    row(
                        ui,
                        "Quality",
                        match what {
                            Some(w) => format!("level {l} ({w}), {who}"),
                            None => format!("level {l}, {who}"),
                        },
                    );
                }
                if let Some(k) = &s.kvm {
                    row(ui, "Mouse type", super::mouse_words(&k.mode));
                    row(
                        ui,
                        "Remote control",
                        match (&k.controller, k.you, k.available) {
                            (_, true, _) => "this window".to_string(),
                            (Some(c), ..) => format!("held by {c}"),
                            (None, _, true) => "free".to_string(),
                            (None, _, false) => k.note.clone().unwrap_or_else(|| "not available".into()),
                        },
                    );
                }
                row(ui, "Viewers", s.viewers.to_string());
            });
        });
        drop(s);
        if copy {
            ui.ctx().copy_text(tls::pretty(&server.fingerprint));
        }
        ui.add_space(4.0);
        ui.weak("The certificate fingerprint must match the fingerprint on the dashboard of the box. The client kept it when you first connected. If it changes, the client shows a warning.");
        if buttons(ui, "Close", None).0 { Outcome::Close } else { Outcome::Keep(Dialog::ConnectionDetails) }
    }

    fn preferences_ui(
        &self,
        ui: &mut egui::Ui,
        mut draft: AppPrefs,
        mut device: String,
        mut default: Option<String>,
        shown: Box<ShownPrefs>,
    ) -> Outcome {
        ui.heading("Preferences");
        ui.weak("For this app on this computer. Each server has its own settings too (File → Server settings).");
        let mut kiosk: Option<bool> = None;
        // Large text in a small window: the settings scroll, the buttons stay.
        scrolling(ui, |ui| {
            heading(ui, "Appearance");
            super::look::form(ui, "pref-look", 6.0, |ui| {
                ui.label("Theme");
                super::look::line(ui, |ui| {
                    ui.radio_value(&mut draft.theme, Theme::System, "As the system");
                    ui.radio_value(&mut draft.theme, Theme::Light, "Light");
                    ui.radio_value(&mut draft.theme, Theme::Dark, "Dark");
                });
                ui.end_row();
                ui.label("Text and button size");
                ui.add(
                    egui::Slider::new(&mut draft.ui_scale, 0.75..=2.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)),
                );
                ui.end_row();
                ui.label("Show");
                super::look::line(ui, |ui| {
                    ui.checkbox(&mut draft.show_toolbar, "Toolbar");
                    ui.checkbox(&mut draft.show_status_bar, "Status bar");
                });
                ui.end_row();
            });
            heading(ui, "Video");
            super::look::form(ui, "pref-video", 6.0, |ui| {
                ui.label("Video decoding");
                super::look::line(ui, |ui| {
                    for (value, name, text) in decoding_choices(crate::decode::AUTOMATIC_USES_HARDWARE) {
                        ui.radio_value(&mut draft.video_decoding, value, name).on_hover_text(text);
                    }
                });
                ui.end_row();
                let now = Some(self.shared.lock().unwrap())
                    .filter(|s| s.connected)
                    .and_then(|s| s.decoder.as_ref().map(crate::decode::State::in_use));
                if let Some(now) = now {
                    super::look::no_name(ui);
                    ui.add(egui::Label::new(egui::RichText::new(now).small()).wrap());
                    ui.end_row();
                }
            });
            heading(ui, "Starting and closing");
            super::look::form(ui, "pref-start", 6.0, |ui| {
                ui.label("Default server");
                egui::ComboBox::from_id_salt("pref-default").selected_text(default.clone().unwrap_or_else(|| "none".into())).show_ui(
                    ui,
                    |ui| {
                        ui.selectable_value(&mut default, None, "none");
                        for s in &self.cfg.servers {
                            ui.selectable_value(&mut default, Some(s.name.clone()), &s.name);
                        }
                    },
                );
                ui.end_row();
                super::look::no_name(ui);
                ui.add_enabled(default.is_some(), egui::Checkbox::new(&mut draft.connect_on_start, "Connect to it when the app starts"));
                ui.end_row();
                super::look::no_name(ui);
                ui.checkbox(&mut draft.confirm_close, "Ask before closing while controlling a source");
                ui.end_row();
                ui.label("Full screen at login");
                super::look::line(ui, |ui| {
                    let tip = "Plays the default server full screen whenever you log in, and starts it again if it stops";
                    if ui
                        .add_enabled(default.is_some() || self.cfg.servers.len() == 1, egui::Button::new("Turn on"))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        kiosk = Some(true);
                    }
                    if ui.button("Turn off").clicked() {
                        kiosk = Some(false);
                    }
                });
                ui.end_row();
            });
            heading(ui, "This device");
            super::look::form(ui, "pref-dev", 6.0, |ui| {
                ui.label("Name shown on the box");
                ui.add(egui::TextEdit::singleline(&mut device).char_limit(64).hint_text(self.cfg.default_device_name()));
                ui.end_row();
                ui.label("Snapshots folder");
                super::look::line(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.snapshot_dir)
                            .hint_text(super::default_snapshot_dir().display().to_string())
                            .desired_width(300.0),
                    );
                    if ui.small_button("Default").clicked() {
                        draft.snapshot_dir.clear();
                    }
                });
                ui.end_row();
                ui.label("Updates");
                ui.checkbox(&mut draft.check_updates, "After connecting, ask the box for a newer version of this app");
                ui.end_row();
                super::look::no_name(ui);
                ui.checkbox(
                    &mut draft.update_from_github,
                    "Ask GitHub for a newer version (the client checks the signature of the release)",
                );
                ui.end_row();
                super::look::no_name(ui);
                ui.checkbox(&mut draft.install_updates, "Install updates automatically")
                .on_hover_text("The client installs a new version when it finds one on GitHub. It never installs the program of a box by itself. It then starts again when nobody uses the window. For a .deb or .rpm, the update service of the package installs it. Without this service, the client downloads the package and shows the last step.");
                ui.end_row();
                ui.label("GitHub repository");
                ui.vertical(|ui| {
                    super::look::line(ui, |ui| {
                        let builtin = crate::github_update::BUILT_IN_REPO;
                        ui.add_enabled(
                            draft.update_from_github,
                            egui::TextEdit::singleline(&mut draft.update_repo)
                                .hint_text(if builtin.is_empty() { "owner/name" } else { builtin })
                                .desired_width(220.0),
                        );
                        if ui.small_button("Built in").clicked() {
                            draft.update_repo.clear();
                        }
                    });
                    let r = draft.update_repo.trim();
                    if draft.update_from_github && !r.is_empty() && !crate::github_update::valid_repo(r) {
                        ui.colored_label(ui.visuals().error_fg_color, "Must look like owner/name (a GitHub repository).");
                    } else {
                        ui.weak("Empty: the repository built into this client. Only releases signed with TapKVM's release key are used.");
                    }
                });
                ui.end_row();
            });
            heading(ui, "Diagnostics");
            super::look::form(ui, "pref-diag", 6.0, |ui| {
                super::look::no_name(ui);
                ui.checkbox(&mut draft.share_details, "Share device details with the box");
                ui.end_row();
                super::look::no_name(ui);
                ui.add(egui::Label::new(egui::RichText::new(SHARED_DETAILS).small()).wrap());
                ui.end_row();
            });
        });
        if let Some(on) = kiosk {
            // The address: a name can have a space, and a rename does not change the address.
            let server = match &default {
                Some(d) => self.cfg.servers.iter().find(|s| &s.name == d),
                None => self.cfg.servers.first().filter(|_| self.cfg.servers.len() == 1),
            };
            // The launcher takes no IPv6 address: then the name.
            let server = server.map(|s| Some(s.host_port()).filter(|a| crate::kiosk::valid_server(a)).unwrap_or(s.name.clone()));
            return Outcome::Kiosk(on, server, Dialog::Preferences { draft, device, default, shown });
        }
        match buttons(ui, "Save", Some("Cancel")) {
            (true, _) => Outcome::SavePreferences(draft, device, default, shown),
            (_, true) => Outcome::Close,
            _ => Outcome::Keep(Dialog::Preferences { draft, device, default, shown }),
        }
    }

    fn server_ui(
        &self,
        ui: &mut egui::Ui,
        address: String,
        mut name: String,
        mut draft: Profile,
        (error, mut tab): (Option<String>, usize),
        opened: Box<(String, Profile)>,
    ) -> Outcome {
        ui.heading("Server settings");
        let entry = self.cfg.servers.iter().find(|s| s.host_port() == crate::config::normalize_address(&address)).cloned();
        // What is typed for the internet address lives with the dialog's window until saved.
        let tunnel_id = egui::Id::NULL.with(("tapkvm-server-tunnel", address.clone()));
        let mut tunnel: String = ui.data(|d| d.get_temp::<String>(tunnel_id)).unwrap_or_default();
        // The saved one is private and never shown; empty keeps it, unless
        // Remove was clicked (1.2.0 audit: there was no way to remove it).
        let remove_id = tunnel_id.with("remove");
        let mut remove_tunnel = ui.data(|d| d.get_temp::<bool>(remove_id)).unwrap_or(false);
        let saved_tunnel = entry.as_ref().is_some_and(|e| e.tunnel.is_some());
        let mut next = None;
        if let Some(e) = &error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        super::look::line(ui, |ui| {
            for (i, t) in SERVER_TABS.iter().enumerate() {
                ui.selectable_value(&mut tab, i, *t);
            }
        });
        ui.separator();
        ui.set_min_width(ui.available_width().min(520.0));
        ui.vertical(|ui| {
            // Every page is at least this tall, so the buttons don't jump about.
            ui.set_min_height(190.0);
            if tab == 0 {
            super::look::form(ui, "srv-id", 6.0, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut name).char_limit(64));
                ui.end_row();
                row(ui, "Address", egui::RichText::new(&address).monospace());
                if entry.is_some() {
                    ui.label("Internet address");
                    // Private: hidden like a password until Show is ticked.
                    let shown_id = tunnel_id.with("shown");
                    let mut shown = ui.data(|d| d.get_temp::<bool>(shown_id)).unwrap_or(false);
                    super::look::line(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut tunnel)
                                .password(!shown)
                                .hint_text(if remove_tunnel {
                                    "Removed when you save."
                                } else if saved_tunnel {
                                    "Saved. Type a new one to replace it."
                                } else {
                                    "kvm.example.com (remote access, optional)"
                                })
                                .desired_width(320.0),
                        )
                        .on_hover_text("The host name of the Cloudflare tunnel of the box, from its admin page (Settings → Network → Remote access). The client uses it when the box does not answer on this network. After one connection at home, the client knows it.");
                        if ui.checkbox(&mut shown, "Show").changed() {
                            ui.data_mut(|d| d.insert_temp(shown_id, shown));
                        }
                        if saved_tunnel
                            && !remove_tunnel
                            && ui.button("Remove").on_hover_text("Remove the saved internet address when you save").clicked()
                        {
                            remove_tunnel = true;
                            tunnel.clear();
                        }
                    });
                    ui.end_row();
                }
                if let Some(e) = &entry {
                    row(ui, "Signed in as", e.username.as_str());
                    row(ui, "Certificate", egui::RichText::new(tls::pretty(&e.fingerprint)).monospace().small());
                }
                ui.label("Notes");
                ui.add(egui::TextEdit::multiline(&mut draft.notes).desired_rows(2).char_limit(500).hint_text("Where the box is, what it is plugged into"));
                ui.end_row();
            });
            }
            if tab == 1 {
            ui.checkbox(&mut draft.reconnect, "Reconnect by itself when the connection drops");
            ui.checkbox(&mut draft.allow_unencrypted_video, "Use unencrypted video on the local network when the box offers it");
            ui.weak("An admin can let the box send the picture unencrypted on the local network to save its processor. Sign-in is always encrypted, and keyboard, mouse and power are not available on such a link. Untick to always use the encrypted connection.");
            }
            if tab == 2 {
            super::look::form(ui, "srv-pic", 6.0, |ui| {
                ui.label("Size");
                egui::ComboBox::from_id_salt("srv-scaling").selected_text(draft.scaling.label()).show_ui(ui, |ui| {
                    for (s, l) in Scaling::ALL {
                        ui.selectable_value(&mut draft.scaling, s, l);
                    }
                });
                ui.end_row();
                super::look::no_name(ui);
                ui.checkbox(&mut draft.smooth, "Smooth the picture when it is resized (off: sharp pixels)");
                ui.end_row();
                super::look::no_name(ui);
                ui.checkbox(&mut draft.start_fullscreen, "Start in full screen");
                ui.end_row();
                super::look::no_name(ui);
                ui.checkbox(&mut draft.show_stats, "Show statistics over the picture");
                ui.end_row();
            });
            }
            if tab == 3 {
            // D134: the box this client shows sends no sound: shown unchecked and
            // unusable, the saved choice is kept for when the box sends sound again.
            let silent = self.box_silent() && self.current.as_ref().is_some_and(|c| c.host_port() == crate::config::normalize_address(&address));
            if silent {
                let mut off = false;
                ui.add_enabled(false, egui::Checkbox::new(&mut off, "Play this server's sound"))
                    .on_disabled_hover_text("The box sends no sound: HDMI sound is off on it, or not connected");
                ui.weak("The box sends no sound right now (Settings → Video & audio on the box, or the HDMI sound wires).");
            } else {
                ui.checkbox(&mut draft.audio, "Play this server's sound");
            }
            let mut own = draft.volume.is_some();
            ui.add_enabled(draft.audio, egui::Checkbox::new(&mut own, "Its own volume (otherwise the app's)"));
            if own {
                let mut pct = (draft.volume.unwrap_or(self.cfg.volume) * 100.0).round();
                super::look::line(ui, |ui| {
                    ui.add_enabled(draft.audio, egui::Slider::new(&mut pct, 0.0..=100.0).suffix(" %"));
                    let mut muted = draft.muted.unwrap_or(false);
                    ui.add_enabled(draft.audio, egui::Checkbox::new(&mut muted, "Muted"));
                    draft.muted = Some(muted);
                });
                draft.volume = Some(pct / 100.0);
            } else {
                draft.volume = None;
                draft.muted = None;
            }
            }
            if tab == 4 {
            ui.checkbox(&mut draft.take_control_on_connect, "Take control as soon as the picture is there (when nobody else has it)");
            super::look::form(ui, "srv-kvm", 6.0, |ui| {
                ui.label("Pointer over the picture");
                egui::ComboBox::from_id_salt("srv-cursor").selected_text(draft.cursor.label()).show_ui(ui, |ui| {
                    for (c, l) in LocalCursor::ALL {
                        ui.selectable_value(&mut draft.cursor, c, l);
                    }
                });
                ui.end_row();
                ui.label("Scroll wheel");
                super::look::line(ui, |ui| {
                    ui.add(egui::Slider::new(&mut draft.scroll_speed, 0.25..=4.0).step_by(0.25).suffix("×"));
                    ui.checkbox(&mut draft.invert_scroll, "Reversed");
                });
                ui.end_row();
                super::look::no_name(ui);
                ui.checkbox(&mut draft.confirm_power, "Ask before a power action or Ctrl+Alt+Del");
                ui.end_row();
            });
            ui.weak("The mouse type (absolute or relative), the keyboard layout and who may take control are set on the box. Change them in its admin page (Settings → Remote control).");
            }
            if tab == 0 && entry.is_some() {
                ui.add_space(8.0);
                super::look::line(ui, |ui| {
                    if ui.button("Forget this server…").clicked() {
                        next = Some(forget_question(&name, &address));
                    }
                    if ui.button("Defaults").on_hover_text("Put every setting on this page back to how it started").clicked() {
                        draft = Profile { notes: std::mem::take(&mut draft.notes), ..Profile::default() };
                    }
                });
            }
        });
        if let Some(d) = next {
            return Outcome::Open(d);
        }
        let out = match buttons(ui, "Save", Some("Cancel")) {
            (true, _) => Outcome::SaveServer { address, name, profile: draft, tunnel: tunnel.clone(), remove_tunnel, shown: opened },
            (_, true) => Outcome::Close,
            _ => Outcome::Keep(Dialog::Server { address, name, draft, error, tab, shown: opened }),
        };
        // Kept while the dialog stays open (or comes back with a reason); dropped otherwise.
        match &out {
            Outcome::SaveServer { .. } if tapkvm_reach::tunnel_host(&tunnel).is_ok() => ui.data_mut(|d| d.remove::<String>(tunnel_id)),
            Outcome::Keep(_) | Outcome::SaveServer { .. } => ui.data_mut(|d| {
                d.insert_temp(tunnel_id, tunnel);
            }),
            _ => ui.data_mut(|d| d.remove::<String>(tunnel_id)),
        }
        match &out {
            Outcome::Keep(_) => ui.data_mut(|d| {
                d.insert_temp(remove_id, remove_tunnel);
            }),
            _ => ui.data_mut(|d| d.remove::<bool>(remove_id)),
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{fixtures, ui_tests};
    use super::*;

    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }

    /// Draw one frame of `size`: each painted text and where it is.
    fn frame(
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
        draw: impl FnMut(&mut egui::Ui),
    ) -> Vec<(String, egui::Rect)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: true,
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, draw);
        out.textures_delta.clear();
        let mut texts = vec![];
        out.shapes.iter().for_each(|c| collect(&c.shape, &mut texts));
        texts
    }

    fn place(texts: &[(String, egui::Rect)], label: &str) -> egui::Rect {
        texts.iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("{label:?} is not painted: {texts:?}")).1
    }

    /// Full screen at login gets the address: a name can hold a space, and can change.
    /// (The answer is read here, because the window would change this computer.)
    #[test]
    fn full_screen_at_login_gets_the_address_of_the_box() {
        ui_tests::lock_settings();
        let mut a = fixtures::listing();
        let size = egui::vec2(1280.0, 760.0);
        let ask = |a: &TapKvmApp, label: &str, default: Option<&str>| {
            let ctx = egui::Context::default();
            let mut got = None;
            let mut at = egui::Pos2::ZERO;
            for i in 0..5 {
                let click = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                let events = match i {
                    3 => vec![egui::Event::PointerMoved(at), click(true)],
                    4 => vec![click(false)],
                    _ => vec![],
                };
                let texts = frame(&ctx, size, events, |ui| {
                    if let Outcome::Kiosk(on, server, _) =
                        a.preferences_ui(ui, a.cfg.app.clone(), String::new(), default.map(str::to_string), Default::default())
                    {
                        got = Some((on, server));
                    }
                });
                at = place(&texts, label).center();
            }
            got.unwrap_or_else(|| panic!("{label} gave no answer"))
        };
        for (label, on) in [("Turn on", true), ("Turn off", false)] {
            let (o, server) = ask(&a, label, Some("Rack DVR"));
            assert_eq!((o, server.as_deref()), (on, Some("10.0.0.5:443")));
            assert!(crate::kiosk::valid_server(&server.unwrap()));
        }
        assert_eq!(ask(&a, "Turn off", None), (false, None), "two boxes and no default");
        a.cfg.servers.truncate(1);
        assert_eq!(ask(&a, "Turn on", None), (true, Some("10.0.0.5:443".into())), "the only box");
        // An address that the launcher refuses: the name, if that one is good.
        a.cfg.servers[0].name = "rack".into();
        a.cfg.servers[0].address = "[fd00::5]:443".into();
        assert_eq!(ask(&a, "Turn on", None), (true, Some("rack".into())), "an IPv6 address");
        a.cfg.servers[0].address = "https://10.0.0.5".into();
        assert_eq!(ask(&a, "Turn on", None), (true, Some("10.0.0.5:443".into())), "typed as a link");
    }

    /// 1.3.0 review: in a low window (150 % text size, a small screen) the title and Close stay in view.
    #[test]
    fn the_long_dialogs_fit_a_low_window() {
        ui_tests::lock_settings();
        for size in [egui::vec2(1280.0, 760.0) / 1.5, egui::vec2(960.0, 540.0), egui::vec2(1280.0, 760.0)] {
            for (d, title) in [(Dialog::Shortcuts, "Keyboard shortcuts"), (Dialog::ConnectionDetails, "Connection details")] {
                let (mut a, _) = fixtures::playing(true);
                a.dialog = Some(d);
                let ctx = egui::Context::default();
                super::super::apply_prefs(&ctx, &Default::default());
                let mut texts = vec![];
                for _ in 0..4 {
                    texts = frame(&ctx, size, vec![], |ui| a.dialogs_ui(ui.ctx()));
                }
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                for label in [title, "Close"] {
                    assert!(screen.contains_rect(place(&texts, label)), "{label} in {size:?}: {:?}", place(&texts, label));
                }
            }
        }
    }

    /// 1.3.0 review: the person compares the whole fingerprint, so all of it is in the window.
    #[test]
    fn both_fingerprints_of_a_changed_certificate_are_in_view() {
        ui_tests::lock_settings();
        for w in [640.0, 960.0, 1280.0] {
            let mut a = fixtures::listing();
            let server = a.cfg.servers[0].clone();
            a.screen =
                super::super::Screen::CertChanged { server: server.into(), presented: "cd".repeat(32), tunnel: false, sign_in: None };
            let ctx = egui::Context::default();
            super::super::apply_prefs(&ctx, &Default::default());
            let mut texts = vec![];
            for _ in 0..3 {
                texts = frame(&ctx, egui::vec2(w, 700.0), vec![], |ui| a.draw(ui));
            }
            let long: Vec<_> = texts.iter().filter(|(t, _)| t.len() == 95 && t.contains(':')).collect();
            assert_eq!(long.len(), 2, "{texts:?}");
            for (t, r) in long {
                assert!(r.left() >= 0.0 && r.right() <= w, "{t} at {r:?} in {w}");
            }
        }
    }

    /// 1.3.0 review: the buttons of the toolbar never cover each other, in control and in full screen.
    #[test]
    fn the_toolbar_fits_a_small_window() {
        ui_tests::lock_settings();
        for w in [960.0, 1024.0, 1280.0] {
            let (mut a, _) = fixtures::playing(true);
            a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
            a.fullscreen = true;
            let ctx = egui::Context::default();
            super::super::apply_prefs(&ctx, &Default::default());
            let mut texts = vec![];
            for _ in 0..3 {
                texts = frame(&ctx, egui::vec2(w, 540.0), vec![], |ui| a.draw(ui));
            }
            let names =
                ["⏴ Servers", "Release control", "Type clipboard", "Ctrl+Alt+Del", "Snapshot", "Record", "🔊", "Exit full screen", "Quit"];
            let at: Vec<_> = names.iter().map(|n| (n, place(&texts, n).expand2(egui::vec2(6.0, 0.0)))).collect();
            for (i, (n, r)) in at.iter().enumerate() {
                assert!(r.left() >= 0.0 && r.right() <= w, "{n} at {r:?} in {w}");
                for (m, q) in &at[i + 1..] {
                    assert!(!r.intersects(*q), "{n} and {m} at {w}: {r:?} {q:?}");
                }
            }
        }
    }

    /// The window as it opens (1280×760) at 150 % text size, and a 1080p screen at 200 %.
    #[test]
    fn preferences_fit_the_window_with_large_text() {
        ui_tests::lock_settings();
        for size in [egui::vec2(1280.0, 760.0) / 1.5, egui::vec2(1920.0, 1010.0) / 2.0, egui::vec2(1280.0, 760.0)] {
            let mut a = fixtures::listing();
            a.dialog = Some(Dialog::preferences(&a.cfg));
            let ctx = egui::Context::default();
            let mut texts = vec![];
            for _ in 0..4 {
                texts = frame(&ctx, size, vec![], |ui| a.dialogs_ui(ui.ctx()));
            }
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for label in ["Preferences", "Save", "Cancel"] {
                let r = place(&texts, label);
                assert!(screen.contains_rect(r), "{label} at {r:?} in {size:?}");
            }
        }
    }

    /// Each painted line of text, from its first letter to its last, and where it is.
    fn lines(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => {
                for r in &t.galley.rows {
                    let (Some(first), Some(last)) = (r.glyphs.first(), r.glyphs.last()) else { continue };
                    let at = r.rect().translate(t.pos.to_vec2());
                    let x = t.pos.x + r.pos.x;
                    out.push((r.text(), egui::Rect::from_x_y_ranges(x + first.pos.x..=x + last.max_x(), at.y_range())));
                }
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| lines(s, out)),
            _ => {}
        }
    }

    /// The questions before a connection, which the screenshots do not have.
    fn first_contact(a: &mut TapKvmApp, sign_in: bool) {
        let info = crate::net::ServerInfo {
            name: "a box with a long name in the server room".into(),
            version: "1.6.2".into(),
            fingerprint: "cd".repeat(32),
            tunnel: None,
        };
        let address = "a-long-name-of-a-box.example.com:8443".to_string();
        a.screen = if sign_in {
            super::super::Screen::Login { address, fingerprint: info.fingerprint.clone(), info }
        } else {
            super::super::Screen::Trust { address, info }
        };
    }

    /// 1.7.0: each screen and each dialog, in small and narrow windows and with large text. No text is cut at
    /// the side of its place, and no two texts of one layer cover each other.
    #[test]
    fn every_screen_fits_small_windows_and_large_text() {
        ui_tests::lock_settings();
        let opens = egui::vec2(1280.0, 760.0);
        let sizes = [opens, opens / 1.5, opens / 2.0, egui::vec2(960.0, 540.0), egui::vec2(480.0, 720.0), egui::vec2(1920.0, 1010.0)];
        let mut bad = vec![];
        let more: [super::super::shots::Scene; 3] = [
            ("trust", || {
                let mut a = fixtures::listing();
                first_contact(&mut a, false);
                a
            }),
            ("sign-in", || {
                let mut a = fixtures::listing();
                first_contact(&mut a, true);
                a
            }),
            ("certificate-changed", || {
                let mut a = fixtures::listing();
                let server = a.cfg.servers[0].clone().into();
                a.screen = super::super::Screen::CertChanged { server, presented: "cd".repeat(32), tunnel: false, sign_in: None };
                a
            }),
        ];
        for (name, scene) in super::super::shots::SCENES.iter().chain(&more) {
            for size in sizes {
                let mut a = scene();
                let ctx = egui::Context::default();
                super::super::apply_prefs(&ctx, &Default::default());
                let mut shapes = vec![];
                for _ in 0..5 {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        focused: true,
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| a.draw(ui));
                    out.textures_delta.clear();
                    shapes = out.shapes;
                }
                let mut seen: Vec<(String, egui::Rect)> = vec![];
                for c in &shapes {
                    let mut texts = vec![];
                    lines(&c.shape, &mut texts);
                    for (t, r) in texts {
                        if t.trim().is_empty() || !c.clip_rect.intersects(r) {
                            continue; // scrolled away
                        }
                        if r.left() < c.clip_rect.left() - 1.0 || r.right() > c.clip_rect.right() + 1.0 {
                            bad.push(format!(
                                "{name} at {size:?}: {t:?} is cut, {:.0}..{:.0} in {:.0}..{:.0}",
                                r.left(),
                                r.right(),
                                c.clip_rect.left(),
                                c.clip_rect.right()
                            ));
                        }
                        let r = r.intersect(c.clip_rect);
                        // A dialog lies over the screen, which it covers on purpose.
                        if a.dialog.is_none() {
                            for (other, q) in &seen {
                                let both = r.intersect(*q);
                                if both.width() > 3.0 && both.height() > 4.0 {
                                    bad.push(format!("{name} at {size:?}: {t:?} and {other:?} cover each other"));
                                }
                            }
                        }
                        seen.push((t, r));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
    }
}
