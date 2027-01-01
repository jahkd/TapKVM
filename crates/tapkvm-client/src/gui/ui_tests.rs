//! The window drawn without a screen (D124): every screen and dialog is laid
//! out by egui exactly as in the app, and the text that would be painted is
//! read back. No display, no network.

use super::actions::Action;
use super::dialogs::{Dialog, Pending};
use super::fixtures;
use super::{Screen, TapKvmApp};
use crate::config::{ClientConfig, Profile, Scaling, Theme};
use eframe::egui;
use tapkvm_proto::Control;
use tokio::sync::mpsc;

/// The settings file of these tests: never the user's own.
fn isolate() -> std::path::PathBuf {
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("tapkvm-viewer-ui-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("client.toml");
        // SAFETY: set once, before any test of this module reads it.
        unsafe { std::env::set_var("TAPKVM_CLIENT_CONFIG", &f) };
        f
    })
    .clone()
}

/// The tests here share one settings file, and several save to it and read it
/// back. Run side by side, one test's save could replace another's between its
/// own save and its read (seen once in a release check). So each test holds
/// this lock from its first `app()` until its thread ends.
fn one_at_a_time() {
    static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    thread_local! {
        static HELD: std::cell::RefCell<Option<std::sync::MutexGuard<'static, ()>>> = const { std::cell::RefCell::new(None) };
    }
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        if h.is_none() {
            // A test that failed while holding the lock must not fail the others.
            *h = Some(FILE.lock().unwrap_or_else(|e| e.into_inner()));
            // Not the servers of the test before.
            let _ = std::fs::remove_file(isolate());
        }
    });
}

/// For the window's other test modules: this settings file, one test at a time.
pub(super) fn lock_settings() {
    one_at_a_time();
    isolate();
}

fn app() -> TapKvmApp {
    one_at_a_time();
    let file = isolate();
    assert!(crate::config::path() == file, "tests must not touch the user's settings");
    fixtures::listing()
}

fn collect(shape: &egui::Shape, out: &mut String) {
    match shape {
        egui::Shape::Text(t) => {
            out.push_str(t.galley.text());
            out.push('\n');
        }
        egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
        _ => {}
    }
}

/// Draw `frames` frames in a 1280×760 window: the text of the last one, and
/// what it asked of the window (fullscreen, pointer capture…).
fn draw(app: &mut TapKvmApp, ctx: &egui::Context, frames: usize) -> (String, String) {
    draw_with(app, ctx, frames, vec![])
}

/// While a stream plays, no dialog opens by itself: the bar has a button for the notice.
/// What the dialog of that button says.
fn notice_from_the_bar(app: &mut TapKvmApp, ctx: &egui::Context) -> String {
    let (text, _) = draw(app, ctx, 2);
    assert!(app.dialog.is_none() && text.contains("Update…"), "{text}");
    app.dialog = Some(Dialog::Update);
    let (text, _) = draw(app, ctx, 2);
    app.dialog = None;
    text
}

/// Like [`draw`], with `events` (pointer, keys) in the first frame.
fn draw_with(app: &mut TapKvmApp, ctx: &egui::Context, frames: usize, mut events: Vec<egui::Event>) -> (String, String) {
    let (mut text, mut cmds) = (String::new(), String::new());
    for _ in 0..frames {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 760.0))),
            focused: true,
            events: std::mem::take(&mut events),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.draw(ui));
        text.clear();
        out.shapes.iter().for_each(|c| collect(&c.shape, &mut text));
        cmds += &format!("{:?}", out.viewport_output.values().flat_map(|v| v.commands.clone()).collect::<Vec<_>>());
        // Nothing paints these frames; the font textures are not needed.
        out.textures_delta.clear();
    }
    (text, cmds)
}

fn playing(encrypted: bool) -> (TapKvmApp, mpsc::UnboundedReceiver<Control>) {
    one_at_a_time();
    isolate();
    fixtures::playing(encrypted)
}

/// D133: a screen that starts in fullscreen, or a touch screen, can always
/// reach the bar and Quit; the bar goes away by itself.
#[test]
fn in_fullscreen_the_bar_with_quit_and_the_status_always_stays() {
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    a.set_fullscreen(true, &ctx);
    let (t, _) = draw(&mut a, &ctx, 2);
    // One bar, nothing twice (D142: the full-screen bar used to sit under the
    // toolbar, with a second Take control and both Fullscreen and Exit).
    for want in ["Exit full screen", "Quit", "Take control"] {
        assert_eq!(t.matches(want).count(), 1, "{want:?} once right after going fullscreen:\n{t}");
    }
    assert!(!t.contains("Full screen"), "no Full screen button while in full screen:\n{t}");
    assert_eq!(t.matches("2 viewers").count(), 1, "one status line:\n{t}");
    assert!(!t.contains("Hides in"), "{t}");
    // A minute later, nobody touching anything (D142): still there.
    let (t, _) = draw_with(&mut a, &ctx, 2, vec![egui::Event::PointerMoved(egui::pos2(400.0, 500.0))]);
    assert!(t.contains("Exit full screen") && t.contains("Quit"), "the bar stays in fullscreen:\n{t}");
    // The toolbar hidden in the View menu: in fullscreen it is still there.
    a.cfg.app.show_toolbar = false;
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("Exit full screen") && t.contains("Quit"), "the way out, toolbar hidden:\n{t}");
    a.perform(Action::LeaveFullscreen, &ctx);
    assert!(!a.fullscreen);
    a.cfg.app.show_toolbar = true;
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("Full screen") && !t.contains("Exit full screen"), "back to the window's toolbar:\n{t}");
}

/// D133: on the unencrypted video link (D62), Take control reconnects
/// encrypted for this session and then takes control; nothing goes out over
/// the plain link, and the saved profile is not changed.
#[test]
fn take_control_on_the_unencrypted_link_reconnects_encrypted_first() {
    let (mut a, _rx) = playing(false);
    let ctx = egui::Context::default();
    a.shared.lock().unwrap().conn.encrypted = Some(false);
    let saved = a.current.clone().unwrap();
    assert!(saved.profile.allow_unencrypted_video);
    a.perform(Action::TakeControl, &ctx);
    assert!(a.take_when_secure, "control waits for the encrypted link");
    assert!(!a.current.as_ref().unwrap().profile.allow_unencrypted_video, "this session stays encrypted");
    let on_disk = ClientConfig::load().unwrap();
    assert!(on_disk.servers.iter().all(|s| s.name != saved.name || s.profile.allow_unencrypted_video), "the saved profile is not changed");
}

/// D133: a full-screen screen watches only until control is taken from the
/// bar, and leaving full screen gives control back.
#[test]
fn control_is_taken_from_the_full_screen_bar_and_given_back_on_leaving() {
    let (mut a, mut rx) = playing(true);
    let ctx = egui::Context::default();
    assert!(!Profile::default().take_control_on_connect, "a screen started at boot only watches");
    a.set_fullscreen(true, &ctx);
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("Take control"), "{t}");
    let _ = sent(&mut rx);
    a.perform(Action::TakeControl, &ctx);
    assert!(sent(&mut rx).contains(&Control::KvmTake));
    // The server says yes, and the next frame sees it (D142: taken here, in full screen).
    a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
    draw(&mut a, &ctx, 1);
    assert!(a.kvm_was_you);
    a.perform(Action::LeaveFullscreen, &ctx);
    assert!(sent(&mut rx).contains(&Control::KvmRelease), "leaving full screen releases control");
    // Not controlling: leaving full screen sends nothing.
    a.shared.lock().unwrap().kvm.as_mut().unwrap().you = false;
    draw(&mut a, &ctx, 1);
    assert!(!a.kvm_was_you);
    a.set_fullscreen(true, &ctx);
    let _ = sent(&mut rx);
    a.perform(Action::LeaveFullscreen, &ctx);
    assert!(!sent(&mut rx).contains(&Control::KvmRelease));
}

fn sent(rx: &mut mpsc::UnboundedReceiver<Control>) -> Vec<Control> {
    let mut v = vec![];
    while let Ok(c) = rx.try_recv() {
        v.push(c);
    }
    v
}

#[test]
fn the_server_list_has_a_menu_bar_a_status_bar_and_every_server() {
    let mut a = app();
    let ctx = egui::Context::default();
    let (t, _) = draw(&mut a, &ctx, 2);
    for menu in ["File", "View", "Control", "Sound", "Help"] {
        assert!(t.contains(menu), "menu {menu} missing:\n{t}");
    }
    for words in [
        "Your servers",
        "Rack DVR",
        "Lab PC",
        "10.0.0.5:443 · signed in as viewer",
        "★ default",
        "Connect",
        "Settings…",
        "On this network",
        "Add by address",
        "2 saved server(s)",
    ] {
        assert!(t.contains(words), "{words:?} missing:\n{t}");
    }
    // An error is a dialog with its reason, and an empty list explains itself.
    a.error = Some("cannot reach server: timed out".into());
    a.cfg.servers.clear();
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("Cannot reach the box") && t.contains("Timed out") && t.contains("None yet."), "{t}");
    a.dialog = None;
    a.cfg.app.show_status_bar = false;
    assert!(!draw(&mut a, &ctx, 2).0.contains("saved server(s)"));
}

#[test]
pub(super) fn every_dialog_draws_and_says_what_it_is_for() {
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    let address = a.cfg.servers[0].address.clone();
    let release_keys = super::actions::here("Ctrl+Alt+R");
    let cases: Vec<(Dialog, Vec<&str>)> = vec![
        (Dialog::About, vec!["TapKVM client", env!("CARGO_PKG_VERSION"), "Settings file", "MIT"]),
        (Dialog::Shortcuts, vec!["Keyboard shortcuts", &release_keys, "Full screen on or off"]),
        (
            Dialog::ConnectionDetails,
            vec![
                "Connection details",
                "Rack DVR",
                "viewer (operator)",
                "Encrypted (TLS, certificate pinned)",
                "AB:AB",
                "1280×720 at 60 fps",
                "absolute mouse",
                "free",
            ],
        ),
        (
            Dialog::preferences(&a.cfg),
            vec![
                "Preferences",
                "Theme",
                "Text and button size",
                "Default server",
                "Snapshots folder",
                "Ask before closing while controlling a source",
                // D144: set in the window, not with a command.
                "Full screen at login",
                "Turn on",
                "Turn off",
                // 1.0.15: the client's own update source, as on the box.
                "Ask GitHub for a newer version",
                "GitHub repository",
                // D170: on by default, and turned off here.
                "Install updates automatically",
            ],
        ),
        (
            Dialog::Server {
                address: address.clone(),
                name: "Rack DVR".into(),
                draft: Profile::default(),
                error: Some("Another server is already called \"x\".".into()),
                tab: 0,
                shown: Default::default(),
            },
            vec![
                "Server settings",
                "Another server is already called",
                "Server",
                "Connection",
                "Picture",
                "Sound",
                "Keyboard and mouse",
                "Diagnostics",
                "Notes",
                "Forget this server…",
            ],
        ),
        (
            Dialog::Server {
                address: address.clone(),
                name: "Rack DVR".into(),
                draft: Profile::default(),
                error: None,
                tab: 1,
                shown: Default::default(),
            },
            vec![
                "Reconnect by itself",
                "Use unencrypted video on the local network",
                "keyboard, mouse and power are not available on such a link",
            ],
        ),
        (
            Dialog::Server {
                address: address.clone(),
                name: "Rack DVR".into(),
                draft: Profile::default(),
                error: None,
                tab: 2,
                shown: Default::default(),
            },
            vec!["Stretch to window", "Smooth the picture", "Start in full screen", "Show statistics"],
        ),
        (
            Dialog::Server {
                address: address.clone(),
                name: "Rack DVR".into(),
                draft: Profile { volume: Some(0.5), ..Default::default() },
                error: None,
                tab: 3,
                shown: Default::default(),
            },
            vec!["Play this server's sound", "Its own volume", "Muted"],
        ),
        (
            Dialog::Server {
                address: address.clone(),
                name: "Rack DVR".into(),
                draft: Profile::default(),
                error: None,
                tab: 4,
                shown: Default::default(),
            },
            vec![
                "Take control as soon as the picture is there",
                "Pointer over the picture",
                "Small cross",
                "Scroll wheel",
                "Ask before a power action",
                "set on the box",
            ],
        ),
        (
            Dialog::Confirm {
                title: "Forget \"Rack DVR\"?".into(),
                text: "Its address…".into(),
                ok: "Forget".into(),
                then: Pending::Forget(address.clone()),
            },
            vec!["Forget \"Rack DVR\"?", "Forget", "Cancel"],
        ),
        (Dialog::TypeText { text: "hello".into() }, vec!["Type text on the source", "5 of 4096 characters", "Type it"]),
        (Dialog::Message { title: "No newer version".into(), text: "newest".into() }, vec!["No newer version", "OK"]),
    ];
    for (d, expect) in cases {
        a.dialog = Some(d);
        let (t, _) = draw(&mut a, &ctx, 3);
        for e in expect {
            assert!(t.contains(e), "{e:?} missing from the dialog:\n{t}");
        }
        assert!(a.dialog.is_some(), "a dialog stays open until it is answered");
    }
}

#[test]
fn the_picture_screen_says_how_the_link_is_protected_and_what_the_mouse_is() {
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    let (t, _) = draw(&mut a, &ctx, 2);
    for words in [
        "⏴ Servers",
        "🖱 Take control",
        "Snapshot",
        "Full screen",
        "Rack DVR · viewer",
        "🔒 Encrypted (TLS, certificate pinned)",
        "1280×720 @ 60",
        "Control free · absolute mouse",
        "2 viewers",
        "volume 100%",
    ] {
        assert!(t.contains(words), "{words:?} missing:\n{t}");
    }
    // The unencrypted local-network link is called what it is.
    let (mut a, _rx) = playing(false);
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("🔓 Unencrypted video on the local network"), "{t}");
    // In control: the toolbar changes, and statistics name the link.
    a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
    a.show_stats = true;
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("Release control") && t.contains("Type clipboard") && t.contains("In control · absolute mouse"), "{t}");
    assert!(t.contains("link     Unencrypted video"), "{t}");
    // Fullscreen keeps the menu bar with the full-screen buttons and the
    // status line (D142); the bottom status bar goes; the picture's notes remain.
    a.fullscreen = true;
    a.audio_ctl.set_muted(true);
    a.show_stats = false; // the statistics box lists the sound state too, on request
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("File") && t.contains("Exit full screen") && t.contains("2 viewers"), "{t}");
    // Muted is said once: by the status line, not again over the picture (D142).
    let muted = |t: &str| t.to_lowercase().matches("muted").count();
    assert_eq!(muted(&t), 1, "muted once in full screen:\n{t}");
    // In a window: once with the status bar, once over the picture without it.
    a.fullscreen = false;
    let (t, _) = draw(&mut a, &ctx, 2);
    assert_eq!(muted(&t), 1, "muted once in a window:\n{t}");
    a.cfg.app.show_status_bar = false;
    let (t, _) = draw(&mut a, &ctx, 2);
    assert!(t.contains("🔇 Muted") && muted(&t) == 1, "the status bar hidden: said over the picture:\n{t}");
    a.cfg.app.show_status_bar = true;
    a.fullscreen = true;
    // No picture: the reason is over the picture.
    a.shared.lock().unwrap().input = Some(tapkvm_proto::InputState::Lost);
    assert!(draw(&mut a, &ctx, 2).0.contains("No HDMI signal"));
    a.shared.lock().unwrap().fatal = Some("disconnected by server: device removed".into());
    assert!(draw(&mut a, &ctx, 2).0.contains("Click to go back to the server list"));
}

#[test]
fn a_relative_mouse_holds_the_pointer_only_while_in_control() {
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    {
        let mut s = a.shared.lock().unwrap();
        let k = s.kvm.as_mut().unwrap();
        k.mode = "relative".into();
        k.you = true;
    }
    let (t, out) = draw(&mut a, &ctx, 2);
    assert!(a.grabbed && a.kvm_in.opts.relative, "pointer held");
    assert!(t.contains("In control · relative mouse"), "{t}");
    assert!(out.contains("CursorGrab(Confined)") && out.contains("CursorVisible(false)"), "{out}");
    // A dialog needs the pointer back; so does the end of control.
    a.dialog = Some(Dialog::Shortcuts);
    draw(&mut a, &ctx, 1);
    assert!(!a.grabbed, "released for the dialog");
    a.dialog = None;
    draw(&mut a, &ctx, 1);
    assert!(a.grabbed);
    a.shared.lock().unwrap().kvm.as_mut().unwrap().you = false;
    let (_, out) = draw(&mut a, &ctx, 1);
    assert!(!a.grabbed);
    assert!(out.contains("CursorGrab(None)") && out.contains("CursorVisible(true)"), "{out}");
    // An absolute mouse never takes the pointer.
    let (mut a, _rx) = playing(true);
    a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
    draw(&mut a, &ctx, 2);
    assert!(!a.grabbed && !a.kvm_in.opts.relative);
}

#[test]
fn actions_do_what_the_menu_says_and_ask_first_where_the_profile_says_so() {
    let (mut a, mut rx) = playing(true);
    let ctx = egui::Context::default();
    // Power and Ctrl+Alt+Del ask first by default; nothing is sent until confirmed.
    a.perform(Action::Power("press"), &ctx);
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { then: Pending::Do(Action::Power("press")), .. })));
    assert!(sent(&mut rx).is_empty());
    a.dialog = None;
    a.perform(Action::Keys(0), &ctx);
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { .. })), "Ctrl+Alt+Del asks");
    a.dialog = None;
    a.perform(Action::Power("wake"), &ctx);
    assert_eq!(sent(&mut rx), vec![Control::Power { action: "wake".into() }], "waking needs no question");
    // With the question switched off in the profile they go straight out.
    a.current.as_mut().unwrap().profile.confirm_power = false;
    a.perform(Action::Keys(0), &ctx);
    let keys = sent(&mut rx);
    assert_eq!(keys.len(), 6, "{keys:?}");
    assert_eq!(keys[0], Control::KvmKey { code: "ControlLeft".into(), down: true });
    assert_eq!(keys[5], Control::KvmKey { code: "ControlLeft".into(), down: false });
    a.perform(Action::Keys(999), &ctx);
    a.perform(Action::TakeControl, &ctx);
    a.perform(Action::ReleaseControl, &ctx);
    a.perform(Action::Macro("Login".into()), &ctx);
    a.perform(Action::Rehome, &ctx);
    a.perform(Action::Keyframe, &ctx);
    assert_eq!(
        sent(&mut rx),
        vec![
            Control::KvmTake,
            Control::KvmRelease,
            Control::KvmMacro { name: "Login".into() },
            Control::KvmRehome,
            Control::RequestKeyframe
        ]
    );
    a.perform(Action::TypeClipboard, &ctx);
    assert!(a.kvm_in.type_next_paste);
    // View and sound.
    a.perform(Action::Stats, &ctx);
    assert!(a.show_stats);
    a.perform(Action::Mute, &ctx);
    assert!(a.audio_ctl.muted());
    a.perform(Action::VolumeUp, &ctx);
    assert!(!a.audio_ctl.muted(), "turning the volume up unmutes");
    a.perform(Action::VolumeDown, &ctx);
    assert!((a.audio_ctl.volume() - 0.9).abs() < 0.01);
    a.perform(Action::Fullscreen, &ctx);
    assert!(a.fullscreen);
    a.perform(Action::LeaveFullscreen, &ctx);
    assert!(!a.fullscreen);
    // A picture size chosen in the menu is the server's from then on, on disk too.
    a.perform(Action::Scale(Scaling::Fill), &ctx);
    assert_eq!(a.current.as_ref().unwrap().profile.scaling, Scaling::Fill);
    let saved = ClientConfig::load().unwrap();
    assert_eq!(saved.servers.iter().find(|s| s.name == "Rack DVR").unwrap().profile.scaling, Scaling::Fill);
    // Windows.
    for (act, want) in [
        (Action::About, "about"),
        (Action::Shortcuts, "keys"),
        (Action::ConnectionDetails, "conn"),
        (Action::Preferences, "prefs"),
        (Action::ServerSettings, "server"),
        (Action::TypeText, "type"),
    ] {
        a.dialog = None;
        a.perform(act, &ctx);
        let got = match &a.dialog {
            Some(Dialog::About) => "about",
            Some(Dialog::Shortcuts) => "keys",
            Some(Dialog::ConnectionDetails) => "conn",
            Some(Dialog::Preferences { .. }) => "prefs",
            Some(Dialog::Server { .. }) => "server",
            Some(Dialog::TypeText { .. }) => "type",
            _ => "none",
        };
        assert_eq!(got, want);
    }
    a.dialog = None;
    a.perform(Action::Disconnect, &ctx);
    assert!(matches!(a.screen, Screen::Servers) && a.current.is_none() && a.out.is_none());
}

#[test]
fn a_servers_settings_are_saved_checked_and_applied_while_connected() {
    let (mut a, _rx) = playing(true);
    let address = a.cfg.servers[0].address.clone();
    let shown = (a.cfg.servers[0].name.clone(), a.cfg.servers[0].profile.clone());
    // A name another server has is refused, and the dialog comes back with the reason.
    a.save_server(&address, "Lab PC", Profile::default(), shown.clone());
    assert!(matches!(&a.dialog, Some(Dialog::Server { error: Some(e), .. }) if e.contains("already called")));
    a.save_server(&address, "  ", Profile::default(), shown.clone());
    assert!(matches!(&a.dialog, Some(Dialog::Server { error: Some(e), .. }) if e.contains("Give the server a name")));
    a.dialog = None;
    let p = Profile {
        show_stats: true,
        volume: Some(0.3),
        muted: Some(true),
        scroll_speed: 99.0,
        invert_scroll: true,
        audio: false,
        ..Default::default()
    };
    a.save_server(&address, "Front desk", p, shown.clone());
    assert!(a.dialog.is_none());
    let cur = a.current.clone().unwrap();
    assert_eq!((cur.name.as_str(), cur.profile.scroll_speed), ("Front desk", 4.0), "renamed; out-of-range values brought back");
    assert!(a.show_stats && a.audio_ctl.muted() && (a.audio_ctl.volume() - 0.3).abs() < 0.01, "applied at once");
    assert!(a.toast.as_ref().is_some_and(|(t, _)| t.contains("next time you connect")), "sound on/off needs a reconnect, and says so");
    assert_eq!(a.cfg.default.as_deref(), Some("Front desk"), "the default follows the rename");
    let saved = ClientConfig::load().unwrap();
    assert!(saved.servers.iter().any(|s| s.name == "Front desk" && s.profile.invert_scroll));
    // The server's own volume is what the volume keys change from now on.
    let ctx = egui::Context::default();
    a.perform(Action::VolumeUp, &ctx);
    a.save_audio_prefs();
    assert_eq!(a.cfg.volume, 1.0, "the app-wide volume is untouched");
    assert!((a.cfg.servers.iter().find(|s| s.name == "Front desk").unwrap().profile.volume.unwrap() - 0.4).abs() < 0.01);
}

#[test]
fn the_profile_can_take_control_by_itself_once_per_connection() {
    let (mut a, mut rx) = playing(true);
    let ctx = egui::Context::default();
    draw(&mut a, &ctx, 3);
    assert!(sent(&mut rx).is_empty(), "not unless the profile says so");
    a.current.as_mut().unwrap().profile.take_control_on_connect = true;
    draw(&mut a, &ctx, 3);
    assert_eq!(sent(&mut rx), vec![Control::KvmTake], "asked once, not every frame");
    // Never while somebody else has it.
    let (mut a, mut rx) = playing(true);
    a.current.as_mut().unwrap().profile.take_control_on_connect = true;
    a.shared.lock().unwrap().kvm.as_mut().unwrap().controller = Some("alice".into());
    draw(&mut a, &ctx, 3);
    assert!(sent(&mut rx).is_empty());
}

#[test]
fn preferences_and_forgetting_a_server_go_through_their_dialogs() {
    let mut a = app();
    let ctx = egui::Context::default();
    super::apply_prefs(&ctx, &crate::config::AppPrefs { theme: Theme::Dark, ui_scale: 1.25, ..Default::default() });
    draw(&mut a, &ctx, 1);
    assert!((ctx.zoom_factor() - 1.25).abs() < 0.001);
    assert_eq!(ctx.options(|o| o.theme_preference), egui::ThemePreference::Dark);
    // Opening a server's settings loads its profile; an unknown address opens nothing.
    a.cfg.servers[1].profile.notes = "second floor".into();
    a.open_server_settings("lab.local:8443");
    assert!(matches!(&a.dialog, Some(Dialog::Server { name, draft, .. }) if name == "Lab PC" && draft.notes == "second floor"));
    a.dialog = None;
    a.open_server_settings("nowhere:1");
    assert!(a.dialog.is_none());
    // Nothing is forgotten until the question is answered.
    a.dialog = Some(Dialog::Confirm {
        title: "Forget?".into(),
        text: String::new(),
        ok: "Forget".into(),
        then: Pending::Forget("lab.local:8443".into()),
    });
    draw(&mut a, &ctx, 2);
    assert_eq!(a.cfg.servers.len(), 2);
}

#[test]
fn quality_and_mouse_type_are_sent_to_the_box() {
    let (mut a, mut rx) = playing(true);
    let ctx = egui::Context::default();
    draw(&mut a, &ctx, 2);
    sent(&mut rx);
    // Quality goes at once: a level, or back to the box's own choice.
    a.perform(Action::Quality(Some(2)), &ctx);
    a.perform(Action::Quality(None), &ctx);
    assert_eq!(
        sent(&mut rx),
        vec![
            Control::Tune { mouse_mode: None, quality: Some("2".into()) },
            Control::Tune { mouse_mode: None, quality: Some("auto".into()) }
        ]
    );
    // The mouse type replugs the mouse for everyone: asked first, whatever the profile says.
    a.current.as_mut().unwrap().profile.confirm_power = false;
    a.perform(Action::MouseMode("relative"), &ctx);
    assert!(sent(&mut rx).is_empty(), "nothing sent before the question is answered");
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { then: Pending::Do(Action::MouseMode("relative")), .. })));
    let (text, _) = draw(&mut a, &ctx, 2);
    assert!(text.contains("Present a relative mouse?") && text.contains("for everyone"), "{text}");
    a.dialog = None;
    a.perform_now(Action::MouseMode("relative"), &ctx);
    assert_eq!(sent(&mut rx), vec![Control::Tune { mouse_mode: Some("relative".into()), quality: None }]);
    // Back to an absolute mouse replugs it too: asked first, in its own words.
    a.perform(Action::MouseMode("absolute"), &ctx);
    assert!(sent(&mut rx).is_empty(), "nothing sent before the question is answered");
    assert!(matches!(&a.dialog, Some(Dialog::Confirm { then: Pending::Do(Action::MouseMode("absolute")), .. })));
    let (text, _) = draw(&mut a, &ctx, 2);
    assert!(text.contains("Present an absolute mouse?") && text.contains("for everyone"), "{text}");
    a.dialog = None;
    a.perform_now(Action::MouseMode("absolute"), &ctx);
    assert_eq!(sent(&mut rx), vec![Control::Tune { mouse_mode: Some("absolute".into()), quality: None }]);
}

#[test]
fn the_boxs_answer_to_a_change_is_shown() {
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    a.shared.lock().unwrap().tune_msg = Some((false, "take control first".into()));
    let (text, _) = draw(&mut a, &ctx, 2);
    assert!(text.contains("Not changed") && text.contains("take control first"), "{text}");
    a.dialog = None;
    a.shared.lock().unwrap().tune_msg = Some((true, "Quality fixed at level 2 for everyone watching.".into()));
    let (text, _) = draw(&mut a, &ctx, 2);
    assert!(a.dialog.is_none(), "a change that worked is a passing note, not a box to click away");
    assert!(text.contains("Quality fixed at level 2"), "{text}");
    assert!(a.shared.lock().unwrap().tune_msg.is_none());
}

#[test]
fn quality_levels_in_words() {
    let l = |bitrate_kbps| tapkvm_proto::QualityLevel { width: 1920, height: 1080, fps: 30, bitrate_kbps };
    assert_eq!(super::level_words(&l(6000)), "1920×1080 at 30 fps, 6 Mbit/s");
    assert_eq!(super::level_words(&l(2500)), "1920×1080 at 30 fps, 2.5 Mbit/s");
    // Connection details name the level in use.
    let (mut a, _rx) = playing(true);
    a.dialog = Some(Dialog::ConnectionDetails);
    let (text, _) = draw(&mut a, &egui::Context::default(), 2);
    assert!(text.contains("level 1 (1280×720 at 60 fps, 4 Mbit/s), chosen by the box"), "{text}");
}

/// 1.0.15: going back to the server list forgets the connection: the Help
/// menu no longer offers "Check for a newer version" (it had no box to ask),
/// and a "take control once it's encrypted" wish doesn't carry over to the
/// next server.
#[test]
fn leaving_a_server_forgets_its_connection() {
    let (mut a, _rx) = playing(false);
    let ctx = egui::Context::default();
    a.take_when_secure = true;
    a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
    a.perform(Action::Disconnect, &ctx);
    let s = a.shared.lock().unwrap();
    assert!(!s.connected, "still 'connected' on the server list");
    assert!(s.kvm.is_none() && s.tune.is_none() && s.level.is_none(), "the old box's control state stayed");
    drop(s);
    assert!(!a.take_when_secure, "the wish to take control carried over to the next server");
}

/// 1.0.15: when the link drops, what the box told this connection about
/// remote control goes too: no "You control" with a captured pointer while
/// "reconnecting", and the next connection starts from what the box says.
/// A reconnect counts as a new connection for "take control on connect".
#[test]
fn a_dropped_link_ends_remote_control_and_a_reconnect_may_take_it_again() {
    let (mut a, mut rx) = playing(true);
    let ctx = egui::Context::default();
    a.current.as_mut().unwrap().profile.take_control_on_connect = true;
    draw(&mut a, &ctx, 2);
    assert_eq!(sent(&mut rx), vec![Control::KvmTake]);
    {
        let mut s = a.shared.lock().unwrap();
        s.kvm.as_mut().unwrap().you = true;
        super::lost(&mut s, "no data from server for 20 s".into(), std::time::Duration::from_secs(2));
        assert!(!s.connected && s.kvm.is_none() && s.tune.is_none() && s.input.is_none() && s.hint.is_none());
        assert!(s.connection.contains("retrying in 2 s"), "{}", s.connection);
    }
    draw(&mut a, &ctx, 2);
    assert!(sent(&mut rx).is_empty(), "nothing to take while disconnected");
    // The box takes us back: it gave up our control when the link dropped.
    {
        let mut s = a.shared.lock().unwrap();
        super::joined(&mut s, "Rack DVR · viewer".into());
        s.kvm = Some(super::KvmView { available: true, mode: "absolute".into(), ..Default::default() });
    }
    draw(&mut a, &ctx, 2);
    assert_eq!(sent(&mut rx), vec![Control::KvmTake], "take control on connect, again after the reconnect");
}

/// 1.0.15: a dialog that opens by itself while a key is held (the box's
/// "Not changed" answer, the update notice) stopped the client's input, so
/// the key-up never went and the key stayed down on the source. Opening a
/// dialog while in control lets go of everything first.
#[test]
fn a_dialog_while_in_control_lets_go_of_held_keys() {
    let (mut a, mut rx) = playing(true);
    let ctx = egui::Context::default();
    a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
    draw(&mut a, &ctx, 2);
    let _ = sent(&mut rx);
    let down = egui::Event::Key {
        key: egui::Key::A,
        physical_key: Some(egui::Key::A),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    draw_with(&mut a, &ctx, 1, vec![down]);
    assert!(sent(&mut rx).iter().any(|c| matches!(c, Control::KvmKey { down: true, .. })), "the key went down");
    a.dialog = Some(Dialog::About);
    draw(&mut a, &ctx, 1);
    assert!(sent(&mut rx).contains(&Control::KvmKeysUp), "the held key was let go");
}

/// 1.0.15: Help → Check for a newer version while the box is getting this
/// client's build from its release says so, and when to look again.
#[test]
fn the_box_fetching_a_build_is_said_so() {
    let (mut a, _rx) = playing(true);
    a.update_asked = true;
    let info: crate::update::UpdateInfo = serde_json::from_value(serde_json::json!({"available": false, "fetching": true})).unwrap();
    a.results_tx.send(super::AsyncResult::Update(rack(), Ok(Some(info)))).unwrap();
    a.poll_results();
    match &a.dialog {
        Some(Dialog::Message { title, text }) => {
            assert_eq!(title, "Getting the newer version");
            assert!(text.contains("from its release") && text.contains("in a minute"), "{text}");
        }
        _ => panic!("no message"),
    }
    assert!(a.update_notice.is_none(), "not an update to install yet");
}

/// D144: an update found is installed from the window (no command
/// line): Help → Install update, then Restart; a package install is told the
/// package manager's command.
#[test]
fn an_update_is_installed_from_the_window_and_restarts_it() {
    use crate::update::Outcome;
    let (mut a, _rx) = playing(true);
    // Install updates automatically off: as before 1.2.0, a notice and Help → Install update.
    a.cfg.app.install_updates = false;
    a.install_kind = Some(crate::auto_update::InstallKind::InPlace);
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer("99.0.0"))))).unwrap();
    a.poll_results();
    assert_eq!(a.update_notice.as_deref(), Some("Update 99.0.0 available on GitHub (o/tapkvm): Help → Install update"));
    assert!(a.update_offer.is_some(), "the offer is kept for Install update");
    let ctx = egui::Context::default();
    a.dialog = None;
    a.perform_now(Action::InstallUpdate, &ctx);
    assert!(a.installing, "installing");
    a.perform_now(Action::InstallUpdate, &ctx); // a second click while installing starts nothing more
    // The tests never reach GitHub: the install ends with why, and nothing changes.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while a.installing && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
        a.poll_results();
    }
    assert!(!a.installing, "the install ended");
    match &a.dialog {
        Some(Dialog::Message { title, .. }) => assert_eq!(title, "Update not installed"),
        _ => panic!("no answer to the failed install"),
    }
    assert!(a.update_offer.is_some(), "a failed install keeps the offer");
    // D170: installed after a click: the stream is closed and the new version started.
    a.install_asked = true;
    a.results_tx.send(super::AsyncResult::Installed(Ok(Outcome::Restart { version: "99.0.0".into() }))).unwrap();
    a.poll_results();
    assert!(!a.installing);
    draw(&mut a, &ctx, 1);
    assert!(a.relaunched, "the new version was started");
    assert!(a.current.is_none() && a.out.is_none(), "the stream was closed first");
    a.install_asked = true;
    a.results_tx.send(super::AsyncResult::Installed(Ok(Outcome::UsePackageManager { manager: "apt", version: "99.0.0".into() }))).unwrap();
    a.poll_results();
    match &a.dialog {
        Some(Dialog::Message { text, .. }) => {
            assert!(text.contains("apt") && text.contains("tapkvm-client") && text.contains("99.0.0"), "{text}")
        }
        _ => panic!("no package manager message"),
    }
    a.install_asked = true;
    a.update_done = None;
    a.results_tx
        .send(super::AsyncResult::Installed(Ok(Outcome::Package {
            path: "/home/u/Downloads/p.deb".into(),
            command: "sudo apt install /home/u/Downloads/p.deb".into(),
            version: "99.0.0".into(),
        })))
        .unwrap();
    a.poll_results();
    match &a.dialog {
        Some(Dialog::Message { text, .. }) => assert!(text.contains("sudo apt install /home/u/Downloads/p.deb"), "{text}"),
        _ => panic!("no command"),
    }
}

/// D144: recording is in the window (no command line): Record starts a
/// recording of the stream being shown, into the folder from Preferences,
/// and stops it again; the status bar says it is recording; leaving the box
/// ends it; with no box there is nothing to record.
#[test]
fn recording_is_started_and_stopped_from_the_window() {
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    let dir = std::env::temp_dir().join(format!("tapkvm-ui-rec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    a.cfg.app.snapshot_dir = dir.display().to_string();
    a.perform_now(Action::Record, &ctx);
    assert!(a.shared.lock().unwrap().recorder.is_some(), "recording");
    let (text, _) = draw(&mut a, &ctx, 2);
    assert!(text.contains("Recording") && text.contains("Stop recording"), "{text}");
    // What the stream brings while recording.
    if let Some(r) = a.shared.lock().unwrap().recorder.as_mut() {
        r.video(true, false, 1_000, tapkvm_proto::samples::COLOURS[4].data).unwrap();
        r.audio(2_000, &[0xfc, 0, 0]).unwrap();
    }
    a.perform_now(Action::Record, &ctx);
    assert!(a.shared.lock().unwrap().recorder.is_none(), "stopped");
    let toast = a.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert!(toast.starts_with("Recording saved: ") && toast.ends_with(".mkv"), "{toast}");
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    let video = files.iter().find(|p| p.extension().is_some_and(|e| e == "mkv")).expect("the video file");
    assert_eq!(files.len(), 1, "picture and sound in one file");
    let data = std::fs::read(video).unwrap();
    assert!(data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) && data.windows(6).any(|w| w == b"A_OPUS"), "Matroska with sound");
    assert!(video.file_name().unwrap().to_string_lossy().starts_with("tapkvm-"), "{}", video.display());
    // Disconnecting ends a recording and keeps it.
    a.perform_now(Action::Record, &ctx);
    if let Some(r) = a.shared.lock().unwrap().recorder.as_mut() {
        r.video(true, false, 1_000, tapkvm_proto::samples::COLOURS[4].data).unwrap();
    }
    a.perform_now(Action::Disconnect, &ctx);
    let toast = a.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert!(toast.starts_with("Recording saved: ") && toast.ends_with(" (no sound came)"), "kept on disconnect: {toast}");
    // A recording that got no picture says so, and leaves no empty file.
    let (mut a, _rx) = playing(true);
    a.cfg.app.snapshot_dir = dir.display().to_string();
    let before = std::fs::read_dir(&dir).unwrap().count();
    a.perform_now(Action::Record, &ctx);
    a.perform_now(Action::Record, &ctx);
    assert!(matches!(&a.dialog, Some(Dialog::Message { text, .. }) if text.contains("No picture came")));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before);
    a.dialog = None;
    a.perform_now(Action::Disconnect, &ctx);
    // Nothing to record without a box.
    a.perform_now(Action::Record, &ctx);
    assert!(a.shared.lock().unwrap().recorder.is_none());
    assert!(a.toast.as_ref().is_some_and(|t| t.0 == "Connect to a box to record it"), "{:?}", a.toast);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 1.0.15: the box had nothing newer, GitHub has: said, with how to get it.
#[test]
fn a_newer_release_on_github_is_announced() {
    let (mut a, _rx) = playing(true);
    a.cfg.app.install_updates = false;
    let offer = crate::github_update::Offer {
        version: "1.0.15".into(),
        repo: "o/tapkvm".into(),
        tag: "v1.0.15".into(),
        asset: "tapkvm-viewer-1.0.15-linux-aarch64.tar.gz".into(),
        kind: crate::github_update::Kind::Program { entry: "x".into() },
    };
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(offer)))).unwrap();
    a.poll_results();
    assert_eq!(a.update_notice.as_deref(), Some("Update 1.0.15 available on GitHub (o/tapkvm): Help → Install update"));
}

/// The box that offers an update in these tests: nothing listens there.
fn rack() -> Box<crate::config::ServerEntry> {
    Box::new(fixtures::server("Rack DVR", "127.0.0.1:9"))
}

/// The answer of a box that offers `version` of the program.
fn box_offer(version: &str) -> super::AsyncResult {
    let info = serde_json::json!({
        "available": true, "version": version, "size": 10, "sha256": "00".repeat(32), "url": "/api/client/download/x"});
    super::AsyncResult::Update(rack(), Ok(Some(serde_json::from_value(info).unwrap())))
}

const BOX_NOTICE: &str = "\"Rack DVR\" offers version 99.0.0 (signature not checked): Help → Install update";

/// A box offer is a notice, also with automatic installs on and also after Help →
/// Check for a newer version. Help → Install update asks: the question names the
/// box and says that the signature is not checked. Cancel installs nothing.
#[test]
fn a_box_offer_is_a_notice_and_the_question_names_the_box() {
    use crate::auto_update::InstallKind;
    let ctx = egui::Context::default();
    for asked in [false, true] {
        let (mut a, _rx) = playing(true);
        a.install_kind = Some(InstallKind::InPlace);
        a.update_asked = asked;
        a.results_tx.send(box_offer("99.0.0")).unwrap();
        a.poll_results();
        assert_eq!(a.install_wanted, None, "asked {asked}");
        draw(&mut a, &ctx, 1);
        assert!(!a.installing, "asked {asked}: installed by itself");
        assert_eq!(a.update_notice.as_deref(), Some(BOX_NOTICE));
        a.perform_now(Action::InstallUpdate, &ctx);
        assert!(!a.installing, "a question first");
        let (text, _) = draw(&mut a, &ctx, 2);
        for want in [
            "Install the program from \"Rack DVR\"?",
            "127.0.0.1:9",
            "does not check the release signature",
            "Install from \"Rack DVR\"",
            "Cancel",
        ] {
            assert!(text.contains(want), "{want:?} in:\n{text}");
        }
    }
    // A copy from a package takes no program from a box: how to update it, no question.
    let (mut a, _rx) = playing(true);
    a.install_kind = Some(InstallKind::Package("apt"));
    a.results_tx.send(box_offer("99.0.0")).unwrap();
    a.poll_results();
    a.perform_now(Action::InstallUpdate, &ctx);
    assert!(!a.installing);
    assert!(matches!(&a.dialog, Some(Dialog::Message { title, .. }) if title == "Update with the package manager"));
}

/// A signed release found (or installed and waiting for a restart) stays: a box
/// that offers another version does not take its place.
#[test]
fn a_box_offer_never_replaces_the_signed_release() {
    use crate::auto_update::InstallKind;
    use crate::update::Outcome;
    let ctx = egui::Context::default();
    let (mut a, _rx) = playing(true);
    a.cfg.app.install_updates = false;
    a.install_kind = Some(InstallKind::InPlace);
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer("1.9.0"))))).unwrap();
    a.results_tx.send(box_offer("99.0.0")).unwrap();
    a.poll_results();
    assert!(matches!(&a.update_offer, Some(super::UpdateOffer::Github(o)) if o.version == "1.9.0"), "the signed release is kept");
    assert!(a.update_notice.as_deref().is_some_and(|n| n.contains("1.9.0")), "{:?}", a.update_notice);
    // Found by an automatic check: the release is the one installed.
    let (mut a, _rx) = playing(true);
    a.install_kind = Some(InstallKind::InPlace);
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer("1.9.0"))))).unwrap();
    a.results_tx.send(box_offer("99.0.0")).unwrap();
    a.poll_results();
    assert_eq!(a.install_wanted, Some(false));
    assert!(matches!(&a.update_offer, Some(super::UpdateOffer::Github(_))), "not the program of the box");
    // Installed, waiting for Restart now: the bar keeps its button, which opens the notice.
    let (mut a, _rx) = playing(true);
    a.install_kind = Some(InstallKind::InPlace);
    a.results_tx.send(super::AsyncResult::Installed(Ok(Outcome::Restart { version: "1.9.0".into() }))).unwrap();
    a.results_tx.send(box_offer("99.0.0")).unwrap();
    a.poll_results();
    let text = notice_from_the_bar(&mut a, &ctx);
    assert!(text.contains("Version 1.9.0 is installed") && text.contains("Restart now") && !text.contains("99.0.0"), "{text}");
}

/// The message that the settings file could not be read (or another error in the
/// window) is not lost to a restart by itself: the notice offers Restart now.
#[test]
fn a_restart_by_itself_waits_while_the_window_shows_an_error() {
    use crate::update::Outcome;
    let mut a = app();
    let ctx = egui::Context::default();
    a.error = Some("The settings file could not be read".into());
    a.results_tx.send(super::AsyncResult::Installed(Ok(Outcome::Restart { version: "99.0.0".into() }))).unwrap();
    a.poll_results();
    let (text, _) = draw(&mut a, &ctx, 2);
    assert!(!a.relaunched, "the message was lost to a restart");
    assert!(text.contains("The settings file could not be read") && text.contains("Restart now"), "{text}");
}

fn github_offer(version: &str) -> crate::github_update::Offer {
    crate::github_update::Offer {
        version: version.into(),
        repo: "o/tapkvm".into(),
        tag: format!("v{version}"),
        asset: format!("tapkvm-client-{version}-linux-x86_64.tar.gz"),
        kind: crate::github_update::Kind::Program { entry: "x".into() },
    }
}

/// D170: with Install updates automatically on (the default), an update found
/// is installed with no click. The tests never reach GitHub, so this install
/// fails: the notice says why, and Help → Install update stays.
#[test]
fn an_update_found_is_installed_by_itself() {
    use crate::auto_update::InstallKind;
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    assert!(a.cfg.app.install_updates, "on by default");
    a.install_kind = Some(InstallKind::InPlace);
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer("99.0.0"))))).unwrap();
    a.poll_results();
    assert_eq!(a.install_wanted, Some(false), "installed in the background, not asked");
    draw(&mut a, &ctx, 1);
    assert!(a.installing, "the install started by itself");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while a.installing && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
        a.poll_results();
    }
    assert!(!a.installing);
    assert!(a.dialog.is_none(), "a background install opens no dialog");
    let n = a.update_notice.clone().unwrap_or_default();
    assert!(n.starts_with("Update not installed: ") && n.contains("Help → Install update"), "{n}");
    assert!(a.update_offer.is_some(), "Help → Install update can try again");
    // A copy from a package gets no program from the box: said only.
    let (mut a, _rx) = playing(true);
    a.install_kind = Some(InstallKind::Package("apt"));
    a.results_tx.send(box_offer("99.0.0")).unwrap();
    a.poll_results();
    assert_eq!(a.install_wanted, None);
    assert_eq!(a.update_notice.as_deref(), Some(BOX_NOTICE));
}

/// D170: a background install never closes a stream: the notice offers
/// Restart now, which closes the stream and starts the new version. The same
/// version is not installed again in this run.
#[test]
fn a_background_install_waits_for_restart_now_while_a_stream_is_open() {
    use crate::update::Outcome;
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    a.install_kind = Some(crate::auto_update::InstallKind::InPlace);
    a.results_tx.send(super::AsyncResult::Installed(Ok(Outcome::Restart { version: "99.0.0".into() }))).unwrap();
    a.poll_results();
    let text = notice_from_the_bar(&mut a, &ctx);
    assert!(!a.relaunched, "the stream stays open");
    assert!(a.current.is_some());
    assert!(text.contains("Version 99.0.0 is installed. It runs from the next start.") && text.contains("Restart now"), "{text}");
    // Found again by the next check: nothing is done twice.
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer("99.0.0"))))).unwrap();
    a.poll_results();
    assert_eq!(a.install_wanted, None, "not installed twice");
    // Restart now (Help → Install update does the same).
    a.perform_now(Action::InstallUpdate, &ctx);
    assert!(a.relaunched && a.current.is_none(), "restarted, the stream closed first");
}

/// The person asked for the update, and the install took a long time (up to an hour with the
/// service of a package). Control or a recording that began meanwhile is not ended: the
/// notice offers Restart now. A stream alone is closed, as the person asked.
#[test]
fn an_update_asked_for_does_not_end_control_or_a_recording() {
    let installed = |use_it: fn(&mut TapKvmApp)| {
        let (mut a, rx) = playing(true);
        let ctx = egui::Context::default();
        (a.installing, a.install_asked) = (true, true);
        use_it(&mut a);
        a.results_tx.send(super::AsyncResult::Installed(Ok(crate::update::Outcome::Restart { version: "99.0.0".into() }))).unwrap();
        draw(&mut a, &ctx, 2);
        (a, rx, ctx)
    };
    let control: fn(&mut TapKvmApp) = |a| a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true;
    let recording: fn(&mut TapKvmApp) = |a| {
        let d = crate::fake_server::tmp("asked-rec");
        a.shared.lock().unwrap().recorder = Some(tapkvm_proto::record::Recorder::start(&d, "x", "test", true).unwrap());
    };
    for use_it in [control, recording] {
        let (mut a, _rx, ctx) = installed(use_it);
        assert!(!a.relaunched && a.current.is_some());
        assert!(a.update_notice.as_deref().is_some_and(|n| n.contains("Version 99.0.0 is installed")), "{:?}", a.update_notice);
        assert_eq!(a.update_button(), "Restart now");
        // The click itself starts it at once.
        a.perform_now(Action::InstallUpdate, &ctx);
        assert!(a.relaunched && a.current.is_none());
    }
    let (a, ..) = installed(|_| {});
    assert!(a.relaunched && a.current.is_none());
    // The last step of a package ends nothing: its dialog shows.
    let (mut a, _rx) = playing(true);
    control(&mut a);
    let step =
        crate::update::Outcome::Package { path: "x.deb".into(), command: "sudo apt install ./x.deb".into(), version: "99.0.0".into() };
    a.installed(Ok(step), true);
    assert!(a.dialog.is_some());
}

/// D170: with nothing going on in the window (no stream, no dialog, nothing
/// typed), a background install starts the new version by itself.
#[test]
fn a_background_install_restarts_an_idle_window() {
    use crate::update::Outcome;
    let mut a = app();
    let ctx = egui::Context::default();
    a.results_tx.send(super::AsyncResult::Installed(Ok(Outcome::Restart { version: "99.0.0".into() }))).unwrap();
    a.poll_results();
    draw(&mut a, &ctx, 1);
    assert!(a.relaunched);
    // Something typed in the window: a notice instead.
    let mut a = app();
    a.address = "10.0.0.9".into();
    a.results_tx.send(super::AsyncResult::Installed(Ok(Outcome::Restart { version: "99.0.0".into() }))).unwrap();
    a.poll_results();
    let (text, _) = draw(&mut a, &ctx, 2);
    assert!(!a.relaunched);
    assert!(text.contains("Restart now") && text.contains("99.0.0"), "{text}");
}

/// A display with an update installed in the background, one frame drawn.
fn updated(display: bool) -> (TapKvmApp, mpsc::UnboundedReceiver<Control>, egui::Context) {
    let (mut a, rx) = playing(true);
    let ctx = egui::Context::default();
    a.launch.display = display;
    a.fullscreen = display;
    a.results_tx.send(super::AsyncResult::Installed(Ok(crate::update::Outcome::Restart { version: "99.0.0".into() }))).unwrap();
    draw(&mut a, &ctx, 1);
    (a, rx, ctx)
}

fn ago(secs: u64) -> std::time::Instant {
    std::time::Instant::now() - std::time::Duration::from_secs(secs)
}

/// D198: a full-screen display has nobody who clicks: a short notice, then the new version.
#[test]
fn a_full_screen_display_restarts_by_itself_after_a_notice() {
    let (mut a, _rx, ctx) = updated(true);
    let (text, _) = draw(&mut a, &ctx, 1);
    assert!(!a.relaunched && text.contains("Version 99.0.0 is installed. The client starts again in 10 seconds."), "{text}");
    a.restart_at = Some(ago(0));
    draw(&mut a, &ctx, 1);
    assert!(a.relaunched && a.current.is_none());
    // Control, a recording or a dialog that starts during the notice stops it.
    let blocks: [fn(&mut TapKvmApp); 3] = [
        |a| a.shared.lock().unwrap().kvm.as_mut().unwrap().you = true,
        |a| {
            let d = crate::fake_server::tmp("restart-rec");
            a.shared.lock().unwrap().recorder = Some(tapkvm_proto::record::Recorder::start(&d, "x", "test", true).unwrap());
        },
        |a| a.dialog = Some(Dialog::TypeText { text: "x".into() }),
    ];
    for block in blocks {
        let (mut a, _rx, ctx) = updated(true);
        a.restart_at = Some(ago(0));
        a.last_touch = ago(3600);
        block(&mut a);
        draw(&mut a, &ctx, 2);
        assert!(!a.relaunched && a.restart_at.is_none());
        // Free again: a new notice first.
        a.dialog = None;
        let mut s = a.shared.lock().unwrap();
        s.recorder = None;
        s.kvm.as_mut().unwrap().you = false;
        drop(s);
        draw(&mut a, &ctx, 1);
        assert!(!a.relaunched && a.restart_at.is_some());
    }
    // A display that a person took out of full screen is a normal window.
    let (mut a, _rx, ctx) = updated(true);
    a.fullscreen = false;
    a.restart_at = None;
    draw(&mut a, &ctx, 1);
    assert!(a.restart_at.is_none() && !a.relaunched);
}

/// D198: a normal window that plays starts the new version after 10 minutes without
/// keyboard, mouse or touch.
#[test]
fn a_window_that_plays_restarts_after_ten_minutes_without_use() {
    let (mut a, _rx, ctx) = updated(false);
    a.last_touch = ago(9 * 60);
    draw(&mut a, &ctx, 1);
    assert!(!a.relaunched);
    a.last_touch = ago(10 * 60);
    draw_with(&mut a, &ctx, 1, vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))]);
    assert!(!a.relaunched, "the mouse moved");
    a.last_touch = ago(10 * 60);
    a.cfg.app.install_updates = false;
    draw(&mut a, &ctx, 1);
    assert!(!a.relaunched, "turned off in Preferences");
    a.cfg.app.install_updates = true;
    draw(&mut a, &ctx, 1);
    assert!(a.relaunched && a.current.is_none());
}

/// D198: the new program gets the box and the look of this window.
#[test]
fn the_new_version_gets_the_box_and_the_window() {
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    a.fullscreen = true;
    let args = a.handover(&ctx).args(a.launch.display);
    assert_eq!((args[0].as_str(), args.len()), ("--resume-window", 3), "{args:?}");
    let r = super::Resume::parse(&args[1]).unwrap();
    assert!(r.fullscreen && r.playing && r.size.is_none(), "{r:?}");
    assert_eq!(a.cfg.find(Some(&args[2])).unwrap().name, a.current.as_ref().unwrap().name);
    // The list, in a window with a place. The size is in points without the scale of Preferences.
    let mut a = app();
    ctx.set_zoom_factor(2.0);
    let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(500.0, 300.0));
    let mut input = egui::RawInput::default();
    let v = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    (v.inner_rect, v.outer_rect, v.maximized) = (Some(rect), Some(rect), Some(true));
    let mut args = vec![];
    ctx.run_ui(input, |_| args = a.handover(&ctx).args(a.launch.display)).textures_delta.clear();
    assert_eq!(args.len(), 2, "no box: {args:?}");
    let r = super::Resume::parse(&args[1]).unwrap();
    assert!(r.maximized && !r.fullscreen && !r.playing);
    assert!(r.size.is_some() && r.pos.is_some());
    // A display is started as one.
    a.launch.display = true;
    assert_eq!(a.handover(&ctx).args(a.launch.display)[0], "--fullscreen");
    for bad in ["", "{}", r#"{"size":[1e9,-5],"pos":null,"maximized":false,"fullscreen":false,"playing":true}"#] {
        assert!(super::Resume::parse(bad).is_none_or(|r| r.size.is_none()), "{bad}");
    }
}

/// D198: the service starts its own fixed command. The box and the window go over in a file,
/// which counts one time and for a minute.
#[test]
fn under_a_service_the_next_start_gets_the_box_and_the_window() {
    lock_settings();
    let p = super::Handover::path();
    let restart = |change: fn(&mut TapKvmApp)| {
        let (mut a, _rx, ctx) = updated(true);
        a.launch.kept = true;
        change(&mut a);
        a.perform_now(Action::InstallUpdate, &ctx);
        assert!(a.relaunched);
        a
    };
    // Another box than the one of the service, and full screen left.
    let a = restart(|a| {
        a.current = Some(a.cfg.servers[1].clone());
        a.fullscreen = false;
    });
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&p).unwrap().permissions()) & 0o777, 0o600);
    let h = super::Handover::take(&p).expect("handed over");
    assert_eq!(h.server.as_deref(), Some(a.cfg.servers[1].host_port().as_str()));
    assert!(h.resume.playing && !h.resume.fullscreen);
    assert!(super::Handover::take(&p).is_none() && !p.exists(), "one time only");
    // The list.
    restart(|a| {
        a.current = None;
        a.screen = Screen::Servers;
    });
    let h = super::Handover::take(&p).expect("handed over");
    assert!(h.server.is_none() && !h.resume.playing && h.resume.fullscreen);
    // Too old: the computer was off, or the service was stopped meanwhile.
    restart(|_| {});
    std::fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(90))
        .unwrap();
    assert!(super::Handover::take(&p).is_none() && !p.exists());
    // Without a service, the arguments carry it.
    let (mut a, _rx, ctx) = updated(false);
    a.perform_now(Action::InstallUpdate, &ctx);
    assert!(a.relaunched && !p.exists());
}

/// D198: under the full-screen service the client starts nothing itself: it ends with
/// the exit code of a restart.
#[test]
fn under_the_full_screen_service_the_launcher_starts_the_new_version() {
    for kept in [true, false] {
        let (mut a, _rx, ctx) = updated(true);
        a.launch.kept = kept;
        a.perform_now(Action::InstallUpdate, &ctx);
        assert!(a.relaunched && a.quit_confirmed);
        assert_eq!(a.launch.restart.load(std::sync::atomic::Ordering::Relaxed), kept);
    }
}

/// D198: an update that did not stay (the old version came back) is offered, not installed
/// by itself again. A click installs it.
#[test]
fn an_update_that_failed_is_not_installed_by_itself_again() {
    for (version, wanted) in [("99.0.0", None), ("99.0.1", Some(false))] {
        let (mut a, _rx) = playing(true);
        a.install_kind = Some(crate::auto_update::InstallKind::InPlace);
        a.update_failed = Some("99.0.0".into());
        a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer(version))))).unwrap();
        a.poll_results();
        assert_eq!(a.install_wanted, wanted, "{version}");
    }
    let (mut a, _rx) = playing(true);
    a.update_failed = Some("99.0.0".into());
    a.update_asked = true;
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer("99.0.0"))))).unwrap();
    a.poll_results();
    assert_eq!(a.install_wanted, Some(true));
}

/// A page proxy of this program, for a box that nobody asks.
pub(super) fn some_page(a: &TapKvmApp) -> tapkvm_reach::page::PageProxy {
    let (pinned, _) = crate::tls::client_config(Some(&"ab".repeat(32)));
    let way = tapkvm_reach::route::Way::Private;
    a.rt.block_on(tapkvm_reach::page::PageProxy::start("192.0.2.50:443", pinned, "s".into(), way)).unwrap()
}

/// The browser uses the admin page through this program: a restart by itself would cut it.
#[test]
fn an_admin_page_in_use_or_asked_for_stops_a_restart_by_itself() {
    let mut a = app();
    assert!(a.idle());
    a.page_opening = true;
    assert!(!a.idle(), "the page is asked for");
    a.page_opening = false;
    a.admin_page = Some(("10.0.0.5:443".into(), some_page(&a)));
    assert!(!a.idle(), "the page is open");
}

/// A very low window has less room than the hint wants: no crash, and the picture keeps
/// half of the room.
#[test]
fn a_long_hint_in_a_very_low_window_is_cut() {
    for high in [40.0, 90.0, 110.0, 130.0, 200.0] {
        let (mut a, _rx) = playing(true);
        {
            let mut s = a.shared.lock().unwrap();
            s.input = Some(tapkvm_proto::InputState::Locked);
            s.hint = Some("The source sends a black picture. ".repeat(40));
        }
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, high))),
                focused: true,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| a.draw(ui));
            out.textures_delta.clear();
        }
    }
}

/// The update is told once: by the dialog, not by the short message too.
#[test]
fn an_update_in_the_list_is_told_once() {
    let mut a = app();
    a.cfg.app.install_updates = false;
    a.results_tx.send(super::AsyncResult::Github(Ok(Some(github_offer("99.0.0"))))).unwrap();
    a.poll_results();
    draw(&mut a, &egui::Context::default(), 2);
    assert!(matches!(a.dialog, Some(super::dialogs::Dialog::Update)));
    assert!(a.toast.is_none(), "{:?}", a.toast);
}

#[test]
fn a_settings_file_error_on_the_sign_in_page_has_its_own_title() {
    let w = |e, s| super::dialogs::error_words(e, s).0;
    assert_eq!(w("could not save: No space left on device", true), "Settings file");
    assert_eq!(w("wrong password", true), "Could not sign in");
}

/// D170: a package or a Mac disk image is downloaded by itself; the notice
/// says so, and Last step (or Help → Install update) shows the one step left.
#[test]
fn a_package_downloaded_by_itself_shows_the_last_step() {
    use crate::update::Outcome;
    let (mut a, _rx) = playing(true);
    let ctx = egui::Context::default();
    a.results_tx
        .send(super::AsyncResult::Installed(Ok(Outcome::Package {
            path: "/home/u/Downloads/p.deb".into(),
            command: "sudo apt install /home/u/Downloads/p.deb".into(),
            version: "99.0.0".into(),
        })))
        .unwrap();
    a.poll_results();
    assert!(a.dialog.is_none(), "no dialog in the background");
    let text = notice_from_the_bar(&mut a, &ctx);
    assert!(text.contains("Version 99.0.0 is downloaded") && text.contains("Last step"), "{text}");
    a.perform_now(Action::InstallUpdate, &ctx);
    match &a.dialog {
        Some(Dialog::Message { text, .. }) => assert!(text.contains("sudo apt install /home/u/Downloads/p.deb"), "{text}"),
        _ => panic!("no last step"),
    }
    assert!(!a.relaunched, "a package is never restarted by the client");
}

/// Every symbol in the client's own texts is in the fonts that egui brings along. Windows, macOS
/// and Linux then draw the same symbols (1.3.0: egui 0.38 took them from the computer's own fonts,
/// and Windows showed some as another sign or an empty box).
#[test]
fn every_symbol_in_the_texts_has_a_glyph() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![dir.join("gui.rs"), dir.join("update.rs"), dir.join("net.rs"), dir.join("config.rs")];
    files.extend(std::fs::read_dir(dir.join("gui")).unwrap().map(|e| e.unwrap().path()).filter(|p| !p.ends_with("ui_tests.rs")));
    let ctx = egui::Context::default();
    super::bundled_fonts(&ctx);
    ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    let mut missing = std::collections::BTreeMap::new();
    for f in &files {
        for (i, line) in std::fs::read_to_string(f).unwrap().lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for c in code.chars().filter(|c| !c.is_ascii()) {
                let known = ctx.fonts_mut(|x| x.has_glyph(&egui::FontId::proportional(14.0), c));
                if !known {
                    missing.entry(c).or_insert_with(Vec::new).push(format!("{}:{}", f.file_name().unwrap().to_string_lossy(), i + 1));
                }
            }
        }
    }
    assert!(missing.is_empty(), "no glyph for {missing:?}");
}
