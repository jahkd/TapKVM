//! The window around the picture (D124): menu bar, toolbar, status bar, the
//! server list, and what each action does.

use super::actions::{Action, keys, keys_for, shortcuts};
use super::dialogs::{Dialog, Pending, forget_question};
use super::{KvmView, Screen, TapKvmApp, look};
use crate::config::{ClientConfig, Profile, Scaling};
use crate::kvm_input::{SPECIAL_KEYS, combo};
use eframe::egui;
use std::time::Instant;
use tapkvm_proto::{AudioState, Control, VideoConfig};

/// What the menus and bars need to know this frame.
#[derive(Clone, Default)]
pub(super) struct View {
    pub on_player: bool,
    pub connected: bool,
    pub connection: String,
    pub kvm: KvmView,
    pub encrypted: Option<bool>,
    pub video: Option<VideoConfig>,
    pub audio: Option<AudioState>,
    pub fps: f32,
    pub mbps: f32,
    pub viewers: u32,
    pub tune: Option<super::TuneView>,
    pub level: Option<u8>,
    pub auto_quality: bool,
}

/// A menu entry with its shortcut beside it; `true` when chosen.
/// Asked before quitting while controlling the source (Preferences: "Ask
/// before closing while controlling a source"), however the quit comes.
pub(super) const QUIT_WHILE_CONTROLLING: (&str, &str, &str) =
    ("Quit while controlling the source?", "Keyboard and mouse control is given back and the connection is closed.", "Quit");

fn item(ui: &mut egui::Ui, enabled: bool, text: &str, a: &Action) -> bool {
    let mut b = egui::Button::new(text);
    if let Some(k) = keys_for(a) {
        b = b.shortcut_text(k);
    }
    let r = ui.add_enabled(enabled, b).clicked();
    if r {
        ui.close();
    }
    r
}

/// A ticked menu entry: a check in a column of its own (empty but as wide
/// when off, so the labels line up), never the blue "selected" fill, which
/// made the text hard to read in the light theme.
fn tick(ui: &mut egui::Ui, on: bool, text: &str, a: &Action) -> bool {
    let size = ui.text_style_height(&egui::TextStyle::Button);
    let check = egui::Atom::paint(egui::vec2(size, size), move |ui, args| {
        if on {
            let r = args.rect.shrink(size * 0.2);
            let pts = vec![
                egui::pos2(r.left(), r.center().y),
                egui::pos2(r.left() + r.width() * 0.4, r.bottom()),
                egui::pos2(r.right(), r.top()),
            ];
            ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.6, args.fallback_text_color)));
        }
    });
    let mut b = egui::Button::new((check, text));
    if let Some(k) = keys_for(a) {
        b = b.shortcut_text(k);
    }
    let r = ui.add(b).clicked();
    if r {
        ui.close();
    }
    r
}

/// The width that all buttons of the toolbar need beside each other.
const ONE_ROW: f32 = 840.0;

/// A text of the status bar: cut with "…" when the room ends, and whole when the mouse is on it.
fn status_text(ui: &mut egui::Ui, text: impl Into<egui::RichText>) -> Option<egui::Response> {
    let text = text.into();
    if ui.available_width() < 40.0 {
        return None;
    }
    let whole = text.text().to_string();
    Some(ui.add(egui::Label::new(text).truncate()).on_hover_text(whole))
}

impl TapKvmApp {
    pub(super) fn view(&self) -> View {
        let s = self.shared.lock().unwrap();
        View {
            on_player: matches!(self.screen, Screen::Player),
            connected: s.connected,
            connection: s.connection.clone(),
            kvm: s.kvm.clone().unwrap_or_default(),
            encrypted: s.conn.encrypted,
            video: s.video.clone(),
            audio: s.audio,
            fps: s.fps,
            mbps: s.mbps,
            viewers: s.viewers,
            tune: s.tune.clone(),
            level: s.level,
            auto_quality: s.auto_quality,
        }
    }

    pub(super) fn profile(&self) -> Profile {
        self.current.as_ref().map(|c| c.profile.clone()).unwrap_or_default()
    }

    /// Change the settings and save them. `f` gets the settings as they are in the file now,
    /// so what another window saved stays. A box that is not in the file any more was
    /// forgotten there: only a sign-in adds a box.
    pub(super) fn change_cfg<R>(&mut self, f: impl Fn(&mut ClientConfig) -> R + Send + Sync + 'static) -> R {
        let (r, saved) = self.cfg.update(f);
        if let Err(e) = saved {
            self.error = Some(format!("could not save the settings: {e:#}"));
        }
        r
    }

    /// Save one server's name and profile, and apply what can change while connected. `shown`:
    /// both as the dialog had them when it opened. Only what the person changed is saved.
    pub(super) fn save_server(&mut self, address: &str, name: &str, profile: Profile, shown: (String, Profile)) {
        let profile = profile.sanitized();
        let hp = crate::config::normalize_address(address);
        let old = self.cfg.servers.iter().find(|s| s.host_port() == hp).map(|s| s.profile.clone()).unwrap_or_default();
        let (at, new, before, wanted) = (hp.clone(), name.trim().to_string(), shown.clone(), profile.clone());
        let refused = self.change_cfg(move |c| {
            let taken = format!("Another server is already called \"{new}\".");
            if !c.servers.iter().any(|s| s.host_port() == at) {
                return Some("This server is not on the list any more. Another window can have forgotten it.".to_string());
            }
            if (new.is_empty() || new != before.0) && !c.rename(&at, &new) {
                return Some(if new.is_empty() { "Give the server a name.".into() } else { taken });
            }
            let s = c.servers.iter_mut().find(|s| s.host_port() == at)?;
            s.profile.take_changes(&before.1, &wanted);
            None
        });
        if refused.is_some() {
            let (address, name) = (address.to_string(), name.to_string());
            self.dialog = Some(Dialog::Server { address, name, draft: profile, error: refused, tab: 0, shown: shown.into() });
            return;
        }
        let now = self.cfg.servers.iter().find(|s| s.host_port() == hp).map(|s| (s.name.clone(), s.profile.clone()));
        let (name, profile) = now.unwrap_or_else(|| (name.trim().to_string(), profile));
        let needs_reconnect = old.audio != profile.audio || old.allow_unencrypted_video != profile.allow_unencrypted_video;
        if let Some(cur) = self.current.as_mut().filter(|c| c.host_port() == hp) {
            cur.name = name;
            cur.profile = profile.clone();
            self.show_stats = profile.show_stats;
            self.apply_profile_audio(&profile);
            self.texture = None; // drawn again with the new smoothing
            self.shown_seq = 0;
            if needs_reconnect {
                self.notify("Saved. Sound on or off and the encryption choice apply the next time you connect (File → Reconnect).".into());
            }
        }
    }

    /// Save a box's internet address as typed (D159); `false` when it is not a host name.
    /// Empty keeps the saved one (it is never shown, so it cannot be edited in
    /// place), unless `remove` (the Remove button) asks to take it away.
    pub(super) fn save_tunnel(&mut self, address: &str, typed: &str, remove: bool) -> bool {
        let Ok(t) = tapkvm_reach::tunnel_host(typed) else { return false };
        if t.is_none() && !remove {
            return true;
        }
        let hp = crate::config::normalize_address(address);
        if let Some(cur) = self.current.as_mut().filter(|c| c.host_port() == hp) {
            cur.tunnel = t.clone();
        }
        if self.cfg.set_tunnel(&hp, t.clone()) {
            self.change_cfg(move |c| c.set_tunnel(&hp, t.clone()));
        }
        true
    }

    /// Open a server's settings.
    pub(super) fn open_server_settings(&mut self, address: &str) {
        let hp = crate::config::normalize_address(address);
        if let Some(s) = self.cfg.servers.iter().find(|s| s.host_port() == hp) {
            let (address, shown) = (s.address.clone(), Box::new((s.name.clone(), s.profile.clone())));
            self.dialog = Some(Dialog::Server { address, name: s.name.clone(), draft: s.profile.clone(), error: None, tab: 0, shown });
        }
    }

    /// Do an action, asking first where the profile says so.
    pub(super) fn perform(&mut self, a: Action, ctx: &egui::Context) {
        let ask = self.profile().confirm_power;
        let controlling = self.shared.lock().unwrap().kvm.as_ref().is_some_and(|k| k.you);
        let question = match &a {
            // Quit from the toolbar, File or Ctrl+Q asks like closing the window (D124, D142).
            Action::Quit if controlling && self.cfg.app.confirm_close => Some(QUIT_WHILE_CONTROLLING),
            Action::Power("press") if ask => Some((
                "Press the power button?",
                "The box presses the source's power button briefly: a running computer usually shuts down or sleeps, one that is off starts.",
                "Press it",
            )),
            // Always asked: it changes the box for everyone and replugs the mouse.
            Action::MouseMode("relative") => Some((
                "Present a relative mouse?",
                "For sources that ignore an absolute pointer (DVRs, some phones, consoles and firmware screens). The source sees the keyboard and mouse unplugged and plugged in again, and you take control again. This window then holds the pointer while you control. It changes the box for everyone.",
                "Change",
            )),
            Action::MouseMode(_) => Some((
                "Present an absolute mouse?",
                "The pointer lands exactly where you point. The source sees the keyboard and mouse unplugged and plugged in again, and you take control again. It changes the box for everyone.",
                "Change",
            )),
            Action::Keys(i) if ask && SPECIAL_KEYS.get(*i).is_some_and(|(n, _)| *n == "Ctrl+Alt+Del") => {
                Some(("Send Ctrl+Alt+Del?", "On a PC at the firmware screen or a Linux console this restarts it at once.", "Send"))
            }
            _ => None,
        };
        match question {
            Some((title, text, ok)) => {
                self.dialog = Some(Dialog::Confirm { title: title.into(), text: text.into(), ok: ok.into(), then: Pending::Do(a) })
            }
            None => self.perform_now(a, ctx),
        }
    }

    /// Do an action without asking.
    pub(super) fn perform_now(&mut self, a: Action, ctx: &egui::Context) {
        match a {
            Action::Disconnect => {
                if matches!(self.screen, Screen::Player) {
                    self.set_fullscreen(false, ctx);
                    self.stop_player();
                    self.screen = Screen::Servers;
                }
            }
            Action::Reconnect => {
                // The saved entry, so a changed profile takes effect.
                if let Some(c) = self.current.clone() {
                    let s = self.cfg.servers.iter().find(|s| s.host_port() == c.host_port()).cloned().unwrap_or(c);
                    self.start_player(s, ctx);
                }
            }
            Action::Quit => {
                self.quit_confirmed = true;
                self.stop_player();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Action::Fullscreen => self.set_fullscreen(!self.fullscreen, ctx),
            Action::LeaveFullscreen => {
                if self.fullscreen {
                    self.set_fullscreen(false, ctx);
                }
            }
            Action::Stats => self.show_stats = !self.show_stats,
            Action::Toolbar => {
                let on = !self.cfg.app.show_toolbar;
                self.change_cfg(move |c| c.app.show_toolbar = on);
            }
            Action::StatusBar => {
                let on = !self.cfg.app.show_status_bar;
                self.change_cfg(move |c| c.app.show_status_bar = on);
            }
            Action::Scale(s) => self.change_profile(move |p| p.scaling = s),
            Action::Decoding(d) => self.change_cfg(move |c| c.app.video_decoding = d),
            Action::Smooth => {
                let on = !self.profile().smooth;
                self.change_profile(move |p| p.smooth = on);
                self.texture = None;
                self.shown_seq = 0;
            }
            Action::Keyframe => self.kvm_send(Control::RequestKeyframe),
            Action::Snapshot => self.snapshot(ctx),
            Action::Record => self.toggle_recording(),
            Action::OpenSnapshots => {
                let dir = self.snapshot_dir();
                let _ = std::fs::create_dir_all(&dir);
                ctx.open_url(egui::OpenUrl::new_tab(format!("file://{}", dir.display())));
            }
            Action::Mute => self.toggle_mute(),
            Action::VolumeUp | Action::VolumeDown => {
                let up = a == Action::VolumeUp;
                self.set_volume(self.audio_ctl.volume() + if up { 0.1 } else { -0.1 });
                if self.audio_ctl.muted() && up {
                    self.audio_ctl.set_muted(false);
                }
                self.notify(format!("Volume {:.0}%", self.audio_ctl.volume() * 100.0));
            }
            Action::TakeControl => {
                // The unencrypted video link carries video only (D62): reconnect
                // encrypted for this session, then take control (D133).
                let plain = self.shared.lock().unwrap().conn.encrypted == Some(false);
                match self.current.clone() {
                    Some(mut s) if plain => {
                        s.profile.allow_unencrypted_video = false;
                        self.notify("Remote control needs the encrypted link: reconnecting encrypted, then taking control".into());
                        self.start_player(s, ctx);
                        self.take_when_secure = true;
                    }
                    _ => self.kvm_send(Control::KvmTake),
                }
            }
            Action::ReleaseControl => self.kvm_send(Control::KvmRelease),
            Action::FreePointer => {
                self.pointer_free = !self.pointer_free;
                for m in self.kvm_in.all_up() {
                    self.kvm_send(m);
                }
                if self.pointer_free {
                    self.notify("The mouse is free for the menus. Click the picture to control the source again.".into());
                }
            }
            Action::TypeClipboard => {
                self.kvm_in.type_next_paste = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            Action::TypeText => self.dialog = Some(Dialog::TypeText { text: String::new() }),
            Action::Keys(i) => {
                if let Some((_, codes)) = SPECIAL_KEYS.get(i) {
                    for m in combo(codes) {
                        self.kvm_send(m);
                    }
                }
            }
            Action::Macro(name) => self.kvm_send(Control::KvmMacro { name }),
            Action::Rehome => self.kvm_send(Control::KvmRehome),
            Action::Power(action) => self.kvm_send(Control::Power { action: action.into() }),
            Action::MouseMode(m) => {
                self.release_pointer(ctx);
                self.kvm_send(Control::Tune { mouse_mode: Some(m.into()), quality: None })
            }
            Action::Quality(l) => {
                self.kvm_send(Control::Tune { mouse_mode: None, quality: Some(l.map_or("auto".into(), |l| l.to_string())) })
            }
            Action::Preferences => {
                self.dialog = Some(Dialog::preferences(&self.cfg));
            }
            Action::ServerSettings => {
                if let Some(c) = self.current.clone() {
                    self.open_server_settings(&c.address);
                }
            }
            Action::ConnectionDetails => self.dialog = Some(Dialog::ConnectionDetails),
            Action::Shortcuts => self.dialog = Some(Dialog::Shortcuts),
            Action::About => self.dialog = Some(Dialog::About),
            Action::AdminPage => self.admin_page_of(None, false, ctx),
            Action::AdminPageRemote => self.admin_page_of(None, true, ctx),
            Action::CheckUpdate => self.start_check(crate::auto_update::Trigger::Asked, ctx),
            Action::InstallUpdate => self.install_update(ctx),
        }
    }

    /// Change the connected server's profile from a menu and save it.
    fn change_profile(&mut self, f: impl Fn(&mut Profile) + Send + Sync + 'static) {
        let Some(cur) = self.current.as_mut() else { return };
        f(&mut cur.profile);
        let hp = cur.host_port();
        self.change_cfg(move |c| {
            if let Some(s) = c.servers.iter_mut().find(|s| s.host_port() == hp) {
                f(&mut s.profile);
            }
        });
    }

    pub(super) fn set_fullscreen(&mut self, on: bool, ctx: &egui::Context) {
        // Leaving full screen gives back control taken in full screen (D133);
        // control taken in the window stays (D142).
        if self.fullscreen && !on && self.kvm_was_you && self.kvm_taken_in_fullscreen {
            self.kvm_send(tapkvm_proto::Control::KvmRelease);
        }
        if !on {
            self.kvm_taken_in_fullscreen = false;
        }
        self.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    /// The client's own keyboard shortcuts. While controlling, only the ones
    /// marked for it; while a text field or dialog has the keyboard, none of
    /// the plain-letter ones.
    pub(super) fn shortcuts_input(&mut self, ctx: &egui::Context, in_control: bool) {
        let typing = self.dialog.is_some() || ctx.egui_wants_keyboard_input();
        let on_player = matches!(self.screen, Screen::Player);
        let mut hit = vec![];
        ctx.input_mut(|i| {
            for s in shortcuts() {
                // Esc leaves full screen even while controlling (D142); in a
                // window it goes to the source.
                let esc_out = self.fullscreen && matches!(s.action, Action::LeaveFullscreen);
                // With an absolute mouse there is no pointer to free: these keys go to the source.
                let nothing_held = matches!(s.action, Action::FreePointer) && !self.grabbed && !self.pointer_free;
                if (in_control && !s.in_control && !esc_out)
                    || nothing_held
                    || (typing && s.mods == egui::Modifiers::NONE)
                    || (self.dialog.is_some() && s.key != egui::Key::Escape)
                {
                    continue;
                }
                if i.consume_key(s.mods, s.key) {
                    hit.push(s.action);
                }
            }
        });
        for a in hit {
            // Away from the picture only the window-level ones make sense.
            if on_player || matches!(a, Action::Quit | Action::Preferences | Action::Shortcuts) {
                self.perform(a, ctx);
            }
        }
    }

    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, v: &View) {
        let mut act = None;
        let p = self.profile();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if item(ui, v.on_player, "Servers (disconnect)", &Action::Disconnect) {
                    act = Some(Action::Disconnect);
                }
                if item(ui, v.on_player, "Reconnect", &Action::Reconnect) {
                    act = Some(Action::Reconnect);
                }
                ui.separator();
                if item(ui, v.on_player, "Server settings…", &Action::ServerSettings) {
                    act = Some(Action::ServerSettings);
                }
                if item(ui, v.on_player, "Connection details…", &Action::ConnectionDetails) {
                    act = Some(Action::ConnectionDetails);
                }
                if item(ui, v.on_player, "Open the admin page of the box", &Action::AdminPage) {
                    act = Some(Action::AdminPage);
                }
                if item(ui, v.on_player, "Admin page over the internet…", &Action::AdminPageRemote) {
                    act = Some(Action::AdminPageRemote);
                }
                ui.separator();
                if item(ui, v.on_player, "Save snapshot", &Action::Snapshot) {
                    act = Some(Action::Snapshot);
                }
                let recording = self.recording_since.is_some();
                if item(ui, v.on_player || recording, if recording { "Stop recording" } else { "Start recording" }, &Action::Record) {
                    act = Some(Action::Record);
                }
                if item(ui, true, "Open snapshots folder", &Action::OpenSnapshots) {
                    act = Some(Action::OpenSnapshots);
                }
                ui.separator();
                if item(ui, true, "Preferences…", &Action::Preferences) {
                    act = Some(Action::Preferences);
                }
                ui.separator();
                if item(ui, true, "Quit", &Action::Quit) {
                    act = Some(Action::Quit);
                }
            });
            ui.menu_button("View", |ui| {
                if tick(ui, self.fullscreen, "Full screen", &Action::Fullscreen) {
                    act = Some(Action::Fullscreen);
                }
                ui.add_enabled_ui(v.on_player, |ui| {
                    ui.menu_button("Picture size", |ui| {
                        for (s, l) in Scaling::ALL {
                            if tick(ui, p.scaling == s, l, &Action::Scale(s)) {
                                act = Some(Action::Scale(s));
                            }
                        }
                    });
                    if tick(ui, p.smooth, "Smooth when resized", &Action::Smooth) {
                        act = Some(Action::Smooth);
                    }
                    if tick(ui, self.show_stats, "Statistics", &Action::Stats) {
                        act = Some(Action::Stats);
                    }
                    if item(ui, v.connected, "Refresh the picture", &Action::Keyframe) {
                        act = Some(Action::Keyframe);
                    }
                    ui.menu_button("Video decoding", |ui| {
                        for (d, l, text) in super::dialogs::decoding_choices(crate::decode::AUTOMATIC_USES_HARDWARE) {
                            let a = Action::Decoding(d);
                            ui.scope(|ui| {
                                if tick(ui, self.cfg.app.video_decoding == d, l, &a) {
                                    act = Some(a);
                                }
                            })
                            .response
                            .on_hover_text(text);
                        }
                        let now = self.shared.lock().unwrap().decoder.as_ref().map(crate::decode::State::in_use);
                        if let Some(now) = now {
                            ui.separator();
                            ui.add(egui::Label::new(egui::RichText::new(now).small()).wrap());
                        }
                    });
                    // What the box sends to everyone: size, rate and bitrate (D125).
                    ui.menu_button("Stream quality", |ui| {
                        let Some(t) = v.tune.as_ref().filter(|t| !t.levels.is_empty()) else {
                            ui.weak(match (v.encrypted, v.level) {
                                (Some(false), _) => "Not on the unencrypted video link (see Server settings)".to_string(),
                                (_, Some(l)) => {
                                    format!("Level {l}, {}", if v.auto_quality { "chosen by the box" } else { "fixed on the box" })
                                }
                                _ => "Chosen by the box".to_string(),
                            });
                            return;
                        };
                        ui.add_enabled_ui(t.may_quality, |ui| {
                            let auto = match t.levels.get(t.level as usize) {
                                Some(l) if t.quality_auto => format!("Automatic (now {})", super::level_words(l)),
                                _ => "Automatic".to_string(),
                            };
                            if tick(ui, t.quality_auto, &auto, &Action::Quality(None)) {
                                act = Some(Action::Quality(None));
                            }
                            ui.separator();
                            for (i, l) in t.levels.iter().enumerate() {
                                let a = Action::Quality(Some(i as u8));
                                if tick(ui, !t.quality_auto && t.level as usize == i, &super::level_words(l), &a) {
                                    act = Some(a);
                                }
                            }
                        });
                        ui.separator();
                        ui.weak(if t.may_quality {
                            "For everyone watching this box. The size of the HDMI signal itself is set on the source."
                        } else {
                            "Your account may not change it (it needs the permission to change settings)."
                        });
                    });
                });
                ui.separator();
                if tick(ui, self.cfg.app.show_toolbar, "Toolbar", &Action::Toolbar) {
                    act = Some(Action::Toolbar);
                }
                if tick(ui, self.cfg.app.show_status_bar, "Status bar", &Action::StatusBar) {
                    act = Some(Action::StatusBar);
                }
            });
            ui.menu_button("Control", |ui| {
                let k = &v.kvm;
                if k.you {
                    if item(ui, true, "Release control", &Action::ReleaseControl) {
                        act = Some(Action::ReleaseControl);
                    }
                } else {
                    let label = match &k.controller {
                        Some(c) => format!("Take over from {c}"),
                        None => "Take control".into(),
                    };
                    if item(ui, v.on_player && k.available, &label, &Action::TakeControl) {
                        act = Some(Action::TakeControl);
                    }
                }
                if !k.you && v.on_player {
                    ui.weak(match (v.encrypted, &k.note, k.available) {
                        (Some(false), ..) => "Not on the unencrypted video link (see Server settings)".to_string(),
                        (_, Some(n), false) => n.clone(),
                        (_, None, false) if k.controller.is_none() => {
                            "Remote control is off on the box, or your account may not use it".into()
                        }
                        _ => "Mouse and keyboard on the picture then go to the source".into(),
                    });
                }
                ui.separator();
                ui.add_enabled_ui(k.you, |ui| {
                    ui.menu_button("Send keys", |ui| {
                        for (i, (name, _)) in SPECIAL_KEYS.iter().enumerate() {
                            if item(ui, true, name, &Action::Keys(i)) {
                                act = Some(Action::Keys(i));
                            }
                        }
                    });
                    if item(ui, true, "Type the clipboard", &Action::TypeClipboard) {
                        act = Some(Action::TypeClipboard);
                    }
                    if item(ui, true, "Type text…", &Action::TypeText) {
                        act = Some(Action::TypeText);
                    }
                    if !k.macros.is_empty() {
                        ui.menu_button("Macros", |ui| {
                            for name in &k.macros {
                                if item(ui, true, name, &Action::Macro(name.clone())) {
                                    act = Some(Action::Macro(name.clone()));
                                }
                            }
                        });
                    }
                    if k.mode == "relative" && item(ui, true, "Reset the pointer position", &Action::Rehome) {
                        act = Some(Action::Rehome);
                    }
                });
                // The mouse the box presents to the source (D125).
                ui.add_enabled_ui(v.on_player && !k.mode.is_empty(), |ui| {
                    ui.menu_button("Mouse type", |ui| {
                        let may = k.you && v.tune.as_ref().is_some_and(|t| t.may_mouse);
                        ui.add_enabled_ui(may, |ui| {
                            for (m, l) in [
                                ("absolute", "Absolute (lands where you point, best for a computer)"),
                                ("relative", "Relative (like a plugged-in mouse, for almost any source)"),
                            ] {
                                if tick(ui, k.mode == m, l, &Action::MouseMode(m)) && k.mode != m {
                                    act = Some(Action::MouseMode(m));
                                }
                            }
                        });
                        ui.separator();
                        ui.weak(match (may, k.you, v.tune.is_some()) {
                            (true, ..) => "Changes the box for everyone. The source sees the mouse unplugged and plugged in again.",
                            (_, false, _) => "Take control first to change it.",
                            (_, _, false) => "This box is older: change it in its admin page (Settings → Remote control).",
                            _ => "Your account may not change it.",
                        });
                    });
                });
                ui.separator();
                ui.add_enabled_ui(v.connected && v.encrypted != Some(false), |ui| {
                    ui.menu_button("Power", |ui| {
                        if item(ui, true, "Wake over the network", &Action::Power("wake")) {
                            act = Some(Action::Power("wake"));
                        }
                        if item(ui, true, "Press the power button…", &Action::Power("press")) {
                            act = Some(Action::Power("press"));
                        }
                        if let Some(m) = self.shared.lock().unwrap().power_msg.clone() {
                            ui.separator();
                            ui.weak(m);
                        }
                    });
                });
            });
            ui.menu_button("Sound", |ui| {
                let silent = matches!(v.audio, Some(AudioState::Unavailable)) || !p.audio;
                if tick(ui, self.audio_ctl.muted(), "Mute", &Action::Mute) {
                    act = Some(Action::Mute);
                }
                if item(ui, true, "Volume up", &Action::VolumeUp) {
                    act = Some(Action::VolumeUp);
                }
                if item(ui, true, "Volume down", &Action::VolumeDown) {
                    act = Some(Action::VolumeDown);
                }
                if v.on_player && silent {
                    ui.separator();
                    ui.weak(if p.audio { "The box has no sound connected" } else { "Sound is off for this server (Server settings)" });
                }
            });
            ui.menu_button("Help", |ui| {
                if item(ui, true, "Keyboard shortcuts", &Action::Shortcuts) {
                    act = Some(Action::Shortcuts);
                }
                let can_check = v.connected || crate::github_update::repo_for(&self.cfg.app).is_some();
                if item(ui, can_check && !self.installing, "Check for a newer version", &Action::CheckUpdate) {
                    act = Some(Action::CheckUpdate);
                }
                if (self.update_offer.is_some() || self.update_ready.is_some())
                    && item(ui, !self.installing, "Install update", &Action::InstallUpdate)
                {
                    act = Some(Action::InstallUpdate);
                }
                ui.separator();
                if item(ui, true, "About TapKVM client", &Action::About) {
                    act = Some(Action::About);
                }
            });
        });
        if let Some(a) = act {
            self.perform(a, ctx);
        }
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, v: &View) {
        let mut act = None;
        // While controlling, the client's shortcuts go to the source; only Esc
        // and Ctrl+Alt+R stay with the client (D142), so the tips name only those.
        let controlling = v.kvm.you;
        let servers_tip = if controlling {
            "Disconnect and go back to the list".to_string()
        } else {
            format!("Disconnect and go back to the list ({})", keys(&Action::Disconnect))
        };
        // A small window or large text: the buttons continue on a second row.
        let wraps = ui.available_width() < ONE_ROW;
        let row = |ui: &mut egui::Ui| {
            if ui.button("⏴ Servers").on_hover_text(servers_tip).clicked() {
                act = Some(Action::Disconnect);
            }
            ui.separator();
            let k = &v.kvm;
            if k.you {
                if ui.button("Release control").on_hover_text(keys(&Action::ReleaseControl)).clicked() {
                    act = Some(Action::ReleaseControl);
                }
                if ui
                    .button("Type clipboard")
                    .on_hover_text("Types the text on this computer's clipboard into the source, key by key. Ctrl+V sends Ctrl+V instead.")
                    .clicked()
                {
                    act = Some(Action::TypeClipboard);
                }
                if ui.button("Ctrl+Alt+Del").clicked() {
                    act = SPECIAL_KEYS.iter().position(|(n, _)| *n == "Ctrl+Alt+Del").map(Action::Keys);
                }
                if let Some(t) = self.shared.lock().unwrap().kvm_typed.clone() {
                    ui.weak(t);
                }
            } else if k.available || k.controller.is_some() {
                let label = match &k.controller {
                    Some(c) => format!("🖱 Take over from {c}"),
                    None => "🖱 Take control".into(),
                };
                if ui
                    .add_enabled(k.available, look::primary(label))
                    .on_hover_text(format!("Use this window as the source's keyboard and mouse ({})", keys(&Action::TakeControl)))
                    .clicked()
                {
                    act = Some(Action::TakeControl);
                }
            }
            if let Some(n) = &k.note {
                // An older box sends a long text: it never pushes the other buttons away.
                let r = ui.scope(|ui| {
                    ui.set_max_width(260.0);
                    ui.add(egui::Label::new(egui::RichText::new(n).weak()).truncate())
                });
                r.inner.on_hover_text(n);
            }
            ui.separator();
            if ui.button("Snapshot").on_hover_text("Save the picture as a PNG (P)").clicked() {
                act = Some(Action::Snapshot);
            }
            let (label, tip) = if self.recording_since.is_some() {
                ("Stop recording", "Stop and save the recording (R)")
            } else {
                ("Record", "Record the picture and the sound into one video file (R)")
            };
            if ui.button(label).on_hover_text(tip).clicked() {
                act = Some(Action::Record);
            }
            let mut end = |ui: &mut egui::Ui| {
                if self.fullscreen {
                    let quit_tip = if controlling { "Quit TapKVM".to_string() } else { format!("Quit TapKVM ({})", keys(&Action::Quit)) };
                    if ui.button("Quit").on_hover_text(quit_tip).clicked() {
                        act = Some(Action::Quit);
                    }
                    let exit_tip = if controlling { "Esc" } else { "Esc, F, or double-click the picture" };
                    if ui.button("Exit full screen").on_hover_text(exit_tip).clicked() {
                        act = Some(Action::LeaveFullscreen);
                    }
                } else if ui.button("Full screen").on_hover_text("F, or double-click the picture").clicked() {
                    act = Some(Action::Fullscreen);
                }
                // A small window, or large text: the slider gives its place to the buttons.
                // The + and − keys and the Sound menu change the volume.
                let slider = !wraps && ui.available_width() > 230.0;
                // D134: no sound from the box: the controls show muted, unusable
                // (the saved volume and mute stay as they are for when it returns).
                if self.box_silent() {
                    let why = "The box sends no sound: HDMI sound is off on it, or not connected";
                    let mut zero = 0u32;
                    if slider {
                        ui.add_enabled(false, egui::Slider::new(&mut zero, 0..=100).suffix("%")).on_disabled_hover_text(why);
                    }
                    ui.add_enabled(false, egui::Button::new("🔇")).on_disabled_hover_text(why);
                } else {
                    let mut pct = (self.audio_ctl.volume() * 100.0).round() as u32;
                    if slider && ui.add(egui::Slider::new(&mut pct, 0..=100).suffix("%")).on_hover_text("Volume (+ / −)").changed() {
                        self.set_volume(pct as f32 / 100.0);
                    }
                    let muted = self.audio_ctl.muted();
                    if ui.button(if muted { "🔇" } else { "🔊" }).on_hover_text(if muted { "Unmute (M)" } else { "Mute (M)" }).clicked()
                    {
                        act = Some(Action::Mute);
                    }
                }
                // Short: a long notice would push the other buttons away. The dialog says it.
                if let Some(n) = self.update_notice.clone()
                    && ui.button(egui::RichText::new("Update…").color(ui.visuals().hyperlink_color)).on_hover_text(n).clicked()
                {
                    self.dialog = Some(Dialog::Update);
                }
            };
            if wraps {
                end(ui);
            } else {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), end);
            }
        };
        if wraps {
            ui.horizontal_wrapped(row);
        } else {
            ui.horizontal(row);
        }
        if let Some(a) = act {
            self.perform(a, ctx);
        }
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, v: &View) {
        look::bar(ui);
        ui.spacing_mut().interact_size.y = 18.0;
        ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
        // The right end first: the rest gets the room that is left, and the last text is cut.
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if v.on_player {
                    ui.label(format!("{} viewer{}", v.viewers, if v.viewers == 1 { "" } else { "s" }));
                    ui.separator();
                    ui.label(if matches!(v.audio, Some(AudioState::Unavailable)) {
                        "no sound from the box".to_string()
                    } else if !self.profile().audio {
                        "sound off".into()
                    } else if self.audio_ctl.muted() {
                        "muted".into()
                    } else {
                        format!("volume {:.0}%", self.audio_ctl.volume() * 100.0)
                    });
                    ui.separator();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                    // The colours of the theme: fixed ones were too pale on a light bar (D268).
                    let colours = super::look::palette(ui);
                    let (dot, words) = if !v.on_player {
                        (colours.on_surface_variant, format!("{} saved server(s)", self.cfg.servers.len()))
                    } else if v.connected {
                        (colours.success, v.connection.clone())
                    } else {
                        (colours.warning, if v.connection.is_empty() { "connecting…".into() } else { v.connection.clone() })
                    };
                    ui.colored_label(dot, "●");
                    // A long reason for a lost connection leaves room for the rest; the picture shows all of it.
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() * if v.on_player { 0.35 } else { 1.0 });
                        ui.add(egui::Label::new(&words).truncate()).on_hover_text(&words);
                    });
                    if let Some(t) = self.recording_since {
                        let s = t.elapsed().as_secs();
                        ui.separator();
                        ui.colored_label(colours.error, format!("● Recording {}:{:02}", s / 60, s % 60));
                    }
                    if v.on_player {
                        ui.separator();
                        let enc = super::encryption_words(v.encrypted);
                        let r = status_text(
                            ui,
                            if v.encrypted == Some(false) {
                                egui::RichText::new(format!("🔓 {enc}")).color(colours.warning)
                            } else {
                                egui::RichText::new(format!("🔒 {enc}"))
                            },
                        );
                        if let Some(r) = r {
                            r.on_hover_text("File → Connection details shows the certificate");
                        }
                        if let Some(vc) = &v.video {
                            ui.separator();
                            status_text(ui, format!("{}×{} @ {} · {:.0} fps · {:.1} Mbit/s", vc.width, vc.height, vc.fps, v.fps, v.mbps));
                        }
                        if v.kvm.available || v.kvm.you || v.kvm.controller.is_some() {
                            ui.separator();
                            let t = match (&v.kvm.controller, v.kvm.you) {
                                (_, true) => format!("In control · {}", super::mouse_words(&v.kvm.mode)),
                                (Some(c), _) => format!("Controlled by {c}"),
                                _ => format!("Control free · {}", super::mouse_words(&v.kvm.mode)),
                            };
                            status_text(ui, t);
                        }
                    }
                });
            });
        });
    }

    /// What the button of an update does now: a version installed starts, a package has a
    /// last step (D170).
    pub(super) fn update_button(&self) -> &'static str {
        match &self.update_ready {
            Some(crate::update::Outcome::Restart { .. }) => "Restart now",
            Some(crate::update::Outcome::Package { .. }) => "Last step",
            _ => "Install",
        }
    }

    /// The box restarts soon, after system updates (D198). The card is between the bars and the
    /// picture: it covers nothing, and the window works as before.
    pub(super) fn restart_card(&mut self, ui: &mut egui::Ui) {
        use tapkvm_reach::restart::Postpone;
        let now = Instant::now();
        let Some((words, reason, postpone)) =
            self.shared.lock().unwrap().restart.as_ref().map(|r| (r.words(now), r.reason().to_string(), r.postpone(now)))
        else {
            return;
        };
        let p = look::palette(ui);
        let frame = egui::Frame::new().fill(p.accent_container).inner_margin(egui::Margin::symmetric(12, 6));
        let asked = egui::Panel::top("restart").frame(frame).show(ui, |ui| {
            ui.visuals_mut().override_text_color = Some(p.on_accent_container);
            // In a narrow window the reason and the button go to the next row.
            ui.horizontal_wrapped(|ui| {
                ui.strong(words);
                if !reason.is_empty() {
                    ui.label(reason);
                }
                postpone != Postpone::No && ui.add_enabled(postpone == Postpone::Offer, egui::Button::new("Postpone")).clicked()
            })
            .inner
        });
        let mut s = self.shared.lock().unwrap();
        let send = asked.inner && s.restart.as_mut().is_some_and(|r| r.ask(now));
        drop(s);
        if send {
            self.kvm_send(Control::PostponeRestart);
        }
    }

    /// The update as a card at the top of the list, after its dialog was closed with Later.
    fn update_card(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        // The dialog says it now.
        if matches!(self.dialog, Some(Dialog::Update)) {
            return None;
        }
        let n = self.update_notice.clone()?;
        let mut act = None;
        look::card(ui, |ui| {
            // As high as one row of buttons; without this the row takes the whole page.
            let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("×").on_hover_text("Dismiss").clicked() {
                    self.update_notice = None;
                }
                if ui.add(look::primary(self.update_button())).clicked() {
                    act = Some(Action::InstallUpdate);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(super::dialogs::update_words(&n).1).wrap());
                });
            });
        });
        act
    }

    /// The first screen: saved servers, servers found on the network, add by address.
    pub(super) fn servers_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            look::page(ui, look::PAGE, |ui| {
                ui.add_space(12.0);
                let told = self.update_notice.is_some();
                if let Some(a) = self.update_card(ui) {
                    self.perform(a, ctx);
                }
                if told {
                    ui.add_space(10.0);
                }
                look::title(ui, "Your servers");
                let servers = self.cfg.servers.clone();
                if servers.is_empty() {
                    ui.weak("None yet. A TapKVM box on this network appears below. If you use a VPN, add the box by its address.");
                }
                for s in servers {
                    let is_default = self.cfg.default.as_deref() == Some(s.name.as_str());
                    look::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            look::tile(ui, "🖥");
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(&s.name).strong().size(16.0));
                                    if is_default {
                                        ui.weak("★ default");
                                    }
                                });
                                ui.weak(format!("{} · signed in as {}", s.address, s.username));
                                if !s.profile.notes.is_empty() {
                                    ui.weak(&s.profile.notes);
                                }
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.menu_button("⋯", |ui| {
                                    if ui.add_enabled(!is_default, egui::Button::new("Make it the default")).clicked() {
                                        let hp = s.host_port();
                                        self.change_cfg(move |c| {
                                            if let Some(s) = c.servers.iter().find(|x| x.host_port() == hp) {
                                                c.default = Some(s.name.clone());
                                            }
                                        });
                                        ui.close();
                                    }
                                    if ui
                                        .button("Sign in again…")
                                        .on_hover_text("With another account, or after the device was removed on the box")
                                        .clicked()
                                    {
                                        self.probe(s.address.clone(), ctx);
                                        ui.close();
                                    }
                                    ui.separator();
                                    if ui.button("Open the admin page").on_hover_text("In your browser, through this program").clicked() {
                                        self.admin_page_of(Some(s.clone()), false, ctx);
                                        ui.close();
                                    }
                                    if ui.button("Admin page over the internet…").clicked() {
                                        self.admin_page_of(Some(s.clone()), true, ctx);
                                        ui.close();
                                    }
                                    ui.separator();
                                    if ui.button("Forget…").clicked() {
                                        self.dialog = Some(forget_question(&s.name, &s.address));
                                        ui.close();
                                    }
                                });
                                if ui.button("Settings…").clicked() {
                                    self.open_server_settings(&s.address);
                                }
                                if ui.add(look::primary("Connect")).clicked() {
                                    self.start_player(s.clone(), ctx);
                                }
                            });
                        });
                    });
                }
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    look::title(ui, "On this network");
                    if ui.small_button("Search again").clicked() {
                        self.discover(ctx);
                    }
                    if self.busy {
                        ui.spinner();
                    }
                });
                let found = crate::discover::unsaved(
                    &self.discovered,
                    self.cfg.servers.iter().map(|s| crate::discover::Known { address: &s.address, fingerprint: &s.fingerprint }),
                );
                if found.is_empty() {
                    ui.weak(if self.discovered.is_empty() {
                        "No box announced itself here (normal over a VPN: add it by address)."
                    } else {
                        "Every box found here is already in your list."
                    });
                }
                for f in found {
                    look::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(format!("{}  ·  {}", f.name, f.address));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add_enabled(!self.busy, egui::Button::new("Add…")).clicked() {
                                    self.probe(f.address.clone(), ctx);
                                }
                            });
                        });
                    });
                }
                ui.add_space(16.0);
                look::title(ui, "Add by address");
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.address)
                            .hint_text("tapkvm.local, 192.168.1.20, host:port or a pairing link")
                            .desired_width(320.0),
                    );
                    let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.add_enabled(!self.busy && !self.address.trim().is_empty(), egui::Button::new("Add…")).clicked() || go)
                        && !self.address.trim().is_empty()
                        && !self.busy
                    {
                        self.add_by_address(self.address.clone(), ctx);
                    }
                });
                ui.add_space(12.0);
            })
        });
    }
}
