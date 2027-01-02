//! The window used with the pointer and keyboard, without a screen (D124):
//! every menu, the toolbar, the status bar, the screens before the picture,
//! the picture's overlays, and every dialog's buttons. A frame is drawn, the
//! text to click is found where egui painted it, and the click is sent.

use super::actions::Action;
use super::dialogs::{Dialog, Pending};
use super::*;
use crate::config::{Profile, Scaling, Theme};

/// What one frame painted and asked for.
struct Painted {
    /// Each piece of text and where it is.
    texts: Vec<(String, egui::Rect)>,
    /// The window commands and platform output, as text.
    asked: String,
    /// Filled rectangles (colour and place), e.g. a selected row's fill.
    fills: Vec<(egui::Color32, egui::Rect)>,
    /// Lines and paths painted (a check mark), by their bounds.
    marks: Vec<egui::Rect>,
    /// Where the picture of the box is.
    pictures: Vec<egui::Rect>,
    inks: Vec<(String, egui::Color32, egui::Color32)>,
}

impl Painted {
    fn all(&self) -> String {
        self.texts.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join("\n")
    }
    fn has(&self, t: &str) -> bool {
        self.texts.iter().any(|(s, _)| s.contains(t))
    }
}

#[derive(Default)]
struct Shapes {
    texts: Vec<(String, egui::Rect)>,
    fills: Vec<(egui::Color32, egui::Rect)>,
    marks: Vec<egui::Rect>,
    pictures: Vec<egui::Rect>,
    /// Each text with its colour, and the colour behind it.
    inks: Vec<(String, egui::Color32, egui::Color32)>,
}

impl Shapes {
    /// What is painted at `at` so far.
    fn behind(&self, at: egui::Pos2) -> egui::Color32 {
        self.fills.iter().filter(|(c, r)| c.a() > 0 && r.contains(at)).fold(egui::Color32::BLACK, |b, (c, _)| b.blend(*c))
    }
}

/// The contrast of two colours, as WCAG counts it: 1 to 21.
fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let light = |c: egui::Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

fn collect(shape: &egui::Shape, out: &mut Shapes) {
    match shape {
        egui::Shape::Text(t) => {
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            let back = out.behind(rect.center());
            for s in &t.galley.job.sections {
                let c = if s.format.color == egui::Color32::PLACEHOLDER { t.fallback_color } else { s.format.color };
                let c = t.override_text_color.unwrap_or(c);
                // A faded text belongs to something that is off.
                if c.a() == 255 && t.opacity_factor == 1.0 {
                    let back = if s.format.background.a() > 0 { back.blend(s.format.background) } else { back };
                    out.inks.push((t.galley.text().to_string(), c, back));
                }
            }
            out.texts.push((t.galley.text().to_string(), rect));
        }
        egui::Shape::Rect(r) => out.fills.push((r.fill, r.rect)),
        egui::Shape::LineSegment { points, .. } => out.marks.push(egui::Rect::from_two_pos(points[0], points[1])),
        egui::Shape::Path(p) => out.marks.push(egui::Rect::from_points(&p.points)),
        egui::Shape::Mesh(m) => out.pictures.push(m.calc_bounds()),
        egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
        _ => {}
    }
}

/// The window, its egui context and where the pointer is.
struct Win {
    ctx: egui::Context,
    t: f64,
    close: bool,
    /// What every frame asked for so far.
    log: String,
    size: egui::Vec2,
}

impl Win {
    fn new() -> Self {
        Win { ctx: egui::Context::default(), t: 0.0, close: false, log: String::new(), size: egui::vec2(1280.0, 760.0) }
    }

    /// With the app's own colours in `theme` (as the window gets them).
    fn with_theme(theme: Theme) -> Self {
        let w = Self::new();
        super::apply_prefs(&w.ctx, &crate::config::AppPrefs { theme, ui_scale: 1.0, ..Default::default() });
        w
    }

    fn frame(&mut self, a: &mut TapKvmApp, events: Vec<egui::Event>) -> Painted {
        self.t += 1.0 / 60.0;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            focused: true,
            time: Some(self.t),
            events,
            // As graphics chips have it. The default of egui is too small for a 4K picture.
            max_texture_side: Some(8192),
            ..Default::default()
        };
        if std::mem::take(&mut self.close) {
            input
                .viewports
                .insert(egui::ViewportId::ROOT, egui::ViewportInfo { events: vec![egui::ViewportEvent::Close], ..Default::default() });
        }
        a.hold_input(&mut input); // as eframe does (gui_sys.rs)
        let mut out = self.ctx.run_ui(input, |ui| a.draw(ui));
        let mut sh = Shapes::default();
        out.shapes.iter().for_each(|c| collect(&c.shape, &mut sh));
        let Shapes { texts, fills, marks, pictures, inks } = sh;
        let asked = format!(
            "{:?} {:?} {:?}",
            out.platform_output.cursor_icon,
            out.viewport_output.values().flat_map(|v| v.commands.clone()).collect::<Vec<_>>(),
            out.platform_output.commands
        );
        out.textures_delta.clear();
        self.log += &asked;
        Painted { texts, asked, fills, marks, pictures, inks }
    }

    fn frames(&mut self, a: &mut TapKvmApp, n: usize) -> Painted {
        for _ in 1..n {
            self.frame(a, vec![]);
        }
        self.frame(a, vec![])
    }

    fn press(&mut self, a: &mut TapKvmApp, at: egui::Pos2) -> Painted {
        let b =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(a, vec![egui::Event::PointerMoved(at), b(true)]);
        let mut asked = self.frame(a, vec![b(false)]).asked;
        let p = self.frame(a, vec![]);
        asked += &p.asked;
        Painted { asked, ..p }
    }

    /// Rest the pointer on the text `label` for a second: its tooltip shows.
    #[track_caller]
    fn hover(&mut self, a: &mut TapKvmApp, label: &str) -> Painted {
        let p = self.frames(a, 2);
        let r = p.texts.iter().filter(|(t, _)| t == label).map(|(_, r)| *r).next_back();
        let r = r.unwrap_or_else(|| panic!("{label:?} is not on screen:\n{}", p.all()));
        self.frame(a, vec![egui::Event::PointerMoved(r.center())]);
        self.frames(a, 60)
    }

    /// Click the last painted text that is exactly `label` (popups are painted last).
    #[track_caller]
    fn click(&mut self, a: &mut TapKvmApp, label: &str) -> Painted {
        self.click_nth(a, label, usize::MAX)
    }

    /// Click the `n`-th painted text that is `label` (`usize::MAX`: the last).
    #[track_caller]
    fn click_nth(&mut self, a: &mut TapKvmApp, label: &str, n: usize) -> Painted {
        let p = self.frames(a, 2);
        let found: Vec<egui::Rect> = p.texts.iter().filter(|(t, _)| t == label).map(|(_, r)| *r).collect();
        let r = if n == usize::MAX { found.last() } else { found.get(n) };
        let r = *r.unwrap_or_else(|| panic!("{label:?} is not on screen:\n{}", p.all()));
        self.press(a, r.center())
    }

    /// Open a menu of the menu bar, then click `path` in it (sub-menus too).
    #[track_caller]
    fn menu(&mut self, a: &mut TapKvmApp, menu: &str, path: &[&str]) -> Painted {
        let mut p = self.click_nth(a, menu, 0);
        for item in path {
            p = self.click(a, item);
        }
        p
    }

    /// Open a menu and return what it shows, then close it again.
    #[track_caller]
    fn peek(&mut self, a: &mut TapKvmApp, menu: &str, path: &[&str]) -> Painted {
        let p = self.menu(a, menu, path);
        let p2 = self.frame(a, vec![]);
        self.frame(
            a,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        self.frame(
            a,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        self.press(a, egui::pos2(640.0, 500.0));
        Painted {
            texts: [p.texts, p2.texts].concat(),
            asked: p.asked + &p2.asked,
            fills: [p.fills, p2.fills].concat(),
            marks: [p.marks, p2.marks].concat(),
            pictures: [p.pictures, p2.pictures].concat(),
            inks: vec![],
        }
    }

    fn key(&mut self, a: &mut TapKvmApp, key: egui::Key, modifiers: egui::Modifiers) -> Painted {
        let k = |pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
        self.frame(a, vec![k(true)]);
        self.frame(a, vec![k(false)])
    }

    fn type_text(&mut self, a: &mut TapKvmApp, text: &str) -> Painted {
        self.frame(a, vec![egui::Event::Text(text.into())])
    }
}

fn sent(rx: &mut mpsc::UnboundedReceiver<Control>) -> Vec<Control> {
    let mut v = vec![];
    while let Ok(c) = rx.try_recv() {
        v.push(c);
    }
    v
}

fn listing() -> TapKvmApp {
    super::ui_tests::lock_settings();
    let a = fixtures::listing();
    a.cfg.save().unwrap();
    a
}

fn playing(encrypted: bool) -> (TapKvmApp, mpsc::UnboundedReceiver<Control>) {
    super::ui_tests::lock_settings();
    let (mut a, rx) = fixtures::playing(encrypted);
    a.cfg.save().unwrap();
    // Snapshots of these tests never go to the user's Pictures folder.
    a.cfg.app.snapshot_dir = crate::fake_server::tmp("gui-snapshots").display().to_string();
    a.cfg.app.check_updates = false;
    (a, rx)
}

fn kvm(a: &TapKvmApp, f: impl FnOnce(&mut KvmView)) {
    f(a.shared.lock().unwrap().kvm.as_mut().unwrap());
}

#[test]
fn the_menus_away_from_the_picture() {
    let mut a = listing();
    let mut w = Win::new();
    let p = w.peek(&mut a, "File", &[]);
    for e in [
        "Servers (disconnect)",
        "Reconnect",
        "Server settings…",
        "Save snapshot",
        "Open snapshots folder",
        "Preferences…",
        "Quit",
        &super::actions::here("Ctrl+Q"),
    ] {
        assert!(p.has(e), "{e:?} missing:\n{}", p.all());
    }
    w.menu(&mut a, "File", &["Preferences…"]);
    assert!(matches!(a.dialog, Some(Dialog::Preferences { .. })));
    a.dialog = None;
    let p = w.menu(&mut a, "File", &["Open snapshots folder"]);
    assert!(p.asked.contains("OpenUrl") && p.asked.contains("file://"), "{}", p.asked);
    w.menu(&mut a, "View", &["Full screen"]);
    assert!(a.fullscreen);
    a.fullscreen = false;
    w.menu(&mut a, "View", &["Toolbar"]);
    assert!(!a.cfg.app.show_toolbar);
    w.menu(&mut a, "View", &["Status bar"]);
    assert!(!a.cfg.app.show_status_bar);
    assert!(!ClientConfig::load().unwrap().app.show_status_bar, "saved");
    w.menu(&mut a, "Help", &["Keyboard shortcuts"]);
    assert!(matches!(a.dialog, Some(Dialog::Shortcuts)));
    a.dialog = None;
    w.menu(&mut a, "Help", &["About TapKVM client"]);
    assert!(matches!(a.dialog, Some(Dialog::About)));
    a.dialog = None;
    w.menu(&mut a, "Sound", &["Mute"]);
    assert!(a.audio_ctl.muted());
    w.menu(&mut a, "Sound", &["Volume down"]);
    w.menu(&mut a, "Sound", &["Volume up"]);
    assert!(!a.audio_ctl.muted() && a.audio_ctl.volume() > 0.99);
    let p = w.peek(&mut a, "Control", &[]);
    assert!(p.has("Take control") && !p.has("then go to the source"), "{}", p.all());
    let p = w.menu(&mut a, "File", &["Quit"]);
    assert!(a.quit_confirmed && p.asked.contains("Close"), "{}", p.asked);
}

#[test]
fn the_file_and_view_menus_on_the_picture() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    w.menu(&mut a, "File", &["Server settings…"]);
    assert!(matches!(&a.dialog, Some(Dialog::Server { name, .. }) if name == "Rack DVR"));
    a.dialog = None;
    w.menu(&mut a, "File", &["Connection details…"]);
    assert!(matches!(a.dialog, Some(Dialog::ConnectionDetails)));
    a.dialog = None;
    w.menu(&mut a, "File", &["Save snapshot"]);
    w.menu(&mut a, "View", &["Picture size", "Fit to window"]);
    assert_eq!(a.profile().scaling, Scaling::Fit);
    w.menu(&mut a, "View", &["Smooth when resized"]);
    assert!(!a.profile().smooth);
    w.menu(&mut a, "View", &["Statistics"]);
    assert!(a.show_stats);
    sent(&mut rx);
    w.menu(&mut a, "View", &["Refresh the picture"]);
    assert_eq!(sent(&mut rx), vec![Control::RequestKeyframe]);
    w.menu(&mut a, "View", &["Stream quality", "1280×720 at 60 fps, 6 Mbit/s"]);
    w.menu(&mut a, "View", &["Stream quality", "Automatic (now 1280×720 at 60 fps, 4 Mbit/s)"]);
    assert_eq!(
        sent(&mut rx),
        vec![
            Control::Tune { mouse_mode: None, quality: Some("0".into()) },
            Control::Tune { mouse_mode: None, quality: Some("auto".into()) }
        ]
    );
    let p = w.peek(&mut a, "View", &["Stream quality"]);
    assert!(p.has("For everyone watching this box"), "{}", p.all());
    // What the menu says when the box can't be asked.
    a.shared.lock().unwrap().tune.as_mut().unwrap().may_quality = false;
    assert!(w.peek(&mut a, "View", &["Stream quality"]).has("Your account may not change it"));
    a.shared.lock().unwrap().tune = None;
    assert!(w.peek(&mut a, "View", &["Stream quality"]).has("Level 1, chosen by the box"));
    a.shared.lock().unwrap().auto_quality = false;
    assert!(w.peek(&mut a, "View", &["Stream quality"]).has("Level 1, fixed on the box"));
    a.shared.lock().unwrap().level = None;
    assert!(w.peek(&mut a, "View", &["Stream quality"]).has("Chosen by the box"));
    a.shared.lock().unwrap().conn.encrypted = Some(false);
    assert!(w.peek(&mut a, "View", &["Stream quality"]).has("Not on the unencrypted video link"));
    // Reconnect uses the saved entry; then Servers (disconnect).
    w.menu(&mut a, "File", &["Reconnect"]);
    assert!(matches!(a.screen, Screen::Player) && a.out.is_some());
    w.menu(&mut a, "File", &["Servers (disconnect)"]);
    assert!(matches!(a.screen, Screen::Servers) && a.current.is_none());
}

#[test]
fn the_control_menu_while_watching_and_while_controlling() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    let p = w.peek(&mut a, "Control", &[]);
    assert!(p.has("Mouse and keyboard on the picture then go to the source"), "{}", p.all());
    sent(&mut rx);
    w.menu(&mut a, "Control", &["Take control"]);
    assert_eq!(sent(&mut rx), vec![Control::KvmTake]);
    kvm(&a, |k| k.controller = Some("alice".into()));
    assert!(w.peek(&mut a, "Control", &[]).has("Take over from alice"));
    kvm(&a, |k| {
        k.available = false;
        k.note = Some("USB cable not connected".into());
    });
    assert!(w.peek(&mut a, "Control", &[]).has("USB cable not connected"));
    kvm(&a, |k| {
        k.note = None;
        k.controller = None;
    });
    assert!(w.peek(&mut a, "Control", &[]).has("Remote control is off on the box"));
    a.shared.lock().unwrap().conn.encrypted = Some(false);
    assert!(w.peek(&mut a, "Control", &[]).has("Not on the unencrypted video link"));
    a.shared.lock().unwrap().conn.encrypted = Some(true);
    // In control.
    kvm(&a, |k| {
        k.available = true;
        k.you = true;
    });
    a.current.as_mut().unwrap().profile.confirm_power = false;
    w.frames(&mut a, 2);
    sent(&mut rx);
    w.menu(&mut a, "Control", &["Send keys", "Alt+Tab"]);
    assert_eq!(sent(&mut rx).len(), 4, "two keys down and up");
    w.menu(&mut a, "Control", &["Macros", "Login"]);
    assert_eq!(sent(&mut rx), vec![Control::KvmMacro { name: "Login".into() }]);
    let p = w.menu(&mut a, "Control", &["Type the clipboard"]);
    assert!(a.kvm_in.type_next_paste && p.asked.contains("RequestPaste"), "{}", p.asked);
    w.menu(&mut a, "Control", &["Type text…"]);
    assert!(matches!(a.dialog, Some(Dialog::TypeText { .. })));
    a.dialog = None;
    w.menu(&mut a, "Control", &["Power", "Wake over the network"]);
    w.menu(&mut a, "Control", &["Power", "Press the power button…"]);
    assert_eq!(sent(&mut rx), vec![Control::Power { action: "wake".into() }, Control::Power { action: "press".into() }]);
    a.shared.lock().unwrap().power_msg = Some("Power: no GPIO line".into());
    assert!(w.peek(&mut a, "Control", &["Power"]).has("Power: no GPIO line"));
    // The mouse type: only with the permission, and asked first.
    assert!(w.peek(&mut a, "Control", &["Mouse type"]).has("Your account may not change it"));
    a.shared.lock().unwrap().tune.as_mut().unwrap().may_mouse = true;
    w.menu(&mut a, "Control", &["Mouse type", "Relative (like a plugged-in mouse, for almost any source)"]);
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { then: Pending::Do(Action::MouseMode("relative")), .. })));
    a.dialog = None;
    kvm(&a, |k| k.mode = "relative".into());
    w.frames(&mut a, 2);
    sent(&mut rx);
    a.perform(Action::FreePointer, &w.ctx.clone()); // the window holds the pointer: free it for the menus
    w.frames(&mut a, 2);
    w.menu(&mut a, "Control", &["Reset the pointer position"]);
    assert_eq!(sent(&mut rx), vec![Control::KvmRehome], "and no click went to the source");
    a.shared.lock().unwrap().tune = None;
    assert!(w.peek(&mut a, "Control", &["Mouse type"]).has("This box is older"));
    if a.grabbed {
        // A menu closed with a click on the picture: the window holds the pointer again.
        a.perform(Action::FreePointer, &w.ctx.clone());
        w.frames(&mut a, 2);
    }
    w.menu(&mut a, "Control", &["Release control"]);
    assert!(sent(&mut rx).contains(&Control::KvmRelease));
    kvm(&a, |k| k.you = false);
    w.frames(&mut a, 2);
    assert!(w.peek(&mut a, "Control", &["Mouse type"]).has("Take control first to change it."));
}

#[test]
fn the_sound_and_help_menus_on_the_picture() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.shared.lock().unwrap().audio = Some(AudioState::Unavailable);
    assert!(w.peek(&mut a, "Sound", &[]).has("The box has no sound connected"));
    a.shared.lock().unwrap().audio = Some(AudioState::Active);
    a.current.as_mut().unwrap().profile.audio = false;
    assert!(w.peek(&mut a, "Sound", &[]).has("Sound is off for this server (Server settings)"));
    w.menu(&mut a, "Help", &["Check for a newer version"]);
    // Under load the answer can be there already.
    let shown = matches!(&a.dialog, Some(Dialog::Message { .. }));
    assert!(a.update_asked || shown, "the answer of the check is shown");
}

#[test]
fn the_toolbar_and_status_bar() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    sent(&mut rx);
    w.click(&mut a, "🖱 Take control");
    assert_eq!(sent(&mut rx), vec![Control::KvmTake]);
    kvm(&a, |k| {
        k.available = false;
        k.controller = Some("bob".into());
        k.note = Some("bob has it".into());
    });
    let p = w.frames(&mut a, 2);
    assert!(p.has("🖱 Take over from bob") && p.has("bob has it") && p.has("Controlled by bob"), "{}", p.all());
    kvm(&a, |k| {
        k.you = true;
        k.note = None;
    });
    a.shared.lock().unwrap().kvm_typed = Some("Typed 5 characters".into());
    let p = w.frames(&mut a, 2);
    assert!(p.has("Typed 5 characters"), "{}", p.all());
    w.click(&mut a, "Type clipboard");
    assert!(a.kvm_in.type_next_paste);
    w.click(&mut a, "Ctrl+Alt+Del");
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { title, .. }) if title == "Send Ctrl+Alt+Del?"));
    a.dialog = None;
    w.click(&mut a, "Release control");
    assert!(sent(&mut rx).contains(&Control::KvmRelease));
    w.click(&mut a, "🔊");
    assert!(a.audio_ctl.muted());
    let p = w.frames(&mut a, 2);
    assert!(p.has("muted"), "{}", p.all());
    w.click(&mut a, "🔇");
    assert!(!a.audio_ctl.muted());
    a.update_notice = Some("Update 9.9.9 available".into());
    // A long text never pushes the buttons of the bar away: one short button opens the dialog.
    let p = w.frames(&mut a, 2);
    assert!(!p.has("Update 9.9.9 available"), "{}", p.all());
    w.click(&mut a, "Update…");
    assert!(w.frames(&mut a, 2).has("Update 9.9.9 available"));
    a.dialog = None;
    a.update_notice = None;
    // The box sends no sound: the controls show it and can't be used.
    a.shared.lock().unwrap().audio = Some(AudioState::Disabled);
    w.click(&mut a, "🔇");
    assert!(!a.audio_ctl.muted(), "disabled");
    a.shared.lock().unwrap().audio = Some(AudioState::Unavailable);
    assert!(w.frames(&mut a, 2).has("no sound from the box"));
    a.shared.lock().unwrap().audio = Some(AudioState::Active);
    a.current.as_mut().unwrap().profile.audio = false;
    assert!(w.frames(&mut a, 2).has("sound off"));
    {
        let mut s = a.shared.lock().unwrap();
        s.viewers = 1;
        s.connected = false;
        s.connection = String::new();
    }
    let p = w.frames(&mut a, 2);
    assert!(p.has("1 viewer") && !p.has("1 viewers") && p.has("connecting…"), "{}", p.all());
    w.click(&mut a, "Snapshot");
    w.click(&mut a, "Full screen");
    assert!(a.fullscreen);
    a.set_fullscreen(false, &w.ctx);
    w.click(&mut a, "⏴ Servers");
    assert!(matches!(a.screen, Screen::Servers));
}

/// A box that takes the connection and never answers: a probe or a sign-in stays busy
/// for as long as the test looks. A closed port refuses at once, and under load the
/// refusal can come before the test reads `a.busy`. Drop the listener to end the wait.
fn silent_box() -> (std::net::TcpListener, String) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = l.local_addr().unwrap().to_string();
    (l, address)
}

#[test]
fn the_server_list_buttons() {
    let (_box, silent) = silent_box();
    let mut a = listing();
    let mut w = Win::new();
    // "⋯" of the second server (not the default).
    w.click_nth(&mut a, "⋯", 1);
    w.click(&mut a, "Make it the default");
    assert_eq!(a.cfg.default.as_deref(), Some("Lab PC"));
    w.click_nth(&mut a, "⋯", 1);
    w.click(&mut a, "Forget…");
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { then: Pending::Forget(addr), .. }) if addr == "lab.local:8443"));
    w.click(&mut a, "Cancel");
    assert!(a.dialog.is_none() && a.cfg.servers.len() == 2);
    w.click_nth(&mut a, "Settings…", 0);
    assert!(matches!(&a.dialog, Some(Dialog::Server { .. })));
    w.click(&mut a, "Cancel");
    assert!(a.dialog.is_none());
    w.click(&mut a, "Search again");
    // Boxes found on the network that are not saved yet.
    a.discovered = vec![
        crate::discover::Found {
            name: "Rack DVR".into(),
            address: "10.0.0.5:443".into(),
            fingerprint: String::new(),
            ..Default::default()
        },
        crate::discover::Found { name: "New box".into(), address: silent.clone(), fingerprint: String::new(), ..Default::default() },
    ];
    let p = w.frames(&mut a, 2);
    assert!(p.has(&format!("New box  ·  {silent}")) && !p.has("Rack DVR  ·"), "{}", p.all());
    w.click_nth(&mut a, "Add…", 0);
    assert!(a.busy, "probing the found box");
    a.busy = false;
    a.discovered.truncate(1);
    assert!(w.frames(&mut a, 2).has("Every box found here is already in your list."));
    // Add by address: typed, then Enter.
    let field = w.frames(&mut a, 2).texts.iter().find(|(t, _)| t.starts_with("tapkvm.local, 192.168")).map(|(_, r)| r.center()).unwrap();
    w.press(&mut a, field);
    w.type_text(&mut a, &silent);
    assert_eq!(a.address, silent);
    w.key(&mut a, egui::Key::Enter, Default::default());
    assert!(a.busy, "probing the typed address");
    let p = w.frames(&mut a, 1);
    assert!(p.texts.iter().any(|(t, _)| t == "Add…"), "{}", p.all());
    a.busy = false;
    a.error = Some("cannot reach server: refused".into());
    let p = w.frames(&mut a, 2);
    assert!(p.has("Cannot reach the box") && p.has("Refused"), "{}", p.all());
    w.click(&mut a, "OK");
    assert!(a.error.is_none() && a.dialog.is_none());
    let address = std::mem::replace(&mut a.cfg.servers[0].address, silent);
    w.click_nth(&mut a, "⋯", 0);
    w.click(&mut a, "Sign in again…");
    assert!(a.busy);
    a.cfg.servers[0].address = address;
    a.busy = false;
    w.click_nth(&mut a, "Connect", 0);
    assert!(matches!(a.screen, Screen::Player));
}

#[test]
fn forgetting_from_the_list_removes_the_server() {
    let mut a = listing();
    let mut w = Win::new();
    w.click_nth(&mut a, "⋯", 1);
    w.click(&mut a, "Forget…");
    w.click(&mut a, "Forget");
    assert_eq!(a.cfg.servers.len(), 1);
    assert_eq!(ClientConfig::load().unwrap().servers.len(), 1, "saved");
}

fn info() -> net::ServerInfo {
    net::ServerInfo { name: "New box".into(), version: "1.0.14".into(), fingerprint: "cd".repeat(32), tunnel: None }
}

#[test]
fn the_certificate_and_sign_in_screens() {
    let mut a = listing();
    let mut w = Win::new();
    a.screen = Screen::Trust { address: "127.0.0.1:9".into(), info: info() };
    let p = w.frames(&mut a, 2);
    assert!(p.has("Self-signed certificate") && p.has("Server \"New box\" (v1.0.14) at 127.0.0.1:9") && p.has("CD:CD:CD"), "{}", p.all());
    w.click(&mut a, "Reject");
    assert!(matches!(a.screen, Screen::Servers));
    let (listener, silent) = silent_box();
    a.screen = Screen::Trust { address: silent.clone(), info: net::ServerInfo { version: String::new(), ..info() } };
    assert!(w.frames(&mut a, 2).has(&format!("Server \"New box\" at {silent}")));
    w.click(&mut a, "Accept");
    assert!(matches!(&a.screen, Screen::Login { fingerprint, .. } if *fingerprint == "cd".repeat(32)));
    let p = w.frames(&mut a, 2);
    assert!(p.has("Sign in to \"New box\"") && p.has("Username") && p.has("Authenticator code"), "{}", p.all());
    w.click(&mut a, "Use a 6-digit pairing code from the admin page");
    assert!(a.use_pairing);
    let p = w.frames(&mut a, 2);
    assert!(p.has("Pairing code") && !p.has("Username"), "{}", p.all());
    w.click(&mut a, "Sign in");
    assert!(a.busy, "signing in");
    w.frames(&mut a, 2); // the spinner
    drop(listener);
    // The box is gone: a dialog says so, and OK goes back to the form.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while a.dialog.is_none() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10));
        w.frames(&mut a, 1);
    }
    assert!(matches!(&a.dialog, Some(Dialog::Message { title, .. }) if title == "Could not sign in") && !a.busy, "the sign-in ended");
    w.click(&mut a, "OK");
    assert!(matches!(a.screen, Screen::Login { .. }));
    w.click(&mut a, "Back");
    assert!(matches!(a.screen, Screen::Servers));
}

#[test]
fn a_changed_certificate_is_accepted_or_rejected_on_screen() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    let pinned = a.current.as_ref().unwrap().fingerprint.clone();
    a.shared.lock().unwrap().cert_change = Some((pinned, "ef".repeat(32), false));
    let p = w.frames(&mut a, 2);
    assert!(matches!(a.screen, Screen::CertChanged { .. }));
    assert!(p.has("The server's certificate has changed") && p.has("EF:EF") && p.has("AB:AB"), "{}", p.all());
    w.click(&mut a, "Reject");
    assert!(matches!(a.screen, Screen::Servers));
    let s = a.cfg.servers[0].clone();
    a.screen = Screen::CertChanged { server: s.into(), presented: "ef".repeat(32), tunnel: false, sign_in: None };
    w.click(&mut a, "Accept new certificate");
    assert!(matches!(a.screen, Screen::Player));
    assert_eq!(a.cfg.servers[0].fingerprint, "ef".repeat(32));
    assert_eq!(ClientConfig::load().unwrap().servers[0].fingerprint, "ef".repeat(32), "saved");
}

#[test]
fn what_the_picture_says_over_itself() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    let over = |a: &mut TapKvmApp, w: &mut Win, f: &dyn Fn(&mut Shared)| {
        f(&mut a.shared.lock().unwrap());
        w.frames(a, 2)
    };
    assert!(over(&mut a, &mut w, &|s| s.input = Some(InputState::Unstable)).has("Buffering…"));
    assert!(over(&mut a, &mut w, &|s| s.input = Some(InputState::Starting)).has("Starting stream…"));
    assert!(over(&mut a, &mut w, &|s| s.input = None).has("Starting stream…"));
    assert!(over(&mut a, &mut w, &|s| s.input = Some(InputState::Lost)).has("No HDMI signal: waiting for the source"));
    assert!(over(&mut a, &mut w, &|s| s.hint = Some("HDCP".into())).has("No picture\n\nHDCP"));
    // A picture with a note from the box (flat black, D95): a band over it.
    let p = over(&mut a, &mut w, &|s| {
        s.input = Some(InputState::Locked);
        s.hint = Some("The picture is all black".into());
    });
    assert!(p.has("The picture is all black") && !p.has("No picture"), "{}", p.all());
    let p = over(&mut a, &mut w, &|s| {
        s.connected = false;
        s.connection = "connection lost (timeout); retrying in 2 s".into();
    });
    assert!(p.has("connection lost (timeout); retrying in 2 s"));
    assert!(over(&mut a, &mut w, &|s| s.connection.clear()).has("connecting…"));
    // Without the status bar, the sound state is said over the picture.
    a.cfg.app.show_status_bar = false;
    let p = over(&mut a, &mut w, &|s| {
        s.connected = true;
        s.audio = Some(AudioState::Unavailable);
    });
    assert!(p.has("No audio"), "{}", p.all());
    // Statistics, with and without A/V sync.
    a.show_stats = true;
    let p = over(&mut a, &mut w, &|s| s.audio_stats.offset_ms = Some(12));
    assert!(p.has("+12 ms (audio early)"), "{}", p.all());
    assert!(over(&mut a, &mut w, &|s| s.audio_stats.offset_ms = Some(-30)).has("-30 ms (audio late)"));
    assert!(over(&mut a, &mut w, &|s| s.audio_stats.offset_ms = None).has("not syncing"));
    a.audio_ctl.set_muted(true);
    assert!(w.frames(&mut a, 2).has("muted"));
    // A passing note, gone when its time is up.
    a.notify("Snapshot saved".into());
    assert!(w.frames(&mut a, 2).has("Snapshot saved"));
    a.toast = Some(("old".into(), Instant::now() - Duration::from_millis(1)));
    assert!(!w.frames(&mut a, 2).has("old"));
    // Sharp pixels: the picture is uploaded again without smoothing.
    a.current.as_mut().unwrap().profile.smooth = false;
    a.texture = None;
    w.frames(&mut a, 2);
    assert!(a.texture.is_some());
    a.shared.lock().unwrap().frame.as_mut().unwrap().seq = 2;
    w.frames(&mut a, 1);
    assert_eq!(a.shown_seq, 2, "a new frame replaces the picture");
}

#[test]
fn the_picture_is_double_clicked_hovered_and_left_after_a_fatal_error() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    let mid = egui::pos2(640.0, 450.0);
    w.press(&mut a, mid);
    w.press(&mut a, mid);
    assert!(a.fullscreen, "double-click: fullscreen");
    a.set_fullscreen(false, &w.ctx);
    // In control, the pointer over the picture is the profile's.
    kvm(&a, |k| k.you = true);
    for cursor in [crate::config::LocalCursor::Arrow, crate::config::LocalCursor::Hidden, crate::config::LocalCursor::Crosshair] {
        a.current.as_mut().unwrap().profile.cursor = cursor;
        w.frame(&mut a, vec![egui::Event::PointerMoved(mid)]);
    }
    kvm(&a, |k| k.you = false);
    a.shared.lock().unwrap().fatal = Some("disconnected by server: removed".into());
    w.frames(&mut a, 2);
    w.press(&mut a, mid);
    assert!(matches!(a.screen, Screen::Servers));
    // The reason stays in a dialog until it is read.
    let p = w.frames(&mut a, 2);
    assert!(p.has("Not connected") && p.has("Disconnected by server: removed"), "{}", p.all());
}

#[test]
fn closing_the_window_while_in_control_asks_first() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    kvm(&a, |k| k.you = true);
    w.close = true;
    let p = w.frame(&mut a, vec![]);
    assert!(p.asked.contains("CancelClose"), "{}", p.asked);
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { title, .. }) if title == "Quit while controlling the source?"));
    w.click(&mut a, "Quit");
    assert!(a.quit_confirmed && a.current.is_none());
    // Not in control: the window just closes, and the stream with it.
    let (mut a, _rx) = playing(true);
    w.close = true;
    w.frame(&mut a, vec![]);
    assert!(a.dialog.is_none() && a.current.is_none());
}

/// D142: Quit from the toolbar or the File menu while controlling asks the
/// same question as closing the window; not controlling, or with the
/// preference off, it quits at once (Ctrl+Q too).
#[test]
fn quitting_while_in_control_asks_first_from_every_quit() {
    let asked = |a: &TapKvmApp| matches!(&a.dialog, Some(Dialog::Confirm { title, .. }) if title == "Quit while controlling the source?");
    // The toolbar's Quit (full screen), cancelled: still connected.
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.set_fullscreen(true, &w.ctx.clone());
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    w.click(&mut a, "Quit");
    assert!(asked(&a) && !a.quit_confirmed && a.current.is_some(), "the toolbar's Quit asks");
    w.click(&mut a, "Cancel");
    assert!(a.dialog.is_none() && !a.quit_confirmed && a.current.is_some(), "cancelled: nothing closed");
    // File → Quit, confirmed: quits.
    a.set_fullscreen(false, &w.ctx.clone());
    w.menu(&mut a, "File", &["Quit"]);
    assert!(asked(&a) && !a.quit_confirmed, "File → Quit asks");
    let p = w.click(&mut a, "Quit");
    assert!(a.quit_confirmed && a.current.is_none() && p.asked.contains("Close"), "confirmed: quits");

    // Not controlling: Ctrl+Q quits at once.
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    w.frames(&mut a, 2);
    w.key(&mut a, egui::Key::Q, egui::Modifiers::COMMAND);
    assert!(a.dialog.is_none() && a.quit_confirmed, "not controlling: no question");
    // The preference off: no question while controlling either.
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.cfg.app.confirm_close = false;
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    w.menu(&mut a, "File", &["Quit"]);
    assert!(a.dialog.is_none() && a.quit_confirmed, "asked only when the preference says so");
}

#[test]
fn keyboard_shortcuts_on_and_off_the_picture() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    w.key(&mut a, egui::Key::F, egui::Modifiers::NONE);
    assert!(a.fullscreen);
    w.key(&mut a, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!a.fullscreen);
    w.key(&mut a, egui::Key::S, egui::Modifiers::NONE);
    assert!(a.show_stats);
    w.key(&mut a, egui::Key::F1, egui::Modifiers::NONE);
    assert!(matches!(a.dialog, Some(Dialog::Shortcuts)));
    w.key(&mut a, egui::Key::M, egui::Modifiers::NONE);
    assert!(!a.audio_ctl.muted(), "a dialog has the keyboard");
    w.key(&mut a, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(a.dialog.is_none(), "Escape closes the dialog");
    // In control only Ctrl+Alt+R is the client's.
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    w.key(&mut a, egui::Key::S, egui::Modifiers::NONE);
    assert!(a.show_stats, "S went to the source");
    sent(&mut rx);
    w.key(&mut a, egui::Key::R, egui::Modifiers { ctrl: true, alt: true, command: true, ..Default::default() });
    assert!(sent(&mut rx).contains(&Control::KvmRelease));
    // Away from the picture only the window's own.
    let mut a = listing();
    w.key(&mut a, egui::Key::F, egui::Modifiers::NONE);
    assert!(!a.fullscreen);
    w.key(&mut a, egui::Key::Comma, egui::Modifiers::COMMAND);
    assert!(matches!(a.dialog, Some(Dialog::Preferences { .. })));
}

#[test]
fn the_simple_dialogs_close_with_their_buttons() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    for (d, button) in [
        (Dialog::About, "Close"),
        (Dialog::Shortcuts, "Close"),
        (Dialog::ConnectionDetails, "Close"),
        (Dialog::Message { title: "Hi".into(), text: "there".into() }, "OK"),
        (Dialog::Confirm { title: "Sure?".into(), text: String::new(), ok: "Yes".into(), then: Pending::Do(Action::Stats) }, "Cancel"),
    ] {
        a.dialog = Some(d);
        w.click(&mut a, button);
        assert!(a.dialog.is_none(), "{button}");
    }
    a.dialog = Some(Dialog::Confirm { title: "Sure?".into(), text: String::new(), ok: "Yes".into(), then: Pending::Do(Action::Stats) });
    w.click(&mut a, "Yes");
    assert!(a.show_stats, "confirmed: done");
    // Text to type: sent when there is some.
    a.dialog = Some(Dialog::TypeText { text: String::new() });
    w.click(&mut a, "Type it");
    assert!(a.dialog.is_some(), "nothing to type yet");
    w.click(&mut a, "Cancel");
    assert!(a.dialog.is_none());
    a.dialog = Some(Dialog::TypeText { text: "ls -l".into() });
    sent(&mut rx);
    w.click(&mut a, "Type it");
    assert_eq!(sent(&mut rx), vec![Control::KvmText { text: "ls -l".into() }]);
    // A click beside a dialog closes it.
    a.dialog = Some(Dialog::About);
    w.frames(&mut a, 2);
    w.press(&mut a, egui::pos2(5.0, 700.0));
    assert!(a.dialog.is_none());
}

#[test]
fn connection_details_in_every_state() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.dialog = Some(Dialog::ConnectionDetails);
    let p = w.click(&mut a, "Copy");
    assert!(p.asked.contains("CopyText(\"AB:AB"), "{}", p.asked);
    kvm(&a, |k| k.you = true);
    assert!(w.frames(&mut a, 2).has("this window"));
    kvm(&a, |k| {
        k.you = false;
        k.controller = Some("bob".into());
    });
    assert!(w.frames(&mut a, 2).has("held by bob"));
    kvm(&a, |k| {
        k.controller = None;
        k.available = false;
    });
    assert!(w.frames(&mut a, 2).has("not available"));
    kvm(&a, |k| k.note = Some("USB cable not connected".into()));
    assert!(w.frames(&mut a, 2).has("USB cable not connected"));
    {
        let mut s = a.shared.lock().unwrap();
        s.tune = None;
        s.auto_quality = false;
        s.connected = false;
        s.connection = "reconnecting (attempt 2)…".into();
        s.conn.role.clear();
        s.conn.version.clear();
    }
    let p = w.frames(&mut a, 2);
    assert!(p.has("level 1, fixed") && p.has("reconnecting (attempt 2)…"), "{}", p.all());
    a.current = None;
    assert!(w.frames(&mut a, 2).has("Not connected."));
    w.click(&mut a, "Close");
    assert!(a.dialog.is_none());
}

#[test]
fn preferences_are_changed_and_saved() {
    let mut a = listing();
    let mut w = Win::new();
    a.cfg.app.snapshot_dir = "/tmp/somewhere".into();
    a.perform_now(Action::Preferences, &w.ctx.clone());
    w.click(&mut a, "Dark");
    w.click(&mut a, "Default");
    w.click(&mut a, "Rack DVR"); // the default server's box
    w.click(&mut a, "none");
    let Some(Dialog::Preferences { draft, default, .. }) = &a.dialog else { panic!("still open") };
    assert_eq!((draft.theme, draft.snapshot_dir.as_str(), default.clone()), (Theme::Dark, "", None));
    w.click(&mut a, "Save");
    assert!(a.dialog.is_none());
    assert_eq!((a.cfg.app.theme, a.cfg.default.clone()), (Theme::Dark, None));
    let saved = ClientConfig::load().unwrap();
    assert_eq!(saved.app.theme, Theme::Dark);
    assert_eq!(w.ctx.options(|o| o.theme_preference), egui::ThemePreference::Dark, "applied at once");
    a.perform_now(Action::Preferences, &w.ctx.clone());
    w.click(&mut a, "Light");
    w.click(&mut a, "Cancel");
    assert_eq!(a.cfg.app.theme, Theme::Dark, "cancelled: unchanged");
}

/// Video decoding starts at once, also while a stream runs, and stays in the settings file.
#[test]
fn video_decoding_is_changed_while_a_stream_runs() {
    use crate::config::VideoDecoding;
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    use crate::decode::{AUTOMATIC_USES_HARDWARE, Want};
    let automatic = Want::of(VideoDecoding::Automatic, AUTOMATIC_USES_HARDWARE);
    w.frames(&mut a, 1);
    assert_eq!(a.decoding.get(), automatic, "Automatic at first");
    a.perform_now(Action::Preferences, &w.ctx.clone());
    // It says what decodes now, and why it is not the choice.
    a.shared.lock().unwrap().connected = true;
    a.shared.lock().unwrap().decoder =
        Some(crate::decode::State { label: "OpenH264 (software)".into(), why: Some("no picture came".into()), ..Default::default() });
    let shown = w.frames(&mut a, 3);
    assert!(shown.has("In use now: OpenH264 (software). The graphics chip is not used: no picture came"), "{}", shown.all());
    w.click(&mut a, "Software");
    w.click(&mut a, "Save");
    w.frames(&mut a, 1);
    assert!(a.decoding.get() == Want::Software && a.current.is_some(), "the stream goes on");
    assert_eq!(ClientConfig::load().unwrap().app.video_decoding, VideoDecoding::Software);
    for (name, setting, want) in [("Hardware", VideoDecoding::Hardware, Want::Hardware), ("Automatic", VideoDecoding::Automatic, automatic)]
    {
        a.perform_now(Action::Preferences, &w.ctx.clone());
        w.click(&mut a, name);
        w.click(&mut a, "Save");
        w.frames(&mut a, 1);
        assert_eq!((a.decoding.get(), ClientConfig::load().unwrap().app.video_decoding), (want, setting));
    }
}

/// The box moves a viewer to a smaller stream and back. The same place in the window stays the
/// same place on the source. A movement is in pixels of the picture that shows, and the box
/// makes pixels of the main stream of it (`Control::KvmMove`): together it stays as long.
#[test]
fn the_mouse_stays_right_when_the_picture_changes_its_size() {
    use crate::config::Scaling;
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    a.current.as_mut().unwrap().profile.scaling = Scaling::Fit;
    a.shared.lock().unwrap().tune.as_mut().unwrap().levels[0] =
        tapkvm_proto::QualityLevel { width: 1920, height: 1080, fps: 60, bitrate_kbps: 12000 };
    kvm(&a, |k| k.you = true);
    let mut seq = 1;
    let mut size = |a: &mut TapKvmApp, w: &mut Win, (pw, ph): (usize, usize)| {
        seq += 1;
        a.shared.lock().unwrap().frame = Some(Frame { w: pw, h: ph, rgba: vec![255; pw * ph * 4], seq });
        w.frames(a, 2);
    };
    let at = egui::pos2(400.0, 300.0);
    let mut places = vec![];
    for s in [(1920, 1080), (1280, 720), (1920, 1080), (640, 360), (1920, 1080)] {
        size(&mut a, &mut w, s);
        sent(&mut rx);
        w.press(&mut a, at);
        let down = sent(&mut rx).into_iter().find_map(|m| match m {
            Control::KvmPointer { x, y, buttons: 1, .. } => Some((x, y)),
            _ => None,
        });
        places.push(down.expect("a click"));
    }
    assert!(places.iter().all(|p| (p.0 - places[0].0).abs() < 0.001 && (p.1 - places[0].1).abs() < 0.001), "{places:?}");
    kvm(&a, |k| k.mode = "relative".into());
    let mut ways = vec![];
    // The best quality level can be that of the source before this one: it must not count.
    for (s, best) in [((1920, 1080), 1920), ((1280, 720), 1920), ((1280, 720), 1280), ((1920, 1080), 1920), ((640, 360), 1920)] {
        a.shared.lock().unwrap().tune.as_mut().unwrap().levels[0].width = best;
        size(&mut a, &mut w, s);
        sent(&mut rx);
        w.frame(&mut a, vec![egui::Event::PointerMoved(at), egui::Event::MouseMoved(egui::vec2(40.0, 0.0))]);
        w.frames(&mut a, 2);
        let dx: i32 = sent(&mut rx).iter().map(|m| if let Control::KvmMove { dx, .. } = m { i32::from(*dx) } else { 0 }).sum();
        // The step of the box: main stream / picture of the viewer.
        ways.push((dx, f64::from(dx) * 1920.0 / s.0 as f64));
    }
    assert!(
        ways[1].0.abs_diff(ways[2].0) <= 1,
        "the same picture, the same movement, the rest of a pixel goes into the next one: {ways:?}"
    );
    assert!(ways[1].0 < ways[0].0 && ways[4].0 < ways[1].0, "pixels of the picture that shows: {ways:?}");
    // One pixel of the smallest picture is three of the main stream.
    assert!(ways[0].0 > 40 && ways.iter().all(|x| (x.1 - ways[0].1).abs() <= 3.0), "{ways:?}");
}

/// The mouse of this window and the calculation of the box together: a hand that moves the
/// same way moves the pointer the same way in the main and in the light stream, also in many
/// small steps and when the stream changes in the middle.
#[test]
fn the_window_and_the_box_move_the_pointer_as_far_in_both_streams() {
    use crate::config::Scaling;
    use tapkvm_proto::mouse::MainPixels;
    for (main, light) in
        [((1920, 1080), (1280, 720)), ((2560, 1440), (1280, 720)), ((1920, 1200), (1152, 720)), ((3840, 2160), (1280, 720))]
    {
        let (mut a, mut rx) = playing(true);
        let mut w = Win::new();
        a.current.as_mut().unwrap().profile.scaling = Scaling::Fit;
        kvm(&a, |k| (k.you, k.mode) = (true, "relative".into()));
        let mut seq = 1;
        // Where the pointer of the source is after `steps`, each with the stream at that time.
        let mut hand = |steps: &[((usize, usize), egui::Vec2)]| {
            let (mut boxed, mut at) = (MainPixels::default(), (0i32, 0i32));
            let mut shows = (0, 0);
            for (stream, step) in steps {
                if shows != *stream {
                    (shows, seq) = (*stream, seq + 1);
                    let (pw, ph) = shows;
                    a.shared.lock().unwrap().frame = Some(Frame { w: pw, h: ph, rgba: vec![255; pw * ph * 4], seq });
                    w.frames(&mut a, 2);
                    sent(&mut rx);
                }
                w.frame(&mut a, vec![egui::Event::PointerMoved(egui::pos2(400.0, 300.0)), egui::Event::MouseMoved(*step)]);
                for m in sent(&mut rx) {
                    if let Control::KvmMove { dx, dy, .. } = m {
                        let seen = Some((shows.0 as u32, shows.1 as u32));
                        let (x, y) = boxed.of((main.0 as f64, main.1 as f64), seen, dx, dy);
                        at = (at.0 + i32::from(x), at.1 + i32::from(y));
                    }
                }
            }
            at
        };
        // One pixel of the picture is up to three of the main stream, and the rest of a movement waits.
        let near = |a: (i32, i32), b: (i32, i32)| a.0.abs_diff(b.0) <= 4 && a.1.abs_diff(b.1) <= 4;
        for steps in [vec![egui::vec2(120.0, -60.0)], vec![egui::vec2(0.7, -0.3); 200], vec![egui::vec2(-3.0, 5.0); 40]] {
            let on = |s: (usize, usize)| steps.iter().map(|v| (s, *v)).collect::<Vec<_>>();
            let want = hand(&on(main));
            assert!(want.0.abs() > 100 && want.1.abs() > 50, "{want:?}");
            let got = hand(&on(light));
            assert!(near(got, want), "{main:?} {light:?}: {got:?}, not {want:?}");
            let half = steps.len() / 2;
            let mixed: Vec<_> = steps.iter().enumerate().map(|(i, v)| (if i < half { main } else { light }, *v)).collect();
            let got = hand(&mixed);
            assert!(near(got, want), "a change in the middle, {main:?}: {got:?}, not {want:?}");
        }
    }
}

/// The statistics name the size of the picture that shows: a box can send a smaller stream.
#[test]
fn the_statistics_name_the_size_of_the_picture() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.show_stats = true;
    assert!(w.frames(&mut a, 2).has("picture  1280×720"));
    a.shared.lock().unwrap().frame = Some(Frame { w: 640, h: 360, rgba: vec![255; 640 * 360 * 4], seq: 2 });
    let p = w.frames(&mut a, 2);
    assert!(p.has("picture  640×360") && !p.has("picture  1280×720"), "{}", p.all());
}

/// The statistics name the decoder and say why it is software. A fault is said once.
#[test]
fn the_decoder_is_in_the_statistics_and_a_fault_is_said_once() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.show_stats = true;
    let state =
        |label: &str, why: Option<&str>| Some(crate::decode::State { label: label.into(), why: why.map(Into::into), ..Default::default() });
    let p = {
        a.shared.lock().unwrap().decoder = state("Vulkan Video (Card)", None);
        w.frames(&mut a, 2)
    };
    assert!(p.has("decoder  Vulkan Video (Card)") && !p.has("no hardware decoding"), "{}", p.all());
    let p = {
        let mut s = a.shared.lock().unwrap();
        s.decoder = state("OpenH264 (software)", Some("no picture for 1 second"));
        s.hardware_failed = true;
        drop(s);
        w.frames(&mut a, 2)
    };
    assert!(p.has("decoder  OpenH264 (software)") && p.has("no hardware decoding: no picture for 1 second"), "{}", p.all());
    assert!(p.has("The hardware video decoder failed."), "{}", p.all());
    a.toast = None;
    assert!(!w.frames(&mut a, 2).has("The hardware video decoder failed."), "once");
}

#[test]
fn a_servers_settings_dialog_page_by_page() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    let address = a.cfg.servers[0].address.clone();
    a.open_server_settings(&address);
    for (tab, shows) in [
        ("Connection", "Reconnect by itself"),
        ("Picture", "Start in full screen"),
        ("Sound", "Its own volume (otherwise the app's)"),
        ("Keyboard and mouse", "Scroll wheel"),
        ("Server", "Forget this server…"),
    ] {
        let p = w.click(&mut a, tab);
        assert!(p.has(shows), "{tab}: {}", p.all());
    }
    a.dialog = Some(Dialog::Server {
        address: address.clone(),
        name: "Rack DVR".into(),
        draft: Profile { notes: "keep me".into(), smooth: false, ..Default::default() },
        error: None,
        tab: 0,
        shown: Default::default(),
    });
    w.click(&mut a, "Defaults");
    assert!(matches!(&a.dialog, Some(Dialog::Server { draft, .. }) if draft.smooth && draft.notes == "keep me"), "the notes stay");
    w.click(&mut a, "Sound");
    w.click(&mut a, "Its own volume (otherwise the app's)");
    assert!(matches!(&a.dialog, Some(Dialog::Server { draft, .. }) if draft.volume.is_some()));
    w.click(&mut a, "Muted");
    assert!(matches!(&a.dialog, Some(Dialog::Server { draft, .. }) if draft.muted == Some(true)));
    w.click(&mut a, "Picture");
    w.click(&mut a, "Stretch to window");
    w.click(&mut a, "Fit to window");
    assert!(matches!(&a.dialog, Some(Dialog::Server { draft, .. }) if draft.scaling == Scaling::Fit));
    w.click(&mut a, "Keyboard and mouse");
    w.click(&mut a, "Small cross");
    w.click(&mut a, "Arrow");
    // The consent is for this box only, and it works at once (D263).
    let p = w.click(&mut a, "Diagnostics");
    for part in ["last 10 connections of this device", "the box deletes them"] {
        assert!(p.has(part), "{}", p.all());
    }
    assert!(!a.shared.lock().unwrap().share_details);
    w.click(&mut a, "Share diagnostics with this box");
    w.click(&mut a, "Save");
    assert!(a.dialog.is_none());
    w.frames(&mut a, 2);
    assert!(a.shared.lock().unwrap().share_details);
    assert_eq!(a.cfg.servers.iter().filter(|s| s.profile.share_details).count(), 1, "no other box");
    let p = a.profile();
    assert_eq!((p.scaling, p.cursor, p.muted), (Scaling::Fit, crate::config::LocalCursor::Arrow, Some(true)));
    // The box sends no sound: its sound page says so.
    a.shared.lock().unwrap().audio = Some(AudioState::Disabled);
    a.open_server_settings(&address);
    let p = w.click(&mut a, "Sound");
    assert!(p.has("The box sends no sound right now"), "{}", p.all());
    // Forgetting the server being watched disconnects first.
    w.click(&mut a, "Server");
    w.click(&mut a, "Forget this server…");
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { .. })));
    w.click(&mut a, "Forget");
    assert!(matches!(a.screen, Screen::Servers) && a.current.is_none());
    assert!(a.cfg.servers.iter().all(|s| s.address != address));
}

/// The debug-build screenshot run (`TAPKVM_UI_SHOTS`), with the screenshots
/// answered as the real window would.
#[test]
fn the_screenshot_run_draws_every_scene_and_saves_each() {
    super::ui_tests::lock_settings();
    let dir = crate::fake_server::tmp("ui-shots");
    let mut shots = super::shots::Shots::new(dir.clone());
    let ctx = egui::Context::default();
    let mut closed = false;
    for _ in 0..400 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180.0, 720.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| shots.step(ui));
        out.textures_delta.clear();
        for c in out.viewport_output.into_values().flat_map(|v| v.commands) {
            match c {
                egui::ViewportCommand::Screenshot(cb) => cb.complete(Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::RED))),
                egui::ViewportCommand::Close => closed = true,
                _ => {}
            }
        }
        if closed {
            break;
        }
    }
    assert!(closed, "the window closes when every picture is saved");
    let names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    for want in ["01-servers.png", "03-picture.png", "13-preferences.png", "20-type-text.png"] {
        assert!(names.iter().any(|n| n == want), "{want} missing: {names:?}");
    }
    assert_eq!(names.iter().filter(|n| n.ends_with(".png")).count(), super::shots::SCENES.len());
    let _ = std::fs::remove_dir_all(&dir);
}

/// D237: the hidden pointer stays on the button that took control, which is "Release
/// control" then. A click for the source gave control back, on each click there.
#[test]
fn a_click_with_the_held_mouse_goes_to_the_source_only() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    kvm(&a, |k| k.mode = "relative".into());
    w.click(&mut a, "🖱 Take control");
    kvm(&a, |k| k.you = true);
    let p = w.frames(&mut a, 3);
    assert!(a.grabbed && p.asked.starts_with("None "), "held and hidden: {}", p.asked);
    // Everywhere in the window: the toolbar, the menus and the picture.
    let places: Vec<_> = p.texts.iter().map(|(_, r)| r.center()).collect();
    assert!(places.len() > 8, "{}", p.all());
    for at in places {
        sent(&mut rx);
        w.press(&mut a, at);
        let button = |buttons| Control::KvmMove { dx: 0, dy: 0, buttons, wheel: 0 };
        assert_eq!(sent(&mut rx), vec![button(1), button(0)], "at {at:?}");
        assert!(a.grabbed && a.dialog.is_none());
    }
    // Free the pointer with the keys: the menus and the buttons work, and control stays.
    let m = egui::Modifiers { ctrl: true, alt: true, ..Default::default() };
    let key = egui::Event::Key { key: egui::Key::M, physical_key: Some(egui::Key::M), pressed: true, repeat: false, modifiers: m };
    let p = w.frame(&mut a, vec![key]);
    assert!(!a.grabbed && p.asked.contains("CursorGrab(None)") && p.asked.contains("CursorVisible(true)"), "{}", p.asked);
    assert!(!format!("{:?}", sent(&mut rx)).contains("KeyM"), "the shortcut is not a key for the source");
    w.click(&mut a, "🔊");
    assert!(a.audio_ctl.muted());
    assert!(!sent(&mut rx).iter().any(|c| matches!(c, Control::KvmMove { .. } | Control::KvmRelease)));
    // A click on the picture holds it again, and is not a click for the source.
    let on = w.frames(&mut a, 2).pictures.last().map_or(egui::pos2(640.0, 400.0), |r| r.center());
    w.press(&mut a, on);
    assert!(a.grabbed && !sent(&mut rx).iter().any(|c| matches!(c, Control::KvmMove { .. })));
    // Free, then the button gives control back.
    a.perform(Action::FreePointer, &w.ctx.clone());
    w.frames(&mut a, 2);
    w.click(&mut a, "Release control");
    assert!(sent(&mut rx).contains(&Control::KvmRelease));
}

/// D239: a touchscreen, for example a screen on a wall without a keyboard. egui-winit sends a
/// touch and, for the first finger, the events of a mouse.
#[test]
fn the_fingers_are_the_mouse_and_still_reach_the_buttons_of_the_window() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    let touch = |id, phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None };
    let b = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let tap = |w: &mut Win, a: &mut TapKvmApp, at: egui::Pos2, fingers: u64| {
        let mut down = vec![touch(1, egui::TouchPhase::Start, at), egui::Event::PointerMoved(at), b(at, true)];
        down.extend((2..=fingers).map(|i| touch(i, egui::TouchPhase::Start, at + egui::vec2(40.0, 0.0))));
        w.frame(a, down);
        let mut up: Vec<_> = (2..=fingers).map(|i| touch(i, egui::TouchPhase::End, at + egui::vec2(40.0, 0.0))).collect();
        up.extend([touch(1, egui::TouchPhase::End, at), b(at, false), egui::Event::PointerGone]);
        w.frame(a, up);
        w.frames(a, 40);
    };
    let place = |p: &Painted, t: &str| p.texts.iter().rev().find(|(s, _)| s == t).unwrap().1.center();
    kvm(&a, |k| k.you = true);
    let p = w.frames(&mut a, 2);
    let mid = p.pictures.last().map_or(egui::pos2(640.0, 400.0), |r| r.center());
    sent(&mut rx);
    let buttons = |v: Vec<Control>| -> Vec<u8> {
        v.iter()
            .map(|c| match c {
                Control::KvmPointer { buttons, .. } | Control::KvmMove { buttons, .. } => *buttons,
                c => panic!("{c:?}"),
            })
            .collect()
    };
    tap(&mut w, &mut a, mid, 1);
    assert_eq!(buttons(sent(&mut rx)), [1, 0]);
    tap(&mut w, &mut a, mid, 2);
    assert_eq!(buttons(sent(&mut rx)), [2, 0], "two fingers: the right button only");
    // The relative type: one finger moves the pointer, and a button of the window still works.
    kvm(&a, |k| k.mode = "relative".into());
    w.frames(&mut a, 2);
    assert!(a.grabbed);
    sent(&mut rx);
    let to = mid + egui::vec2(60.0, 0.0);
    w.frame(&mut a, vec![touch(1, egui::TouchPhase::Start, mid), egui::Event::PointerMoved(mid), b(mid, true)]);
    w.frame(&mut a, vec![touch(1, egui::TouchPhase::Move, to), egui::Event::PointerMoved(to)]);
    w.frame(&mut a, vec![touch(1, egui::TouchPhase::End, to), b(to, false), egui::Event::PointerGone]);
    let v = sent(&mut rx);
    assert!(v.iter().any(|c| matches!(c, Control::KvmMove { dx, .. } if *dx > 0)), "{v:?}");
    assert!(buttons(v).iter().all(|b| *b == 0));
    let p = w.frames(&mut a, 40);
    tap(&mut w, &mut a, place(&p, "Release control"), 1);
    assert_eq!(sent(&mut rx), vec![Control::KvmRelease], "and the tap is no click for the source");
}

/// The end of the connection gives the pointer back: its message needs a click.
#[test]
fn a_held_mouse_is_free_when_the_connection_ends() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    kvm(&a, |k| {
        k.mode = "relative".into();
        k.you = true;
    });
    w.frames(&mut a, 2);
    assert!(a.grabbed);
    a.shared.lock().unwrap().fatal = Some("disconnected by server: device removed".into());
    w.frames(&mut a, 2);
    assert!(!a.grabbed);
    w.press(&mut a, egui::pos2(640.0, 400.0));
    assert!(matches!(a.screen, Screen::Servers));
}

#[test]
fn the_full_screen_bar_buttons() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    a.set_fullscreen(true, &w.ctx.clone());
    sent(&mut rx);
    w.click(&mut a, "🖱 Take control"); // the toolbar's, the one bar in full screen (D142)
    assert_eq!(sent(&mut rx), vec![Control::KvmTake]);
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    w.click(&mut a, "Release control");
    assert!(sent(&mut rx).contains(&Control::KvmRelease));
    kvm(&a, |k| k.you = false);
    w.frames(&mut a, 2);
    w.click(&mut a, "Exit full screen");
    assert!(!a.fullscreen);
    a.set_fullscreen(true, &w.ctx.clone());
    let p = w.click(&mut a, "Quit");
    assert!(a.quit_confirmed && p.asked.contains("Close"));
}

/// D133, D142: leaving full screen gives back only control taken in full
/// screen; control taken in the window stays when full screen comes and goes.
#[test]
fn leaving_full_screen_releases_only_control_taken_there() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    // Taken in the window, then full screen and back: still in control.
    w.click(&mut a, "🖱 Take control");
    assert_eq!(sent(&mut rx), vec![Control::KvmTake]);
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    a.perform(Action::Fullscreen, &w.ctx.clone());
    w.frames(&mut a, 2);
    w.click(&mut a, "Exit full screen");
    assert!(!a.fullscreen);
    assert!(!sent(&mut rx).contains(&Control::KvmRelease), "control taken in the window must stay");
    // Released in the window, taken again in full screen: leaving gives it back.
    w.click(&mut a, "Release control");
    assert!(sent(&mut rx).contains(&Control::KvmRelease));
    kvm(&a, |k| k.you = false);
    w.frames(&mut a, 2);
    a.perform(Action::Fullscreen, &w.ctx.clone());
    w.frames(&mut a, 2);
    w.click(&mut a, "🖱 Take control");
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    sent(&mut rx);
    w.click(&mut a, "Exit full screen");
    assert_eq!(sent(&mut rx), vec![Control::KvmRelease], "control taken in full screen goes back");
    // And Esc leaves the same way (D142).
    kvm(&a, |k| k.you = false);
    w.frames(&mut a, 2);
    a.perform(Action::Fullscreen, &w.ctx.clone());
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    sent(&mut rx);
    a.perform(Action::LeaveFullscreen, &w.ctx.clone());
    assert_eq!(sent(&mut rx), vec![Control::KvmRelease]);
}

/// D142: while controlling, the client's own shortcuts go to the source
/// except Esc and Ctrl+Alt+R, so the toolbar's tips don't promise Ctrl+W,
/// Ctrl+Q or F then; watching, they do.
#[test]
fn toolbar_tips_name_only_shortcuts_that_work() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.set_fullscreen(true, &w.ctx.clone());
    let tips =
        |w: &mut Win, a: &mut TapKvmApp| [w.hover(a, "⏴ Servers").all(), w.hover(a, "Quit").all(), w.hover(a, "Exit full screen").all()];
    let [servers, quit, exit] = tips(&mut w, &mut a);
    let (w_keys, q_keys) = (super::actions::here("Ctrl+W"), super::actions::here("Ctrl+Q"));
    assert!(servers.contains(&format!("Disconnect and go back to the list ({w_keys})")), "{servers}");
    assert!(quit.contains(&format!("Quit TapKVM ({q_keys})")), "{quit}");
    assert!(exit.contains("Esc, F, or double-click the picture"), "{exit}");
    kvm(&a, |k| k.you = true);
    let [servers, quit, exit] = tips(&mut w, &mut a);
    assert!(servers.contains("Disconnect and go back to the list") && !servers.contains(&w_keys), "{servers}");
    assert!(quit.contains("Quit TapKVM") && !quit.contains(&q_keys), "{quit}");
    assert!(exit.contains("Esc") && !exit.contains("double-click") && !exit.contains("F,"), "{exit}");
}

#[test]
fn volume_changes_are_saved_a_moment_later_and_server_notes_shown() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    a.set_volume(0.42);
    a.audio_prefs_dirty = Some(Instant::now() - Duration::from_secs(2));
    w.frames(&mut a, 1);
    assert!(a.audio_prefs_dirty.is_none(), "saved once nobody touched it for a second");
    assert!((ClientConfig::load().unwrap().volume - 0.42).abs() < 1e-6);
    let mut a = listing();
    a.cfg.servers[1].profile.notes = "Second floor, rack 3".into();
    a.busy = true;
    let p = w.frames(&mut a, 2);
    assert!(p.has("Second floor, rack 3"), "{}", p.all());
}

/// D142: Esc leaves full screen in every case, controlling the source
/// included (it is not sent there); in a window, while controlling, Esc goes
/// to the source.
#[test]
fn esc_leaves_full_screen_even_while_in_control() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    kvm(&a, |k| k.you = true);
    a.set_fullscreen(true, &w.ctx.clone());
    w.frames(&mut a, 2);
    sent(&mut rx);
    w.key(&mut a, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!a.fullscreen, "Esc left full screen");
    assert!(!sent(&mut rx).iter().any(|c| matches!(c, Control::KvmKey { code, .. } if code == "Escape")), "not sent to the source");
    // In a window, in control: Esc is the source's.
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    sent(&mut rx);
    w.key(&mut a, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(sent(&mut rx).iter().any(|c| matches!(c, Control::KvmKey { code, down: true } if code == "Escape")), "sent to the source");
}

// ------------------------------------------------- menu ticks (item 11)

const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x0b, 0x8b, 0xc4);

/// The accent colour, also while a menu fades in (premultiplied alpha).
fn is_accent(c: egui::Color32) -> bool {
    let a = c.a() as f32;
    a > 0.0
        && [(c.r(), ACCENT.r()), (c.g(), ACCENT.g()), (c.b(), ACCENT.b())]
            .iter()
            .all(|(v, w)| ((*v as f32) * 255.0 / a - *w as f32).abs() < 6.0)
}

/// The row of `label` in an open menu: its text's place (the lowest one: the
/// menu opens below the menu bar and toolbar, which may show the same word).
#[track_caller]
fn row(p: &Painted, label: &str) -> egui::Rect {
    p.texts
        .iter()
        .filter(|(t, _)| t == label)
        .map(|(_, r)| *r)
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("{label:?} not shown:\n{}", p.all()))
}

/// Is there a check mark painted left of `label`, on its row?
fn ticked(p: &Painted, label: &str) -> bool {
    let r = row(p, label);
    let h = r.height();
    p.marks.iter().any(|m| {
        m.width() > 2.0
            && m.max.x <= r.min.x + 1.0
            && m.min.x >= r.min.x - 2.0 * h
            && m.center().y > r.min.y - 2.0
            && m.center().y < r.max.y + 2.0
    })
}

/// Opens `menu` (and `sub`) and keeps it open for a look.
fn open_menu(w: &mut Win, a: &mut TapKvmApp, menu: &str, sub: Option<&str>) -> Painted {
    let mut p = w.click_nth(a, menu, 0);
    if let Some(s) = sub {
        p = w.click(a, s);
    }
    let _ = p;
    w.frames(a, 3)
}

fn close_menus(w: &mut Win, a: &mut TapKvmApp) {
    w.press(a, egui::pos2(640.0, 500.0));
}

/// D267: the decoder can be changed beside the picture, as in the phone apps. It is the setting
/// of the preferences, and the menu says what decodes now.
#[test]
fn the_view_menu_changes_the_video_decoding() {
    use crate::config::VideoDecoding as V;
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    assert_eq!(a.cfg.app.video_decoding, V::Automatic);
    for (name, v) in [("Software", V::Software), ("Hardware", V::Hardware), ("Automatic", V::Automatic)] {
        w.menu(&mut a, "View", &["Video decoding", name]);
        assert_eq!(a.cfg.app.video_decoding, v);
    }
    a.shared.lock().unwrap().decoder = Some(crate::decode::State { label: "OpenH264".into(), ..Default::default() });
    let now = a.shared.lock().unwrap().decoder.as_ref().unwrap().in_use();
    assert!(w.peek(&mut a, "View", &["Video decoding"]).has(&now), "{now}");
}

/// A ticked or current menu row shows a check in its own column, not the
/// blue selected fill (unreadable in Light), in both themes.
#[test]
fn view_menu_rows_never_use_the_accent_fill() {
    for theme in [Theme::Light, Theme::Dark] {
        let (mut a, _rx) = playing(true);
        let mut w = Win::with_theme(theme);
        let p = open_menu(&mut w, &mut a, "View", None);
        for label in [
            "Full screen",
            "Picture size",
            "Smooth when resized",
            "Statistics",
            "Refresh the picture",
            "Video decoding",
            "Stream quality",
            "Toolbar",
            "Status bar",
        ] {
            let r = row(&p, label);
            assert!(!p.fills.iter().any(|(c, f)| is_accent(*c) && f.contains(r.center())), "{theme:?}: {label} on the accent fill");
        }
        let on: Vec<&str> =
            ["Full screen", "Smooth when resized", "Statistics", "Toolbar", "Status bar"].into_iter().filter(|l| ticked(&p, l)).collect();
        assert_eq!(on, ["Smooth when resized", "Toolbar", "Status bar"], "{theme:?}");
        assert_eq!(row(&p, "Smooth when resized").min.x, row(&p, "Statistics").min.x, "one check column for on and off rows");
        close_menus(&mut w, &mut a);
        for sub in ["Picture size", "Video decoding", "Stream quality"] {
            let p = open_menu(&mut w, &mut a, "View", Some(sub));
            assert!(!p.fills.iter().any(|(c, _)| is_accent(*c)), "{theme:?}: {sub} rows on the accent fill");
            let checks = p.marks.len();
            assert!(checks >= 1, "{theme:?}: the current {sub} has a check");
            close_menus(&mut w, &mut a);
        }
    }
}

/// D268: each text stands out from what is behind it, in both themes: the list, the picture with
/// each state of the status bar, the menus and the dialogs.
#[test]
fn every_text_stands_out_in_both_themes() {
    let mut bad = vec![];
    for theme in [Theme::Light, Theme::Dark] {
        let mut look = |what: &str, p: &Painted| {
            assert!(p.inks.len() > 3, "{what}: nothing to look at");
            for (t, ink, back) in &p.inks {
                let c = contrast(*ink, *back);
                if !t.trim().is_empty() && c < 3.0 {
                    bad.push(format!("{theme:?}, {what}: {t:?} has {c:.1} ({ink:?} on {back:?})"));
                }
            }
        };
        let (mut a, _rx) = playing(true);
        a.cfg.app.theme = theme;
        let mut w = Win::with_theme(theme);
        look("the picture", &w.frames(&mut a, 3));
        a.recording_since = Some(std::time::Instant::now());
        a.show_stats = true;
        a.shared.lock().unwrap().conn.encrypted = Some(false);
        look("recording, unencrypted", &w.frames(&mut a, 3));
        a.recording_since = None;
        for menu in ["File", "View", "Control", "Sound", "Help"] {
            open_menu(&mut w, &mut a, menu, None);
            // A menu and a dialog fade in.
            look(menu, &w.frames(&mut a, 30));
            close_menus(&mut w, &mut a);
        }
        let prefs = Dialog::preferences(&a.cfg);
        for (what, d) in
            [("about", Dialog::About), ("keys", Dialog::Shortcuts), ("details", Dialog::ConnectionDetails), ("preferences", prefs)]
        {
            a.dialog = Some(d);
            look(what, &w.frames(&mut a, 30));
        }
        a.dialog = None;
        a.shared.lock().unwrap().connected = false;
        look("connecting", &w.frames(&mut a, 3));
        a.perform(super::Action::Disconnect, &w.ctx.clone());
        look("the list", &w.frames(&mut a, 3));
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Sound → Mute: the check follows muting, never the blue fill.
#[test]
fn mute_is_a_check_not_a_fill() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::with_theme(Theme::Light);
    let p = open_menu(&mut w, &mut a, "Sound", None);
    let before = ticked(&p, "Mute");
    assert_eq!(before, a.audio_ctl.muted());
    close_menus(&mut w, &mut a);
    w.menu(&mut a, "Sound", &["Mute"]);
    let p = open_menu(&mut w, &mut a, "Sound", None);
    assert_eq!(ticked(&p, "Mute"), !before, "the check follows the toggle");
    let r = row(&p, "Mute");
    assert!(!p.fills.iter().any(|(c, f)| is_accent(*c) && f.contains(r.center())));
    close_menus(&mut w, &mut a);
}

/// WCAG contrast of the selected text on the selection fill, in both themes.
#[test]
fn selected_text_stays_readable_in_both_themes() {
    fn lum(c: egui::Color32) -> f64 {
        let f = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }
    let w = Win::with_theme(Theme::Light);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let sel = w.ctx.style_of(theme).visuals.selection;
        let (a, b) = (lum(sel.stroke.color), lum(sel.bg_fill));
        let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(ratio >= 4.5, "{theme:?}: {ratio:.1}:1");
    }
    assert!(!include_str!("../gui/chrome.rs").contains(".selected("), "no selected fill on menu rows");
}

/// The window's tests that name shortcuts, run as a Mac shows them and as a PC
/// does, on every system: 1.0.18's first macOS run of these tests found them
/// expecting Ctrl+Q where a Mac shows Cmd+Q, which a Linux run never saw.
#[test]
fn the_shortcut_tests_hold_on_a_mac_and_on_a_pc() {
    for on in [true, false] {
        super::actions::as_mac(on, || {
            assert_eq!(super::actions::here("Ctrl+Q"), if on { "Cmd+Q" } else { "Ctrl+Q" });
            the_menus_away_from_the_picture();
            toolbar_tips_name_only_shortcuts_that_work();
            super::ui_tests::every_dialog_draws_and_says_what_it_is_for();
        });
    }
}

/// A box's internet address (its tunnel, D159) is set by hand in Server settings, for a
/// box this computer never reached at home: saved with the box; not a host name is refused.
#[test]
fn a_servers_internet_address_is_set_by_hand() {
    let mut a = listing();
    let mut w = Win::new();
    let address = a.cfg.servers[0].address.clone();
    a.cfg.servers[0].tunnel = None;
    a.open_server_settings(&address);
    w.click(&mut a, "Show");
    let p = w.click(&mut a, "kvm.example.com (remote access, optional)");
    assert!(p.has("Internet address"), "{}", p.all());
    w.type_text(&mut a, "kvm");
    w.click(&mut a, "Save");
    assert!(matches!(&a.dialog, Some(Dialog::Server { error: Some(e), .. }) if e.contains("host name")), "refused");
    assert_eq!(a.cfg.servers[0].tunnel, None);
    w.click(&mut a, "kvm"); // what was typed is still there
    w.key(&mut a, egui::Key::End, egui::Modifiers::NONE);
    w.type_text(&mut a, ".example.com");
    w.click(&mut a, "Save");
    assert!(a.dialog.is_none(), "saved");
    assert_eq!(a.cfg.servers[0].tunnel.as_deref(), Some("kvm.example.com"));
    assert_eq!(ClientConfig::load().unwrap().servers[0].tunnel.as_deref(), Some("kvm.example.com"), "on disk");
    // Private: never shown again, and an empty field keeps it.
    a.open_server_settings(&address);
    w.click(&mut a, "Show");
    let p = w.frames(&mut a, 2);
    assert!(!p.all().contains("kvm.example.com") && p.has("Saved. Type a new one to replace it."), "{}", p.all());
    w.click(&mut a, "Save");
    assert_eq!(a.cfg.servers[0].tunnel.as_deref(), Some("kvm.example.com"), "kept");
}

/// 1.2.0 audit: a typed password, authenticator code or pairing code stayed in
/// memory after Back, Reject or a new probe; they are dropped there now.
#[test]
fn typed_secrets_go_on_back_reject_and_a_new_probe() {
    let mut a = listing();
    let mut w = Win::new();
    let type_secrets = |a: &mut TapKvmApp| {
        a.password = "pw".into();
        a.totp = "123456".into();
        a.pair_code = "654321".into();
    };
    let gone = |a: &TapKvmApp| a.password.is_empty() && a.totp.is_empty() && a.pair_code.is_empty();
    a.screen = Screen::Login { address: "127.0.0.1:9".into(), info: info(), fingerprint: "cd".repeat(32) };
    type_secrets(&mut a);
    w.click(&mut a, "Back");
    assert!(matches!(a.screen, Screen::Servers));
    assert!(gone(&a), "Back on the sign-in screen");
    a.screen = Screen::Trust { address: "127.0.0.1:9".into(), info: info() };
    type_secrets(&mut a);
    w.click(&mut a, "Reject");
    assert!(gone(&a), "Reject on the certificate question");
    a.screen = Screen::CertChanged { server: a.cfg.servers[0].clone().into(), presented: "ef".repeat(32), tunnel: false, sign_in: None };
    type_secrets(&mut a);
    w.click(&mut a, "Reject");
    assert!(gone(&a), "Reject on the certificate warning");
    type_secrets(&mut a);
    let (_box, silent) = silent_box();
    a.cfg.servers[0].address = silent;
    w.click_nth(&mut a, "⋯", 0);
    w.click(&mut a, "Sign in again…");
    assert!(a.busy);
    assert!(gone(&a), "a new probe");
}

/// 1.2.0 audit: a saved box that presents another certificate when signing in
/// again: accepting the new one on the warning pins it, then goes to the sign-in.
#[test]
fn accepting_a_changed_certificate_before_signing_in_again_goes_to_the_sign_in() {
    let mut a = listing();
    let mut w = Win::new();
    let s = a.cfg.servers[0].clone();
    a.screen = Screen::CertChanged { server: s.into(), presented: "ef".repeat(32), tunnel: false, sign_in: Some(info()) };
    let p = w.frames(&mut a, 2);
    assert!(p.has("The server's certificate has changed"), "{}", p.all());
    w.click(&mut a, "Accept new certificate");
    assert!(matches!(&a.screen, Screen::Login { fingerprint, .. } if *fingerprint == "ef".repeat(32)), "to the sign-in, not the picture");
    assert_eq!(a.cfg.servers[0].fingerprint, "ef".repeat(32));
    assert_eq!(ClientConfig::load().unwrap().servers[0].fingerprint, "ef".repeat(32), "saved");
}

/// The app connected to a stand-in box that answers the admin page's calls (D185).
fn at_a_box(
    h: impl Fn(&crate::fake_server::Req) -> crate::fake_server::Reply + Send + Sync + 'static,
) -> (TapKvmApp, crate::fake_server::Server) {
    let s = crate::fake_server::Server::start(h);
    let (mut a, _rx) = playing(true);
    let c = a.current.as_mut().unwrap();
    c.address = s.addr.clone();
    c.fingerprint = crate::fake_server::Cert::shared().fingerprint();
    (a, s)
}

/// Draw until `cond`, for answers that come from the box.
#[track_caller]
fn until(w: &mut Win, a: &mut TapKvmApp, what: &str, cond: impl Fn(&TapKvmApp, &Painted) -> bool) -> Painted {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let p = w.frame(a, vec![]);
        if cond(a, &p) {
            return p;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}:\n{}", w.frame(a, vec![]).all())
}

/// D185: the admin page opens in the browser through this program, not at the box's
/// address. From away the box wants the check first; a wrong code is said and asked again.
#[test]
fn the_admin_page_opens_through_this_program_after_the_check() {
    use crate::fake_server::Reply;
    let (mut a, s) = at_a_box(|r| {
        assert!(r.is("POST", "/api/admin-page/open"), "{}", r.path);
        assert_eq!(r.header("authorization"), Some("Bearer t"));
        match r.json()["code"].as_str() {
            None => Reply::json(401, serde_json::json!({ "error": "code", "code": "confirm_required", "totp": true })),
            Some("123456") => Reply::json(200, serde_json::json!({ "session": "s", "ttl": 60 })),
            Some(_) => Reply::json(401, serde_json::json!({ "error": "That code is wrong." })),
        }
    });
    let mut w = Win::new();
    w.menu(&mut a, "File", &["Open the admin page of the box"]);
    until(&mut w, &mut a, "the question", |_, p| p.has("6-digit code"));
    w.frames(&mut a, 2);
    w.type_text(&mut a, "111111");
    w.click(&mut a, "Continue");
    until(&mut w, &mut a, "the refusal", |_, p| p.has("That code is wrong."));
    w.frames(&mut a, 2);
    w.type_text(&mut a, "123456");
    w.click(&mut a, "Continue");
    until(&mut w, &mut a, "the page", |a, _| a.admin_page.is_some());
    w.frame(&mut a, vec![]);
    assert!(w.log.contains("http://127.0.0.1:") && !w.log.contains(&s.addr), "{}", w.log);
    assert!(a.dialog.is_none());
}

/// Cancel in the check: an answer that comes later opens nothing.
#[test]
fn a_cancelled_check_opens_no_page() {
    let (mut a, _rx) = playing(true);
    let host = a.current.as_ref().unwrap().host_port();
    let failed = || Err(tapkvm_reach::page::PageError::Wrong { totp: true, why: "late".into() });
    a.admin_page_answer(host.clone(), admin_page::PageAsk::Open, true, failed());
    assert!(a.dialog.is_none() && a.admin_page.is_none());
    // The box got a new address since the question: the answer is still for it.
    let (old, cur) = (host.clone(), a.current.as_mut().unwrap());
    cur.address = "192.0.2.77:443".into();
    cur.was = vec![old.clone()];
    a.admin_page_answer(old, admin_page::PageAsk::Open, false, Err(tapkvm_reach::page::PageError::Confirm { totp: true }));
    assert!(matches!(a.dialog, Some(dialogs::Dialog::PageConfirm { .. })), "{:?}", a.dialog.is_some());
    a.dialog = None;
    // An answer of another box is not for this one.
    let ask = Err(tapkvm_reach::page::PageError::Confirm { totp: true });
    a.admin_page_answer("192.0.2.9:443".into(), admin_page::PageAsk::Open, false, ask);
    assert!(a.dialog.is_none());
}

/// The list stays usable while a slow box is asked for its admin page.
#[test]
fn a_late_answer_about_the_admin_page_disturbs_nothing() {
    use admin_page::PageAsk;
    use tapkvm_reach::page::PageError;
    let ask = || Err(PageError::Confirm { totp: true });
    // Another box plays by now: its keyboard stays with it.
    let (mut a, _rx) = playing(true);
    let playing_now = a.current.clone().unwrap();
    let mut asked = playing_now.clone();
    asked.address = "192.0.2.50:443".into();
    a.page_box = Some(asked.clone());
    a.start_player(playing_now, &egui::Context::default());
    a.admin_page_answer(asked.host_port(), PageAsk::Open, false, ask());
    assert!(a.dialog.is_none(), "a question about another box");
    // In the list, a dialog that is open stays, and a short message tells what to do.
    let mut a = listing();
    a.page_box = Some(asked.clone());
    let open = || dialogs::Dialog::Message { title: "Cannot reach the box".into(), text: "why".into() };
    a.dialog = Some(open());
    a.admin_page_answer(asked.host_port(), PageAsk::Open, false, ask());
    assert!(matches!(a.dialog, Some(dialogs::Dialog::Message { .. })));
    assert!(a.toast.as_ref().is_some_and(|(t, _)| t.contains("again")), "{:?}", a.toast);
    let page = ui_tests::some_page(&a);
    a.admin_page_answer(asked.host_port(), PageAsk::Open, false, Ok(admin_page::PageAnswer::Opened(page)));
    assert!(matches!(a.dialog, Some(dialogs::Dialog::Message { .. })) && a.admin_page.is_some());
    // The question names its box.
    a.dialog = None;
    a.admin_page_answer(asked.host_port(), PageAsk::Open, false, ask());
    let name = asked.name.clone();
    assert!(!name.is_empty() && Win::new().frames(&mut a, 2).has(&name));
}

/// A short message in the list is not lost while a dialog covers it.
#[test]
fn a_short_message_waits_until_the_dialog_is_closed() {
    let mut a = listing();
    a.notify("The page did not open".into());
    a.toast.as_mut().unwrap().1 = Instant::now();
    a.dialog = Some(dialogs::Dialog::Message { title: "t".into(), text: "x".into() });
    let mut w = Win::new();
    w.frames(&mut a, 2);
    a.dialog = None;
    assert!(w.frames(&mut a, 2).has("The page did not open"));
}

/// The password typed for one box must never go to another one.
#[test]
fn the_question_of_the_admin_page_closes_when_a_stream_starts_or_ends() {
    let (mut a, _rx) = playing(true);
    let b = a.current.clone().unwrap();
    let ask = || {
        Some(dialogs::Dialog::PageConfirm { ask: admin_page::PageAsk::Open, totp: false, text: "secret".into(), error: None, busy: false })
    };
    a.dialog = ask();
    a.start_player(b, &egui::Context::default());
    assert!(a.dialog.is_none(), "a stream of another box started");
    a.dialog = ask();
    a.stop_player();
    assert!(a.dialog.is_none(), "the box of the question is gone");
}

/// D185: the switch shows what the box says, and an administrator changes it.
#[test]
fn the_switch_for_the_admin_page_over_the_internet() {
    use crate::fake_server::Reply;
    let (mut a, s) = at_a_box(|r| {
        if r.is("GET", "/api/admin-page") {
            return Reply::json(200, serde_json::json!({ "remote": false, "tunnel": true, "can_open": true, "can_change": true }));
        }
        assert!(r.is("POST", "/api/admin-page") && r.json()["on"] == true);
        match r.json()["password"].as_str() {
            Some("secret 1") => Reply::json(200, serde_json::json!({ "remote": true })),
            _ => Reply::json(401, serde_json::json!({ "error": "password", "code": "confirm_required", "totp": false })),
        }
    });
    let mut w = Win::new();
    w.menu(&mut a, "File", &["Admin page over the internet…"]);
    until(&mut w, &mut a, "the state", |_, p| p.has("Turn on"));
    w.click(&mut a, "Turn on");
    until(&mut w, &mut a, "the question", |_, p| p.has("Enter your TapKVM password."));
    w.frames(&mut a, 2);
    let p = w.type_text(&mut a, "secret 1");
    assert!(!p.has("secret 1"), "the password does not show");
    w.click(&mut a, "Continue");
    until(&mut w, &mut a, "the change", |a, _| a.toast.as_ref().is_some_and(|(t, _)| t.contains("is on")));
    assert_eq!(s.requests().len(), 3);
}

/// Who cannot change the switch sees why, and gets no button.
#[test]
fn the_switch_has_a_button_only_for_an_administrator() {
    use tapkvm_reach::page::PageStatus;
    let words = |tunnel, remote, can_change| admin_page::remote_words(&PageStatus { tunnel, remote, can_change, can_open: true });
    assert_eq!(words(true, true, true).1, Some(("Turn off", false)));
    assert_eq!(words(true, false, true).1, Some(("Turn on", true)));
    assert!(words(true, true, false).1.is_none() && words(true, false, false).0.contains("Only an administrator"));
    assert!(words(false, false, true).1.is_none() && words(false, false, true).0.contains("Remote access"));
}

/// A box before 1.3.0 does not know the call: at home its own page opens, as before.
#[test]
fn an_older_boxs_admin_page_opens_at_its_address() {
    let (mut a, s) = at_a_box(|_| crate::fake_server::Reply::json(404, serde_json::json!({})));
    let mut w = Win::new();
    w.menu(&mut a, "File", &["Open the admin page of the box"]);
    let want = format!("https://{}/", s.addr);
    let end = Instant::now() + Duration::from_secs(10);
    while !w.log.contains(&want) {
        assert!(Instant::now() < end, "the page did not open: {}", w.log);
        w.frame(&mut a, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Through the tunnel that address does not answer: said instead.
    a.shared.lock().unwrap().conn.tunnel = true;
    w.menu(&mut a, "File", &["Open the admin page of the box"]);
    until(&mut w, &mut a, "the reason", |a, _| a.toast.as_ref().is_some_and(|(t, _)| t.contains("too old")));
}

/// 1.2.0 audit: a saved internet address could not be removed (an empty field
/// keeps it). Remove takes it away when the settings are saved.
#[test]
fn a_saved_internet_address_can_be_removed() {
    let mut a = listing();
    let mut w = Win::new();
    let address = a.cfg.servers[0].address.clone();
    a.cfg.servers[0].tunnel = Some("kvm.example.com".into());
    a.open_server_settings(&address);
    w.click(&mut a, "Remove");
    assert!(w.frames(&mut a, 2).has("Removed when you save."));
    w.click(&mut a, "Save");
    assert!(a.dialog.is_none(), "saved");
    assert_eq!(a.cfg.servers[0].tunnel, None);
    assert_eq!(ClientConfig::load().unwrap().servers[0].tunnel, None, "on disk");
}

/// Type the clipboard with no text on it says so, and is over.
#[test]
fn type_the_clipboard_without_text_says_so() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    kvm(&a, |k| k.you = true);
    w.frames(&mut a, 2);
    w.menu(&mut a, "Control", &["Type the clipboard"]);
    let p = w.frames(&mut a, 5);
    assert!(p.has("The clipboard has no text"), "{}", p.all());
    sent(&mut rx);
    w.frame(&mut a, vec![egui::Event::Paste("secret".into())]);
    let v = sent(&mut rx);
    assert!(!v.is_empty() && !v.iter().any(|c| matches!(c, Control::KvmText { .. })), "{v:?}");
}

/// Enter in the last fields of the sign-in form signs in.
#[test]
fn enter_signs_in() {
    let info = || net::ServerInfo { name: "New box".into(), version: String::new(), fingerprint: "cd".repeat(32), tunnel: None };
    for (label, pairing) in [("Password", false), ("Authenticator code", false), ("Pairing code", true)] {
        let mut a = listing();
        let mut w = Win::new();
        let (_box, silent) = silent_box();
        a.screen = Screen::Login { address: silent, info: info(), fingerprint: "cd".repeat(32) };
        a.use_pairing = pairing;
        let p = w.frames(&mut a, 2);
        let at = p.texts.iter().find(|(t, _)| t == label).map(|(_, r)| r.center()).unwrap();
        let field = p.texts.iter().find(|(t, _)| t == "Authenticator code" || t == "Pairing code").map(|(_, r)| r.right()).unwrap() + 30.0;
        w.press(&mut a, egui::pos2(field, at.y));
        w.type_text(&mut a, "123456");
        let typed = [&a.password, &a.totp, &a.pair_code].iter().filter(|s| s.as_str() == "123456").count();
        assert_eq!(typed, 1, "typed into {label}");
        assert!(!a.busy);
        w.key(&mut a, egui::Key::Enter, Default::default());
        assert!(a.busy, "Enter in {label} signs in");
        assert!(matches!(a.screen, Screen::Login { .. }));
    }
}

/// The reasons a connection ends with, as the system and the libraries word them.
const LONG: &str = "connection lost (IO error: peer closed connection without sending TLS close_notify: https://docs.rs/rustls/latest/rustls/manual/_03_howto/index.html#unexpected-eof: error sending request for url (https://a-very-long-name-of-a-box-in-the-basement.example.com:8443/api/stream)); retrying in 30 s";

/// Each message over the picture stays in the window, wrapped and in the middle, at every size.
#[test]
fn a_long_message_over_the_picture_wraps_in_the_middle() {
    let token = format!("connection lost ({}); retrying in 8 s", "x".repeat(600));
    for size in [egui::vec2(480.0, 320.0), egui::vec2(900.0, 500.0), egui::vec2(1280.0, 760.0), egui::vec2(3840.0, 2160.0)] {
        for (text, start) in
            [(LONG, "connection lost"), (token.as_str(), "connection lost"), ("reconnecting (attempt 12)…", "reconnecting")]
        {
            let (mut a, _rx) = playing(true);
            let mut w = Win::new();
            w.size = size;
            // The bars say it too: only the picture here.
            (a.cfg.app.show_status_bar, a.cfg.app.show_toolbar) = (false, false);
            {
                let mut s = a.shared.lock().unwrap();
                (s.connected, s.connection) = (false, text.into());
            }
            let p = w.frames(&mut a, 2);
            let r = p.texts.iter().find(|(t, _)| t.starts_with(start)).map(|(_, r)| *r).expect("the message");
            let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(window.contains_rect(r), "{size:?}: {r:?} leaves the window: {}", &text[..30]);
            assert!((r.center().x - size.x / 2.0).abs() < 2.0, "{size:?}: not in the middle: {r:?}");
            let picture = egui::Rect::from_min_max(egui::pos2(0.0, r.top().min(80.0)), size.to_pos2());
            assert!((r.center().y - (picture.center().y)).abs() < 45.0, "{size:?}: not in the middle: {r:?}");
        }
    }
}

/// The other texts over the picture (a hint of the box, a short message) stay in the window too.
#[test]
fn hints_and_short_messages_stay_in_the_window() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    w.size = egui::vec2(480.0, 320.0);
    let long = "The source sends a black picture. ".repeat(8);
    a.shared.lock().unwrap().hint = Some(long.clone());
    a.notify(format!("Toast {long}"));
    let p = w.frames(&mut a, 2);
    for start in ["The source sends", "Toast "] {
        let r = p.texts.iter().find(|(t, _)| t.starts_with(start)).map(|(_, r)| *r).expect(start);
        assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, w.size).contains_rect(r), "{start}: {r:?}");
    }
}

/// A long reason in the status bar leaves the rest of the bar in view.
#[test]
fn a_long_reason_does_not_push_the_status_bar_away() {
    let (mut a, _rx) = playing(true);
    {
        let mut s = a.shared.lock().unwrap();
        (s.connected, s.connection) = (false, LONG.into());
    }
    for wide in [900.0, 1180.0, 1280.0, 1920.0] {
        let mut w = Win::new();
        w.size.x = wide;
        let p = w.frames(&mut a, 2);
        let r = p.texts.iter().filter(|(t, _)| t.contains("viewers")).map(|(_, r)| *r).next_back().expect("the viewers");
        let bar: Vec<_> = p.texts.iter().filter(|(_, x)| (x.center().y - r.center().y).abs() < 6.0).collect();
        assert!(bar.len() >= 5, "{wide}: {bar:?}");
        for (i, (ta, x)) in bar.iter().enumerate() {
            for (tb, y) in &bar[i + 1..] {
                assert!(!x.shrink(1.0).intersects(y.shrink(1.0)), "{wide}: {ta:?} is over {tb:?}");
            }
        }
    }
}

/// A wrong password is a dialog with a title, and closing it goes back to the form.
#[test]
fn a_refused_sign_in_is_a_dialog() {
    let mut a = listing();
    let mut w = Win::new();
    let info = crate::net::ServerInfo { name: "Rack DVR".into(), version: "1.4.0".into(), fingerprint: "ab".repeat(32), tunnel: None };
    a.screen = Screen::Login { address: "192.0.2.5:443".into(), fingerprint: info.fingerprint.clone(), info };
    a.results_tx.send(super::AsyncResult::Login(a.login, Err(anyhow::anyhow!("wrong user name or password")))).unwrap();
    let p = w.frames(&mut a, 3);
    assert!(p.has("Could not sign in") && p.has("Wrong user name or password"), "{}", p.all());
    assert!(matches!(a.dialog, Some(Dialog::Message { .. })));
    w.click(&mut a, "OK");
    let p = w.frames(&mut a, 2);
    assert!(p.has("Sign in to \"Rack DVR\"") && !p.has("Could not sign in"), "{}", p.all());
}

/// An update is a dialog on the server list, once; Later leaves a card with its button.
#[test]
fn an_update_is_a_dialog_with_later() {
    let mut a = listing();
    let mut w = Win::new();
    a.update_ready = Some(crate::update::Outcome::Restart { version: "9.9.9".into() });
    a.update_notice = Some("Version 9.9.9 is installed. It runs from the next start.".into());
    let p = w.frames(&mut a, 3);
    assert!(p.has("Version 9.9.9 is installed") && p.has("Restart now") && p.has("Later"), "{}", p.all());
    assert!(a.dialog.is_some());
    assert_eq!(p.texts.iter().filter(|(t, _)| t == "Restart now").count(), 1, "not also behind the dialog");
    w.click(&mut a, "Later");
    let p = w.frames(&mut a, 3);
    assert!(a.dialog.is_none(), "asked once");
    // One low card in one place, above the list.
    let at = |t: &str| p.texts.iter().filter(|(x, _)| x.starts_with(t)).map(|(_, r)| *r).collect::<Vec<_>>();
    let (text, button, list) = (at("Version 9.9.9"), at("Restart now"), at("Your servers"));
    assert_eq!((text.len(), button.len()), (1, 1), "{}", p.all());
    assert!(list[0].top() - text[0].top() < 80.0, "the card is {} high", list[0].top() - text[0].top());
    assert!((text[0].center().y - button[0].center().y).abs() < 4.0, "in one row");
    assert!(p.has("Restart now"), "the card stays: {}", p.all());
    // It never comes in the way of typing.
    let mut a = listing();
    a.address = "192.0.2".into();
    a.update_notice = Some("Update 9.9.9 available".into());
    w.frames(&mut a, 3);
    assert!(a.dialog.is_none());
}

/// The admin page belongs to a box: its menu in the list has both, and they ask that box.
#[test]
fn the_menu_of_a_box_has_its_admin_page() {
    use crate::fake_server::Reply;
    let (mut a, _s) = at_a_box(|r| {
        assert!(r.is("GET", "/api/admin-page"), "{}", r.path);
        Reply::json(200, serde_json::json!({ "remote": false, "tunnel": true, "can_open": true, "can_change": true }))
    });
    let b = a.current.take().unwrap();
    a.screen = Screen::Servers;
    a.cfg.servers.retain(|s| s.host_port() == b.host_port());
    if a.cfg.servers.is_empty() {
        a.cfg.upsert(b);
    }
    let mut w = Win::new();
    w.click_nth(&mut a, "⋯", 0);
    assert!(w.frames(&mut a, 2).has("Open the admin page"));
    w.click(&mut a, "Admin page over the internet…");
    until(&mut w, &mut a, "the state", |_, p| p.has("Turn on"));
}

/// The bars leave the room to the picture: menu and buttons together, in points.
#[test]
fn the_bars_are_low() {
    let (mut a, _rx) = playing(true);
    let mut w = Win::new();
    let p = w.frames(&mut a, 3);
    let top = |t: &str| p.texts.iter().filter(|(x, _)| x == t).map(|(_, r)| r.center().y).next().unwrap();
    let r = p.texts.iter().find(|(t, _)| t == "Snapshot").map(|(_, r)| *r).unwrap();
    // A button is still 24 points high for the pointer, and the two rows are close.
    assert!(top("Snapshot") - top("File") <= 32.0, "{}", top("Snapshot") - top("File"));
    assert!(r.bottom() + 9.0 <= 64.0, "the bars end at {}", r.bottom() + 9.0);
}

/// The TLS library's text for a plain close is not for people.
#[test]
fn a_plain_close_has_a_short_reason() {
    use crate::net::plain_reason;
    assert_eq!(
        plain_reason("IO error: peer closed connection without sending TLS close_notify: https://docs.rs/x"),
        "the box closed the connection"
    );
    assert_eq!(plain_reason("IO error: broken pipe"), "broken pipe");
    assert_eq!(plain_reason("server closed the connection"), "server closed the connection");
}

fn restart_in(a: &TapKvmApp, seconds: u32, reason: &str, can_postpone: bool) {
    a.shared.lock().unwrap().restart = tapkvm_reach::restart::Restart::told(Some(seconds), reason, can_postpone, Instant::now());
}

/// D198: the box restarts soon. The card counts down and does not block anything, and
/// *Postpone* asks the box once.
#[test]
fn a_restart_of_the_box_shows_a_card_with_postpone() {
    let (mut a, mut rx) = playing(true);
    let mut w = Win::new();
    assert!(!w.frames(&mut a, 2).has("restart"));
    restart_in(&a, 300, "System updates are installed.", true);
    let p = w.frames(&mut a, 2);
    assert!(p.has("The box restarts in 5:00.") && p.has("System updates are installed."), "{}", p.all());
    assert!(a.dialog.is_none(), "no dialog opens over the picture");
    sent(&mut rx);
    // The rest of the window works as before.
    w.click(&mut a, "🖱 Take control");
    assert_eq!(sent(&mut rx), vec![Control::KvmTake]);
    w.click(&mut a, "Postpone");
    assert_eq!(sent(&mut rx), vec![Control::PostponeRestart]);
    w.click(&mut a, "Postpone");
    assert_eq!(sent(&mut rx), vec![], "asked once, until the box answers");
    {
        let mut s = a.shared.lock().unwrap();
        (s.restart, s.restart_off) = (None, true);
    }
    let p = w.frames(&mut a, 2);
    assert!(p.has("The box does not restart now.") && !p.has("Postpone"), "{}", p.all());
    // Without the right: the countdown only.
    restart_in(&a, 60, "", false);
    let p = w.frames(&mut a, 2);
    assert!(p.has("The box restarts in 1:00.") && !p.has("Postpone"), "{}", p.all());
}

/// D198: in every window the card has its own place between the bars and the picture, in
/// full screen too, and its text is inside the window.
#[test]
fn the_card_of_a_restart_covers_no_control_and_no_picture() {
    let long = "The box installed 48 packages and a new kernel, and the new kernel runs only after a restart of the box.";
    for (width, height, full) in [(1280.0, 760.0, false), (1920.0, 1080.0, true), (640.0, 400.0, false), (480.0, 700.0, true)] {
        let (mut a, _rx) = playing(true);
        let mut w = Win::new();
        w.size = egui::vec2(width, height);
        if full {
            a.set_fullscreen(true, &w.ctx.clone());
        }
        let picture = |p: &Painted| p.pictures.last().copied();
        let before = picture(&w.frames(&mut a, 3)).expect("the picture");
        restart_in(&a, 300, long, true);
        let p = w.frames(&mut a, 3);
        let after = picture(&p).expect("the picture");
        let who = format!("{width}×{height}");
        assert!(after.top() > before.top() && after.height() > height / 3.0, "{who}: {before} {after}");
        let bars = p.texts.iter().find(|(t, _)| t == "File").expect("the menu").1;
        for want in ["The box restarts in 5:00.", long, "Postpone"] {
            let r = p.texts.iter().find(|(t, _)| t == want).unwrap_or_else(|| panic!("{who}: {want}\n{}", p.all())).1;
            assert!(r.top() > bars.bottom() && r.bottom() <= after.top(), "{who}: {want} at {r}, the picture at {after}");
            assert!(r.left() >= 0.0 && r.right() <= width, "{who}: {want} at {r}");
        }
    }
}

/// The question is the same in the list and in the settings of the server, and says what
/// stays: the device on the box, full screen at login, and a damaged settings file.
#[test]
fn the_question_before_forget_says_what_stays() {
    let mut a = listing();
    let mut w = Win::new();
    let text = |a: &TapKvmApp| match &a.dialog {
        Some(Dialog::Confirm { text, .. }) => text.clone(),
        _ => panic!("no question"),
    };
    w.click_nth(&mut a, "⋯", 1);
    w.click(&mut a, "Forget…");
    let from_list = text(&a);
    for part in ["stays listed on the box", "sign-in stays valid on the box", "full screen at login"] {
        assert!(from_list.contains(part), "{from_list}");
    }
    assert!(!from_list.contains("damaged"), "{from_list}");
    let bad = crate::config::path().with_file_name("client.toml.bad-1");
    std::fs::write(&bad, "token").unwrap();
    a.dialog = None;
    a.open_server_settings("lab.local:8443");
    w.click(&mut a, "Forget this server…");
    let from_settings = text(&a);
    std::fs::remove_file(&bad).unwrap();
    assert!(from_settings.starts_with(&from_list) && from_settings.contains("client.toml.bad-1"), "{from_settings}");
}

/// Through the tunnel, the certificate of another saved box: it leads to the wrong box (one
/// tunnel token on two boxes). The warning names it and does not offer to accept.
#[test]
fn the_certificate_of_another_saved_box_is_not_accepted() {
    let mut a = listing();
    let mut w = Win::new();
    a.cfg.servers[1].fingerprint = "ef".repeat(32);
    let server = a.cfg.servers[0].clone();
    a.screen = Screen::CertChanged { server: server.into(), presented: "ef".repeat(32), tunnel: true, sign_in: None };
    let p = w.frames(&mut a, 2);
    assert!(p.has("the certificate of your saved box \"Lab PC\"") && p.has("wrong box") && p.has("Reject"), "{}", p.all());
    assert!(!p.has("Accept new certificate"), "{}", p.all());
}

/// The name of this device typed in the sign-in form is sent and saved with the sign-in,
/// also when something else is saved meanwhile.
#[test]
fn the_typed_device_name_is_saved_with_the_sign_in() {
    let mut a = listing();
    a.device = Some("Desk".into());
    a.perform_now(Action::Toolbar, &egui::Context::default());
    let entry = a.cfg.servers[0].clone();
    a.results_tx.send(super::AsyncResult::Login(a.login, Ok(entry))).unwrap();
    a.poll_results();
    assert_eq!(ClientConfig::load().unwrap().device_name.as_deref(), Some("Desk"));
}

/// One box that is saved two times (at home and through a VPN), or one certificate that an
/// admin installed on two boxes: on the private address the person can accept it.
#[test]
fn a_certificate_of_two_entries_is_accepted_on_the_private_address() {
    let mut a = listing();
    let mut w = Win::new();
    a.cfg.servers[1].fingerprint = "ef".repeat(32);
    a.cfg.save().unwrap();
    let server = a.cfg.servers[0].clone();
    a.screen = Screen::CertChanged { server: server.into(), presented: "ef".repeat(32), tunnel: false, sign_in: Some(info()) };
    let p = w.frames(&mut a, 2);
    assert!(p.has("the certificate of your saved box \"Lab PC\""), "{}", p.all());
    assert!(!p.has("leads to the wrong box. Your"), "that is not known here: {}", p.all());
    w.click(&mut a, "Accept new certificate");
    assert!(matches!(&a.screen, Screen::Login { fingerprint, .. } if *fingerprint == "ef".repeat(32)));
    assert!(ClientConfig::load().unwrap().servers.iter().all(|s| s.fingerprint == "ef".repeat(32)), "saved");
}

/// Preferences and Server settings are open while something else in this window saves, and so
/// reads what another window changed: Save changes only what the person changed in the dialog.
#[test]
fn a_dialog_does_not_undo_what_another_window_saved_while_it_was_open() {
    let mut a = listing();
    let mut w = Win::new();
    a.cfg.save().unwrap();
    let other = |f: fn(&mut ClientConfig)| ClientConfig::load().unwrap().update(f).1.unwrap();
    a.perform_now(Action::Preferences, &w.ctx.clone());
    w.click(&mut a, "Dark");
    other(|c| {
        c.app.install_updates = false;
        c.name_device("Desk");
        c.default = Some("Lab PC".into());
    });
    a.change_cfg(|c| c.volume = 0.5);
    w.click(&mut a, "Save");
    let now = ClientConfig::load().unwrap();
    assert_eq!((now.app.theme, now.app.install_updates), (Theme::Dark, false));
    assert_eq!((now.device_name.as_deref(), now.default.as_deref()), (Some("Desk"), Some("Lab PC")));

    let address = a.cfg.servers[0].address.clone();
    a.open_server_settings(&address);
    w.click(&mut a, "Picture");
    w.click(&mut a, "Start in full screen");
    other(|c| {
        c.servers[0].name = "Attic".into();
        c.servers[0].profile.audio = false;
    });
    a.change_cfg(|c| c.volume = 0.6);
    w.click(&mut a, "Save");
    let now = ClientConfig::load().unwrap().servers.remove(0);
    assert_eq!((now.name.as_str(), now.profile.audio, now.profile.start_fullscreen), ("Attic", false, true));
}
