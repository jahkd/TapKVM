//! A mock of the Android client's screens in the touch theme (android/DESIGN.md):
//! the box list with a drawer, and a box's screen with the top bar, the
//! control bar, the keyboard bar and the sheets that hold the desktop menus
//! (File, View, Control, Sound, Help) with the same entries. Sample data, no
//! network: the real app calls the desktop client's own `Action`s here.

use crate::touch_theme::{self, Palette, Status, TOUCH};
use eframe::egui::{self, Align2, Color32, CornerRadius, Id, Order, Pos2, Rect, RichText, Sense, Stroke, TextStyle, Vec2};
use std::collections::BTreeSet;
use tapkvm_proto::Control;

/// The keys a phone keyboard has no key for (desktop: `kvm_input::SPECIAL_KEYS`).
#[path = "../../crates/tapkvm-client/src/kvm_input.rs"]
#[allow(dead_code)]
mod kvm_input;

/// The desktop client's certificate code (first contact shows the fingerprint; later ones pin it).
#[path = "../../crates/tapkvm-client/src/tls.rs"]
#[allow(dead_code, deprecated)]
pub(crate) mod tls;

/// The desktop's first contact (`net::info`): the box's name and the
/// certificate it presented, accepting any certificate this once.
fn first_contact(address: &str) -> Result<(String, u32, String, String), String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    rt.block_on(async {
        let (cfg, seen) = tls::client_config(None);
        let c = reqwest::Client::builder()
            .tls_backend_preconfigured((*cfg).clone())
            .timeout(std::time::Duration::from_secs(10))
            .connect_timeout(std::time::Duration::from_secs(8))
            .build()
            .map_err(|e| e.to_string())?;
        let host = live::host_port(address);
        let r = c.get(format!("https://{host}/api/info")).send().await.map_err(|e| format!("{e:#}"))?;
        let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
        let fp = seen.lock().unwrap().clone().unwrap_or_default();
        Ok((
            v["name"].as_str().unwrap_or("tapkvm").to_string(),
            v["protocol"].as_u64().unwrap_or(0) as u32,
            fp,
            v["fingerprint"].as_str().unwrap_or("").to_string(),
        ))
    })
}

#[path = "live.rs"]
mod live;

#[path = "pairing.rs"]
pub mod pairing;

#[path = "scan.rs"]
pub mod scan;

#[cfg(test)]
#[path = "mock_tests.rs"]
mod tests;

/// The keyboard bar's height: the typing field's row and the keys' row.
const KEYBOARD_BAR: f32 = 2.0 * TOUCH + 20.0;
/// One row (field and keys side by side), when the phone's keyboard leaves little room.
const KEYBOARD_ROW: f32 = TOUCH + 12.0;
/// How far to pull the list down before letting go refreshes it.
pub const PULL_REFRESH: f32 = 110.0;
/// The least picture height worth keeping two rows for.
const MIN_PICTURE: f32 = 120.0;

/// The keyboard bar for `room` points of height (the picture and the bar together):
/// its height, and whether the field and keys share one row. Never more than `room`.
pub fn keyboard_bar_fit(room: f32) -> (f32, bool) {
    if room >= KEYBOARD_BAR + MIN_PICTURE { (KEYBOARD_BAR, false) } else { (KEYBOARD_ROW.min(room.max(0.0)), true) }
}

/// The key in egui's memory where a held field asks for the hold menu.
pub fn hold_key() -> Id {
    Id::NULL.with("tapkvm-hold")
}

/// A held field: which, where it is, and whether its text is hidden (a password
/// field while it shows dots: never cut or copied).
pub type Held = (Id, Rect, bool);

/// A text field for touch. A long press focuses it (egui reads a long touch as a
/// right-click) and asks for the hold menu (Cut, Copy, Paste, Select all), as in
/// other Android apps.
pub fn touch_field(ui: &mut egui::Ui, field: egui::TextEdit<'_>) -> egui::Response {
    hold_field(ui, field, false)
}

fn hold_field(ui: &mut egui::Ui, field: egui::TextEdit<'_>, secret: bool) -> egui::Response {
    let r = ui.add(field);
    if r.long_touched() || r.secondary_clicked() {
        r.request_focus();
        let at: Held = (r.id, r.rect, secret);
        ui.ctx().data_mut(|d| d.insert_temp(hold_key(), at));
    }
    r
}

/// A password field with a Show/Hide button beside it; the field keeps focus (and the
/// phone's keyboard stays up) when the button is tapped.
pub fn secret_field(ui: &mut egui::Ui, p: &Palette, v: &mut String, hint: &str, shown: &mut bool) -> egui::Response {
    ui.horizontal(|ui| {
        let w = 96.0;
        let r = hold_field(
            ui,
            egui::TextEdit::singleline(v)
                .password(!*shown)
                .hint_text(hint)
                .desired_width(ui.available_width() - w - ui.spacing().item_spacing.x)
                .min_size(Vec2::new(0.0, TOUCH))
                .margin(egui::Margin::symmetric(14, 14)),
            !*shown,
        );
        // Always a password to Android's keyboard, shown or not: switching the kind makes
        // Android close and reopen the keyboard, and it must not learn the password either.
        if r.has_focus() {
            ui.ctx().output_mut(|o| {
                if let Some(ime) = o.ime.as_mut() {
                    ime.purpose = egui::IMEPurpose::Password;
                }
            });
        }
        // Pressing the button takes focus from the field before the click lands, so
        // remember when the field last had it and give it back.
        let now = ui.input(|i| i.time);
        let key = r.id.with("focused-at");
        if r.has_focus() {
            ui.data_mut(|d| d.insert_temp(key, now));
        }
        if ui.add_sized([w, TOUCH], touch_theme::outlined(p, if *shown { "Hide" } else { "Show" })).clicked() {
            *shown = !*shown;
            if ui.data(|d| d.get_temp::<f64>(key)).is_some_and(|t| now - t < 2.0) {
                r.request_focus();
            }
        }
        r
    })
    .inner
}

/// A key from the keyboard bar: pressed with the modifiers that are on.
pub fn key_press(sticky: &BTreeSet<&'static str>, code: &str) -> Vec<Control> {
    let codes: Vec<&str> = sticky.iter().copied().chain([code]).collect();
    kvm_input::combo(&codes)
}

/// What the phone's keyboard typed, for the box: text as it is, or with a
/// modifier on, one letter or digit as that key combination (Ctrl then "c" is Ctrl+C).
pub fn typed_events(text: &str, sticky: &BTreeSet<&'static str>) -> Vec<Control> {
    if text.is_empty() {
        return vec![];
    }
    let mut chars = text.chars();
    if let (Some(c), None, false) = (chars.next(), chars.next(), sticky.is_empty()) {
        let code = match c.to_ascii_lowercase() {
            l @ 'a'..='z' => Some(format!("Key{}", l.to_ascii_uppercase())),
            d @ '0'..='9' => Some(format!("Digit{d}")),
            _ => None,
        };
        if let Some(code) = code {
            return key_press(sticky, &code);
        }
    }
    vec![Control::KvmText { text: text.to_string() }]
}

/// An action of the hold menu on a text field (Cut, Copy, Paste, Select all).
/// Tapping the menu takes the focus away from the field for a frame; the action
/// goes to the field once it has focus again (asked for here), within a few
/// frames or not at all.
#[derive(Default)]
pub struct Paster {
    pending: Option<(Id, egui::Event, u8)>,
}

impl Paster {
    /// Each frame, before the screens draw, with the widget that has focus: the
    /// field to give focus back to, and the event to give the field now.
    pub fn frame(&mut self, focused: Option<Id>) -> (Option<Id>, Option<egui::Event>) {
        if let Some((id, ev, tries)) = self.pending.take() {
            if focused == Some(id) {
                return (None, Some(ev));
            }
            if tries < 3 {
                self.pending = Some((id, ev, tries + 1));
                return (Some(id), None);
            }
        }
        (None, None)
    }

    /// Give `ev` to the field `id` (the hold menu was for it). An empty paste does nothing.
    pub fn act(&mut self, id: Id, ev: egui::Event) {
        if !matches!(&ev, egui::Event::Paste(t) if t.is_empty()) {
            self.pending = Some((id, ev, 0));
        }
    }
}

/// Select all, as the key that egui's text fields read for it.
pub fn select_all() -> egui::Event {
    egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }
}

/// How long the keyboard request outlives the focus: a tap on a button beside a
/// field (Show, Paste) takes the focus while the finger is down and gives it back
/// after, and the keyboard must not close and reopen for that.
pub const IME_GRACE: f64 = 0.4;

/// The keyboard request [`steady_ime`] keeps: for which field, and since when no field had focus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImeKept {
    id: Id,
    ime: egui::output::IMEOutput,
    lost: Option<f64>,
}

/// What to ask of Android's keyboard this frame. egui drops its keyboard request
/// on some frames while a field keeps focus, and Android then hides and shows the
/// keyboard many times a second: the last request is kept while the same field has
/// focus. In a gap (no field has focus, or focus moved to a field that has not asked
/// yet) it is kept for [`IME_GRACE`] seconds, so moving between fields does not close
/// the keyboard.
pub fn steady_ime(
    kept: &mut Option<ImeKept>,
    focused: Option<Id>,
    now: Option<egui::output::IMEOutput>,
    t: f64,
) -> Option<egui::output::IMEOutput> {
    match (now, focused, *kept) {
        (Some(ime), Some(f), _) => {
            *kept = Some(ImeKept { id: f, ime, lost: None });
            Some(ime)
        }
        (Some(ime), None, _) => {
            *kept = None;
            Some(ime)
        }
        (None, Some(f), Some(k)) if f == k.id => {
            *kept = Some(ImeKept { lost: None, ..k });
            Some(k.ime)
        }
        (None, _, Some(k)) => {
            let since = k.lost.unwrap_or(t);
            if t - since < IME_GRACE {
                *kept = Some(ImeKept { lost: Some(since), ..k });
                Some(k.ime)
            } else {
                *kept = None;
                None
            }
        }
        _ => {
            *kept = None;
            None
        }
    }
}

/// The one real box of this preview: its address, pinned certificate and (in memory only) token.
struct Real {
    idx: usize,
    addr: String,
    fp: String,
    user: String,
    pass: String,
    totp: String,
    signing: Option<live::Slot<String>>,
    token: Option<String>,
    live: Option<live::Live>,
    tex: Option<egui::TextureHandle>,
    tex_seq: u64,
    /// Its tunnel hostname, from pairing (D159); the stream also asks the box.
    tunnel: Option<String>,
}

type Contact = std::sync::Arc<std::sync::Mutex<Option<Result<(String, u32, String, String), String>>>>;

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    List,
    Box(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sheet {
    More,
    /// The four picture sizes (from More).
    PictureSize,
    /// Remove a kept box (asks first).
    Remove,
    /// Edit a kept box: its name, its internet address (its tunnel), or remove it.
    Tunnel,
    Keys,
    Text,
    Trust,
    SignIn,
    Scan,
    Pair,
}

/// What the screens ask of Android; lib.rs carries it out (the camera, the photo picker).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Camera(bool),
    PickPicture,
    /// Whether the app takes Back (false on the list with nothing open: Android's Back leaves the app).
    TakeBack(bool),
    /// Back on the list with nothing open, when it came as a key: put the app away.
    LeaveApp,
    /// The theme on screen: the window behind the status and navigation bars, and
    /// their icons, follow it (the theme Android chose at start does not change).
    Dark(bool),
    /// Show or hide the keyboard (a text field has focus or not), on the activity's
    /// own text target: see `ImeTarget` in TapKvmActivity.java.
    Ime(bool),
}

/// What Android hands the screens (from the Java activity, through lib.rs).
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    /// A `tapkvm://` link opened from another app (the phone's camera app reads the QR code).
    Link(String),
    /// The camera's view, upright and small, and the codes read in that frame.
    Frame(scan::Gray, Vec<String>),
    /// The codes in a picture chosen or shared to TapKVM.
    Picture(Vec<String>),
    /// A picture that could not be opened.
    PictureUnreadable,
    /// No camera: access refused, or it could not start.
    CameraDenied,
    CameraFailed(String),
    /// Android's Back (its back callback, while the app takes Back: `at_root`).
    Back,
    /// Text that the keyboard sends in one piece: its clipboard key, a suggestion, voice
    /// typing. It goes into the text field that has focus.
    Text(String),
}

/// How the scanner's camera is doing.
#[derive(Debug, Clone, PartialEq)]
enum Camera {
    Starting,
    Live,
    Denied,
    Failed(String),
}

/// The name this phone gets on the box.
pub const DEVICE_NAME: &str = "Android (TapKVM preview)";

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Menu,
    Back,
    More,
    Close,
}

pub struct Mock {
    /// The clipboard of the phone (JNI on Android, a stand-in in tests).
    pub clip: Option<Box<dyn Fn() -> Option<String>>>,
    /// Text from the keyboard, put into the focused field at the start of the next frame.
    kbd_text: Vec<String>,
    /// The action of the hold menu, given to its field.
    paster: Paster,
    /// The hold menu: the field it is for (see [`Held`]).
    hold: Option<Held>,
    /// Where the hold menu was drawn last frame.
    hold_rect: Option<Rect>,
    /// The selection in the held field while the menu shows: a tap on the menu
    /// takes the focus away and egui drops the selection then, so Cut and Copy
    /// put it back first.
    hold_sel: Option<egui::text::CCursorRange>,
    pub report: Vec<String>,
    pub choice: Option<bool>,
    screen: Screen,
    drawer: bool,
    sheet: Option<Sheet>,
    last_sheet: Sheet,
    sheet_h: f32,
    /// The height a sheet may take this frame (the scanner's view leaves room for its buttons).
    sheet_room: f32,
    address: String,
    text: String,
    boxes: Vec<(String, String, Status, Option<f64>)>,
    started: Option<f64>,
    control: bool,
    keyboard: bool,
    /// The keyboard bar shares one row (little room: the phone's keyboard is up).
    kb_one_row: bool,
    /// How far the list is pulled down from its top (pull to refresh), and when it last refreshed.
    pull: f32,
    refreshed: Option<f64>,
    /// The open sheet's password shown in clear (Show/Hide); hidden again on every sheet.
    show_secret: bool,
    /// What the phone's keyboard typed this frame, sent as it comes (the keyboard bar's field).
    typed: String,
    /// Give the typing field focus (and so open the phone's keyboard) on the next frame.
    kb_focus: bool,
    sticky: BTreeSet<&'static str>,
    muted: bool,
    volume: f32,
    scaling: usize,
    smooth: bool,
    /// When the full-screen bar was last touched or shown.
    bars_at: f64,
    was_full: bool,
    /// Turn the phone to landscape while a box's picture is open.
    landscape: bool,
    stats: bool,
    quality: usize,
    relative: bool,
    recording: bool,
    full: bool,
    bars: bool,
    toast: Option<(String, f64)>,
    lay: touch_theme::Layout,
    contact: Option<(String, Contact)>,
    real: Option<Real>,
    /// The field that had the keyboard last frame (egui drops it on Escape before we look).
    focused_before: Option<Id>,
    /// What the screens ask of Android, taken by lib.rs every frame.
    pub requests: Vec<Request>,
    camera_on: bool,
    camera: Camera,
    preview: Option<(scan::Gray, bool)>,
    preview_tex: Option<egui::TextureHandle>,
    /// Why the last code read is not a pairing code (under the camera's view).
    scan_note: Option<String>,
    /// The pairing code being used, and the box's answer once it came.
    pairing: Option<(pairing::PairLink, Option<live::Slot<pairing::Paired>>)>,
    /// The dev build: sample boxes and a sample "on this network" entry.
    samples: bool,
    /// Boxes on this network (mDNS).
    pub nearby: crate::nearby::Nearby,
    /// Screen pixels per point, last frame (taps on the picture use it).
    ppp: f32,
    /// Where the boxes are kept between runs (the app's private storage), and what is kept.
    store: Option<(std::path::PathBuf, Box<dyn crate::store::Sealer>)>,
    /// Whether each kept box answers (its chip on the list).
    pub checker: crate::status::Checker,
    /// The box the Remove sheet is about.
    removing: Option<usize>,
    /// The box whose internet address is being set, what is typed, and why it was refused.
    tunnel_for: Option<usize>,
    tunnel_text: String,
    tunnel_err: Option<&'static str>,
    /// The name being edited, and whether the box has an internet address saved (never shown).
    edit_name: String,
    tunnel_saved: bool,
    saved: Vec<crate::store::Saved>,
}

impl Mock {
    /// The released app: only boxes the user added or the network reports.
    pub fn real(report: Vec<String>) -> Self {
        let mut m = Self::new(report);
        m.boxes.clear();
        m.samples = false;
        m
    }

    /// Keep the boxes in `path`, and list the ones kept there.
    pub fn with_store(mut self, path: std::path::PathBuf, sealer: Box<dyn crate::store::Sealer>) -> Self {
        self.saved = crate::store::load(&path, sealer.as_ref());
        for b in &self.saved {
            if !self.boxes.iter().any(|x| same_box(&x.1, &b.addr)) {
                self.boxes.push((b.name.clone(), b.addr.clone(), Status::Offline, None));
            }
        }
        self.store = Some((path, sealer));
        self
    }

    /// Remember a box (added, signed in or paired): one entry per box.
    fn keep(&mut self, b: crate::store::Saved) {
        match self.saved.iter_mut().find(|x| same_box(&x.addr, &b.addr)) {
            Some(x) => *x = b,
            None => self.saved.push(b),
        }
        self.persist();
    }

    /// Write the kept boxes to the file.
    fn persist(&self) {
        if let Some((path, sealer)) = &self.store
            && let Err(e) = crate::store::save(path, &self.saved, sealer.as_ref())
        {
            log::warn!("tapkvm-android: keeping the boxes in {}: {e}", path.display());
        }
    }

    /// Open box `i` with what was kept for it (its own address, certificate and token).
    pub fn open_saved(&mut self, i: usize) {
        if self.real.as_ref().is_some_and(|r| r.idx == i) {
            return;
        }
        let Some(b) = self.saved.iter().find(|x| same_box(&x.addr, &self.boxes[i].1)).cloned() else { return };
        self.set_real(Real {
            idx: i,
            addr: b.addr,
            fp: b.fp,
            user: String::new(),
            pass: String::new(),
            totp: String::new(),
            signing: None,
            token: b.token,
            live: None,
            tex: None,
            tex_seq: 0,
            tunnel: b.tunnel,
        });
        self.screen = Screen::Box(i);
    }

    /// With sample boxes, for the dev build and the screens' tests.
    pub fn new(report: Vec<String>) -> Self {
        Self {
            clip: None,
            kbd_text: Vec::new(),
            paster: Paster::default(),
            hold: None,
            hold_rect: None,
            hold_sel: None,
            report,
            choice: None,
            screen: Screen::List,
            drawer: false,
            sheet: None,
            last_sheet: Sheet::More,
            sheet_h: 400.0,
            sheet_room: 400.0,
            address: String::new(),
            text: String::new(),
            boxes: vec![
                ("Rack DVR".into(), "dvr.lan".into(), Status::Online, None),
                ("Office PC".into(), "office-pc.lan:8443".into(), Status::Offline, None),
            ],
            started: None,
            control: false,
            keyboard: false,
            kb_one_row: false,
            pull: 0.0,
            refreshed: None,
            show_secret: false,
            typed: String::new(),
            kb_focus: false,
            sticky: BTreeSet::new(),
            muted: false,
            volume: 0.8,
            // Fit: the whole picture, its shape kept.
            scaling: 1,
            smooth: true,
            bars_at: 0.0,
            was_full: false,
            landscape: true,
            stats: false,
            quality: 0,
            relative: false,
            recording: false,
            full: false,
            bars: true,
            toast: None,
            lay: touch_theme::layout(412.0, 915.0),
            contact: None,
            real: None,
            focused_before: None,
            requests: Vec::new(),
            camera_on: false,
            camera: Camera::Starting,
            preview: None,
            preview_tex: None,
            scan_note: None,
            samples: true,
            nearby: Default::default(),
            ppp: 1.0,
            store: None,
            checker: Default::default(),
            removing: None,
            tunnel_for: None,
            tunnel_text: String::new(),
            tunnel_err: None,
            edit_name: String::new(),
            tunnel_saved: false,
            saved: Vec::new(),
            pairing: None,
        }
    }

    /// A message, shown where it belongs: under "Add a box" on the list, in the
    /// status chip of a box's screen. Never a pop-up.
    fn say(&mut self, s: impl Into<String>, now: f64) {
        self.toast = Some((s.into(), now));
    }

    /// The last message, while it is recent.
    fn note(&self, now: f64, secs: f64) -> Option<String> {
        self.toast.as_ref().filter(|t| now - t.1 < secs).map(|t| t.0.clone())
    }

    /// The status chip of a box's screen: a recent message, else who controls the source.
    fn chip(&self, p: &Palette, now: f64) -> (String, Color32) {
        if let Some(n) = self.note(now, 4.0) {
            return (n, p.on_surface);
        }
        if self.control { ("You control".into(), p.accent) } else { ("Watching".into(), p.on_surface_variant) }
    }

    /// One frame. `inner` is Android's content area (no status or navigation bar).
    /// One frame: the text from the keyboard and Paste go in first, the screens
    /// draw, and the hold menu shows on top.
    pub fn ui(&mut self, ui: &mut egui::Ui, p: &Palette, dark: bool, full: Rect, inner: Rect) {
        let ctx = ui.ctx().clone();
        self.text_in(&ctx);
        self.screens(ui, p, dark, full, inner);
        self.hold_menu(&ctx, p);
    }

    /// Text into the focused field: Paste from the hold menu (focus back first,
    /// see [`Paster`]) and text the keyboard sent in one piece.
    fn text_in(&mut self, ctx: &egui::Context) {
        // A press on the hold menu keeps the focus in its field: egui drops a field's
        // selection as soon as it loses focus, and Copy needs the selection.
        let focused = ctx.memory(|m| m.focused());
        let (refocus, act) = self.paster.frame(focused);
        if let (Some(egui::Event::Copy | egui::Event::Cut), Some(id)) = (&act, focused)
            && let Some(sel) = self.hold_sel.take()
            && let Some(mut st) = egui::TextEdit::load_state(ctx, id)
        {
            st.cursor.set_char_range(Some(sel));
            st.store(ctx, id);
        }
        if let Some(id) = refocus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let mut events: Vec<egui::Event> = act.into_iter().collect();
        if focused.is_some() {
            events.extend(self.kbd_text.drain(..).map(egui::Event::Paste));
        } else {
            self.kbd_text.clear();
        }
        if !events.is_empty() {
            if !events.contains(&select_all()) {
                self.hold = None;
            }
            ctx.input_mut(|i| i.events.extend(events));
        }
    }

    /// The hold menu: a field held down shows Cut and Copy (text selected, not a
    /// password), Paste (the clipboard has text) and Select all above it. A tap
    /// anywhere else, or another field taking focus, closes it.
    pub(crate) fn hold_menu(&mut self, ctx: &egui::Context, p: &Palette) {
        let asked = ctx.data_mut(|d| {
            let v = d.get_temp::<Held>(hold_key());
            d.remove::<Held>(hold_key());
            v
        });
        if asked.is_some() {
            self.hold = asked;
            self.hold_sel = None;
            return; // shown from the next frame: the press that opened it is still down
        }
        let Some((id, rect, secret)) = self.hold else { return };
        if ctx.memory(|m| m.focused()).is_some_and(|f| f != id) {
            self.hold = None;
            return;
        }
        // A tap on the menu drops the selection in the field: keep the last one, so the
        // menu does not change under the finger.
        if let Some(sel) = egui::TextEdit::load_state(ctx, id).and_then(|st| st.cursor.char_range()).filter(|r| !r.is_empty()) {
            self.hold_sel = Some(sel);
        }
        let selected = self.hold_sel.is_some();
        let clip = self.clip.as_ref().and_then(|c| c()).filter(|t| !t.is_empty());
        let mut items: Vec<(&str, egui::Event)> = Vec::new();
        if selected && !secret {
            items.push(("Cut", egui::Event::Cut));
            items.push(("Copy", egui::Event::Copy));
        }
        if let Some(t) = clip {
            items.push(("Paste", egui::Event::Paste(t)));
        }
        items.push(("Select all", select_all()));
        let r = egui::Area::new(Id::NULL.with("tapkvm-hold-menu"))
            .order(Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(Pos2::new(rect.left() + 16.0, rect.top() - 6.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.surface_container)
                    .corner_radius(CornerRadius::same(24))
                    .shadow(egui::Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(90) })
                    .inner_margin(egui::Margin::symmetric(10, 0))
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.horizontal(|ui| {
                            let mut chosen = None;
                            for (label, ev) in items {
                                let b = egui::Button::new(RichText::new(label).color(p.on_surface)).frame(false);
                                if ui.add(b.min_size(Vec2::new(64.0, TOUCH))).clicked() {
                                    chosen = Some(ev);
                                }
                            }
                            chosen
                        })
                        .inner
                    })
                    .inner
            });
        self.hold_rect = Some(r.response.rect);
        if let Some(ev) = r.inner {
            // After Select all the menu stays, now with Cut and Copy, as on Android.
            let keep = ev == select_all();
            self.paster.act(id, ev);
            if !keep {
                self.hold = None;
            }
        } else if ctx.input(|i| i.pointer.any_pressed()) && !r.response.contains_pointer() {
            self.hold = None;
        }
    }

    fn screens(&mut self, ui: &mut egui::Ui, p: &Palette, dark: bool, full: Rect, inner: Rect) {
        let now = ui.input(|i| i.time);
        self.ppp = ui.ctx().pixels_per_point();
        self.started.get_or_insert(now);
        self.keep_learned_tunnel();
        // Look for boxes on this network while the list shows (the dev build has samples),
        // and check that the kept ones answer.
        let on_list = !self.samples && matches!(self.screen, Screen::List);
        self.nearby.watch(on_list);
        let targets =
            self.saved.iter().map(|b| crate::status::Target { addr: b.addr.clone(), fp: b.fp.clone(), tunnel: b.tunnel.clone() }).collect();
        self.checker.watch(on_list, targets, ui.ctx());
        if !self.samples {
            for b in &mut self.boxes {
                if let Some(s) = self.saved.iter().find(|x| same_box(&x.addr, &b.1)) {
                    b.2 = self.checker.get(&s.addr).unwrap_or(Status::Connecting);
                }
            }
        }
        for b in &mut self.boxes {
            if let (Status::Connecting, Some(t)) = (b.2, b.3)
                && now - t > 2.0
            {
                b.2 = Status::Online;
                b.3 = None;
            }
        }
        // On a real box the box says who controls it (`kvm_state`), as on the desktop;
        // read first, so that Back acts on what is true now.
        if let Some(you) = self.real_live().map(|lv| lv.stats.lock().unwrap().you) {
            if you != self.control {
                // The chip shows the new state at once, not an older message.
                self.toast = None;
            }
            self.control = you;
        }
        // Android's back gesture: close what is open, then go up one level.
        // A hardware keyboard's Escape is the source's while you control it.
        let escape = !self.control && ui.input(|i| i.key_pressed(egui::Key::Escape));
        if escape || ui.input(|i| i.key_pressed(egui::Key::BrowserBack)) {
            // A text field has the keyboard: Back closes the keyboard first (Android's rule).
            // egui itself drops the focus on Escape (a hardware keyboard): last frame's counts.
            let focused = ui.ctx().memory(|m| m.focused());
            match focused.or(self.focused_before) {
                Some(id) => ui.ctx().memory_mut(|m| m.surrender_focus(id)),
                None => self.back(now),
            }
        }
        self.lay = touch_theme::layout(inner.width(), inner.height());
        let in_box = matches!(self.screen, Screen::Box(_));
        let bg = if in_box && self.full { Color32::BLACK } else { p.background };
        ui.painter().rect_filled(full, 0.0, bg);
        let area = if in_box && self.full { full } else { inner };
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| match self.screen {
            Screen::List => self.list(ui, p, dark, now),
            Screen::Box(i) => self.viewer(ui, p, i, now),
        });
        self.drawer_ui(ui.ctx(), p, full, inner, now);
        self.sheet_ui(ui.ctx(), p, full, inner, now);
        if self.toast.as_ref().is_some_and(|t| now - t.1 >= 10.0) {
            self.toast = None;
        }
        // The password is not kept: gone once the sign-in sheet is closed, however it closed.
        if self.sheet != Some(Sheet::SignIn)
            && let Some(r) = self.real.as_mut()
        {
            r.pass.clear();
            r.totp.clear();
        }
        // The camera runs only while the scanner is open.
        let want = self.sheet == Some(Sheet::Scan);
        if want != self.camera_on {
            self.camera_on = want;
            self.requests.push(Request::Camera(want));
        }
        self.focused_before = ui.ctx().memory(|m| m.focused());
    }

    /// Something from Android: a link, a camera frame, a picture, the camera's state.
    /// The list with nothing open: Back belongs to Android there (it leaves the app).
    pub fn at_root(&self) -> bool {
        matches!(self.screen, Screen::List) && self.sheet.is_none() && !self.drawer
    }

    pub fn receive(&mut self, ev: Inbound, now: f64) {
        match ev {
            Inbound::Back => self.back(now),
            Inbound::Text(t) => self.kbd_text.push(t),
            Inbound::Link(text) => self.code_seen(&text, now),
            Inbound::Frame(g, codes) => {
                if self.sheet != Some(Sheet::Scan) {
                    return; // a frame that was on its way when the scanner closed
                }
                self.camera = Camera::Live;
                self.preview = Some((g, true));
                self.codes_seen(&codes, None, now);
            }
            Inbound::Picture(codes) => self.codes_seen(&codes, Some("There is no QR code in that picture."), now),
            Inbound::PictureUnreadable => self.tell("That picture could not be opened.".into(), now),
            Inbound::CameraDenied => self.camera = Camera::Denied,
            Inbound::CameraFailed(e) => self.camera = Camera::Failed(e),
        }
    }

    /// QR codes read: the first pairing code is used; `none` says so when there was no code at all.
    fn codes_seen(&mut self, codes: &[String], none: Option<&str>, now: f64) {
        if let Some(l) = codes.iter().find_map(|c| pairing::parse(c).ok()) {
            return self.start_pairing(l, now);
        }
        let note = match codes.first() {
            Some(c) => pairing::parse(c).unwrap_err(),
            None => match none {
                Some(n) => n.to_string(),
                None => return,
            },
        };
        self.tell(note, now);
    }

    /// A pairing link (opened, pasted or read): pair, or say what is wrong with it.
    fn code_seen(&mut self, text: &str, now: f64) {
        match pairing::parse(text) {
            Ok(l) => self.start_pairing(l, now),
            Err(e) => self.tell(e, now),
        }
    }

    /// Under the camera's view while scanning, else a toast.
    fn tell(&mut self, note: String, now: f64) {
        if self.sheet == Some(Sheet::Scan) {
            self.scan_note = Some(note);
        } else {
            self.say(note, now);
        }
    }

    fn start_pairing(&mut self, l: pairing::PairLink, now: f64) {
        // A link can come from any app or page: it never re-pins a box this phone already
        // trusts (the desktop warns when a box's certificate changes).
        if let Some(r) = self.real.as_ref().filter(|r| same_box(&r.addr, &l.host))
            && r.fp != l.fp
        {
            log::warn!("tapkvm-android: refused the pairing code for {}: it names another certificate", l.host);
            let msg = format!("The certificate in this pairing code is not the one this phone trusts for {}: nothing was sent.", l.host);
            return self.tell(msg, now);
        }
        log::info!("tapkvm-android: pairing code for {}", l.host);
        self.pairing = Some((l, None));
        self.open(Sheet::Pair);
    }

    /// Another box (or the same one, with a new token) becomes the real one: the one open
    /// is left first, as Disconnect, so control goes back and its stream ends.
    fn set_real(&mut self, r: Real) {
        if self.real.is_some() {
            self.leave_box();
        }
        self.real = Some(r);
    }

    /// The stream of the box on the screen, when it is the real one.
    /// Save the tunnel the stream learned on the box's own network with the box, so the
    /// app can still reach it from elsewhere after a restart (D159).
    fn keep_learned_tunnel(&mut self) {
        let Some(r) = self.real.as_mut() else { return };
        let Some(t) = r.live.as_ref().and_then(|lv| lv.stats.lock().unwrap().tunnel_learned.take()) else { return };
        r.tunnel = t.clone();
        let addr = r.addr.clone();
        if let Some(b) = self.saved.iter_mut().find(|b| same_box(&b.addr, &addr))
            && b.tunnel != t
        {
            b.tunnel = t;
            self.persist();
        }
    }

    /// Pull to refresh: a drag down that starts on the list while it is at its top.
    /// Past [`PULL_REFRESH`] points, letting go looks for boxes and re-checks them now.
    fn pull_to_refresh(&mut self, ui: &egui::Ui, p: &Palette, list: Rect, at_top: bool, now: f64) {
        let (down, origin, at) = ui.input(|i| (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.interact_pos()));
        let free = self.sheet.is_none() && !self.drawer;
        if down {
            self.pull = match (origin, at) {
                (Some(o), Some(a)) if free && at_top && list.contains(o) => (a.y - o.y).max(0.0),
                _ => 0.0,
            };
        } else {
            if self.pull >= PULL_REFRESH {
                self.checker.refresh();
                self.nearby.refresh();
                self.refreshed = Some(now);
            }
            self.pull = 0.0;
        }
        let label = if self.pull >= PULL_REFRESH {
            Some("Release to refresh")
        } else if self.pull > 12.0 {
            Some("Pull to refresh")
        } else if self.refreshed.is_some_and(|t| now - t < 1.5) {
            Some("Looking for boxes")
        } else {
            None
        };
        if let Some(l) = label {
            let y = list.top() + 8.0 + self.pull.min(PULL_REFRESH) * 0.3;
            egui::Area::new(egui::Id::NULL.with("tapkvm-pull"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::CENTER_TOP)
                .fixed_pos(Pos2::new(list.center().x, y))
                .show(ui.ctx(), |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    egui::Frame::new().fill(p.accent_container).corner_radius(18).inner_margin(egui::Margin::symmetric(16, 8)).show(
                        ui,
                        |ui| {
                            ui.label(RichText::new(l).color(p.on_accent_container));
                        },
                    );
                });
            ui.ctx().request_repaint();
        }
    }

    fn real_live(&self) -> Option<&live::Live> {
        let Screen::Box(i) = self.screen else { return None };
        self.real.as_ref().filter(|r| r.idx == i)?.live.as_ref()
    }

    /// Back to the list, as Disconnect on the desktop: control is given back and the stream ends.
    fn leave_box(&mut self) {
        if let Some(r) = self.real.as_mut() {
            if let Some(lv) = r.live.take()
                && lv.stats.lock().unwrap().you
            {
                lv.control(Control::KvmRelease);
            }
            (r.tex, r.tex_seq) = (None, 0);
        }
        (self.control, self.full, self.keyboard) = (false, false, false);
        self.sticky.clear();
        self.screen = Screen::List;
    }

    /// Take or give back the keyboard and mouse. On a real box this asks the box
    /// (`kvm_take` / `kvm_release`); the box's `kvm_state` then says who has it.
    fn toggle_control(&mut self, now: f64) {
        if let Some(lv) = self.real_live() {
            let st = lv.stats.lock().unwrap().clone();
            let msg = if st.you {
                lv.control(Control::KvmRelease);
                "Control released".to_string()
            } else if st.kvm_available {
                lv.control(Control::KvmTake);
                "Asking the box for control…".to_string()
            } else {
                // As the desktop's Control menu says it.
                st.kvm_note.unwrap_or_else(|| "Remote control is off on the box, or your account may not use it".into())
            };
            log::info!("tapkvm-android: control: {msg}");
            return self.say(msg, now);
        }
        self.control = !self.control;
        self.say(if self.control { "You control the source. Back releases it." } else { "Control released" }, now);
    }

    /// A tap on the picture while in control: move there, press, release (left click).
    fn tap_real(&self, i: usize, pic: Rect, at: Pos2) {
        let Some(r) = self.real.as_ref().filter(|r| r.idx == i) else { return };
        let (Some(lv), Some(t)) = (&r.live, &r.tex) else { return };
        let [w, h] = t.resolution();
        let pr = fit(pic, Vec2::new(w as f32, h as f32) / self.ppp, self.scaling);
        let x = ((at.x - pr.left()) / pr.width()).clamp(0.0, 1.0);
        let y = ((at.y - pr.top()) / pr.height()).clamp(0.0, 1.0);
        for b in [0, 1, 0] {
            lv.control(Control::KvmPointer { x, y, buttons: b, wheel: 0 });
        }
    }

    /// Whether the app should hold the screen in landscape now (a box's picture is open).
    pub fn wants_landscape(&self) -> bool {
        self.landscape && matches!(self.screen, Screen::Box(_))
    }

    fn back(&mut self, now: f64) {
        if self.at_root() {
            self.requests.push(Request::LeaveApp);
        } else if self.sheet.is_some() {
            self.sheet = None;
        } else if self.drawer {
            self.drawer = false;
        } else if self.full {
            self.full = false;
        } else if self.control {
            self.toggle_control(now);
        } else {
            self.leave_box();
        }
    }

    // ------------------------------------------------------------ shared bits

    /// A 48 dp round icon button drawn with lines (no icon font needed).
    fn icon(ui: &mut egui::Ui, p: &Palette, icon: Icon, fg: Color32) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(Vec2::splat(TOUCH), Sense::click());
        let t = ui.ctx().animate_bool_with_time(resp.id, resp.is_pointer_button_down_on() || resp.hovered(), touch_theme::STATE_CHANGE);
        if t > 0.0 {
            ui.painter().circle_filled(r.center(), 22.0, p.accent_container.gamma_multiply(t));
        }
        let c = r.center();
        let s = Stroke::new(2.0, fg);
        let pt = ui.painter();
        match icon {
            Icon::Menu => {
                for dy in [-6.0, 0.0, 6.0] {
                    pt.line_segment([c + Vec2::new(-9.0, dy), c + Vec2::new(9.0, dy)], s);
                }
            }
            Icon::Back => {
                pt.line_segment([c + Vec2::new(-8.0, 0.0), c + Vec2::new(9.0, 0.0)], s);
                pt.line_segment([c + Vec2::new(-8.0, 0.0), c + Vec2::new(-1.0, -7.0)], s);
                pt.line_segment([c + Vec2::new(-8.0, 0.0), c + Vec2::new(-1.0, 7.0)], s);
            }
            Icon::More => {
                for dy in [-6.0, 0.0, 6.0] {
                    pt.circle_filled(c + Vec2::new(0.0, dy), 2.0, fg);
                }
            }
            Icon::Close => {
                pt.line_segment([c + Vec2::new(-7.0, -7.0), c + Vec2::new(7.0, 7.0)], s);
                pt.line_segment([c + Vec2::new(-7.0, 7.0), c + Vec2::new(7.0, -7.0)], s);
            }
        }
        resp
    }

    /// A top app bar: leading icon, title (and subtitle), trailing content.
    fn top_bar(ui: &mut egui::Ui, p: &Palette, lead: Icon, title: &str, trail: impl FnOnce(&mut egui::Ui)) -> bool {
        let mut clicked = false;
        egui::Frame::new().fill(p.background).inner_margin(egui::Margin { left: 4, right: 8, top: 4, bottom: 4 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                clicked = Self::icon(ui, p, lead, p.on_surface).clicked();
                ui.label(RichText::new(title).text_style(touch_theme::title()).color(p.on_surface));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), trail);
            });
        });
        clicked
    }

    fn row(ui: &mut egui::Ui, p: &Palette, text: &str, detail: Option<&str>, on: Option<bool>) -> egui::Response {
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, TOUCH), Sense::click());
        let t = ui.ctx().animate_bool_with_time(resp.id, resp.is_pointer_button_down_on(), touch_theme::STATE_CHANGE);
        if t > 0.0 {
            ui.painter().rect_filled(r, CornerRadius::same(12), p.surface_container.gamma_multiply(t));
        }
        let pt = ui.painter();
        pt.text(r.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, text, egui::FontId::proportional(16.0), p.on_surface);
        if let Some(d) = detail {
            pt.text(
                r.right_center() - Vec2::new(16.0, 0.0),
                Align2::RIGHT_CENTER,
                d,
                egui::FontId::proportional(14.0),
                p.on_surface_variant,
            );
        }
        if let Some(on) = on {
            // A switch: track and thumb, sliding over STATE_CHANGE.
            let k = ui.ctx().animate_bool_with_time(resp.id.with("sw"), on, touch_theme::STATE_CHANGE);
            let tr = Rect::from_center_size(r.right_center() - Vec2::new(40.0, 0.0), Vec2::new(44.0, 26.0));
            let track = lerp_color(p.surface_container, p.accent, k);
            pt.rect(tr, CornerRadius::same(13), track, Stroke::new(1.0, lerp_color(p.outline, p.accent, k)), egui::StrokeKind::Inside);
            let x = tr.left() + 13.0 + k * 18.0;
            pt.circle_filled(Pos2::new(x, tr.center().y), 9.0, lerp_color(p.on_surface_variant, p.on_accent, k));
        }
        resp
    }

    fn section(ui: &mut egui::Ui, p: &Palette, name: &str) {
        ui.add_space(6.0);
        ui.label(RichText::new(name).text_style(TextStyle::Small).color(p.accent));
    }

    // ------------------------------------------------------------ the box list

    fn list(&mut self, ui: &mut egui::Ui, p: &Palette, dark: bool, now: f64) {
        if Self::top_bar(ui, p, Icon::Menu, "TapKVM", |_| {}) {
            self.drawer = true;
        }
        let started = self.started.unwrap_or(now);
        let ctx = ui.ctx().clone();
        let enter = |ui: &mut egui::Ui, i: usize| {
            let shown = now - started > 0.05 + i as f64 * 0.06;
            let t = ctx.animate_bool_with_time_and_easing(Id::unique(("enter", i)), shown, 0.22, egui::emath::easing::cubic_out);
            if !shown {
                ctx.request_repaint();
            }
            ui.set_opacity(t);
            ui.add_space((1.0 - t) * 8.0);
        };
        let list = egui::ScrollArea::vertical().show(ui, |ui| {
            let m = self.lay.margin as i8;
            let cols = self.lay.columns;
            egui::Frame::new().inner_margin(egui::Margin { left: m, right: m, top: 4, bottom: 16 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.scope(|ui| {
                    enter(ui, 0);
                    ui.label(RichText::new("Your boxes").text_style(TextStyle::Heading).color(p.on_surface));
                    if self.boxes.is_empty() {
                        ui.label(
                            RichText::new(
                                "No boxes yet. Type a box's address below, or scan the pairing code from its admin page \
                                 (Clients, then Add a client).",
                            )
                            .color(p.on_surface_variant),
                        );
                    }
                });
                // Cards flow into `cols` columns (one on a phone held upright).
                let mut cells: Vec<Vec<usize>> = vec![Vec::new(); cols];
                for i in 0..self.boxes.len() {
                    cells[i % cols].push(i);
                }
                let tunnels: Vec<Option<String>> =
                    self.boxes.iter().map(|b| self.saved.iter().find(|x| same_box(&x.addr, &b.1)).and_then(|x| x.tunnel.clone())).collect();
                let boxes = &mut self.boxes;
                let screen = &mut self.screen;
                let real_idx = self.real.as_ref().map(|r| r.idx);
                let mut want_sign_in = false;
                let want = &mut want_sign_in;
                let samples = self.samples;
                let mut open_req: Option<usize> = None;
                let open = &mut open_req;
                let mut tunnel_req: Option<usize> = None;
                let tunnel_tap = &mut tunnel_req;
                ui.columns(cols, |colui| {
                    for (c, ids) in cells.iter().enumerate() {
                        let ui = &mut colui[c];
                        for &i in ids {
                            let b = &mut boxes[i];
                            ui.scope(|ui| {
                                enter(ui, i + 1);
                                touch_theme::card(p, dark).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(&b.0).text_style(touch_theme::title()).color(p.on_surface));
                                            ui.label(RichText::new(&b.1).text_style(TextStyle::Small).color(p.on_surface_variant));
                                        });
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                            touch_theme::status_chip(ui, p, b.2)
                                        });
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                                        let label = if b.2 == Status::Online || !samples { "Open" } else { "Connect" };
                                        if ui.add_sized([w, TOUCH], touch_theme::primary(p, label)).clicked() {
                                            match b.2 {
                                                _ if !samples => *open = Some(i),
                                                Status::Online => *screen = Screen::Box(i),
                                                _ if Some(i) == real_idx => *want = true,
                                                _ => {
                                                    b.2 = Status::Connecting;
                                                    b.3 = Some(now);
                                                }
                                            }
                                        }
                                        if samples {
                                            ui.add_sized([w, TOUCH], touch_theme::outlined(p, "Settings"));
                                        } else if ui.add_sized([w, TOUCH], touch_theme::outlined(p, "Edit")).clicked() {
                                            *tunnel_tap = Some(i);
                                        }
                                    });
                                });
                            });
                        }
                    }
                });
                let note = self.note(now, 10.0);
                let address = &mut self.address;
                let mut add_req: Option<String> = None;
                let add = &mut add_req;
                let mut scan_req = false;
                let scan = &mut scan_req;
                let samples = self.samples;
                let found: Vec<crate::nearby::Found> =
                    self.nearby.get().into_iter().filter(|f| !self.boxes.iter().any(|b| b.1.eq_ignore_ascii_case(&f.address))).collect();
                let side = |ui: &mut egui::Ui, which: usize| {
                    if which == 0 && !samples {
                        if found.is_empty() {
                            return;
                        }
                        ui.scope(|ui| {
                            enter(ui, 3);
                            ui.label(RichText::new("On this network").text_style(touch_theme::title()).color(p.on_surface));
                            for f in &found {
                                touch_theme::card(p, dark).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(&f.name).text_style(touch_theme::title()).color(p.on_surface));
                                            ui.label(RichText::new(&f.address).text_style(TextStyle::Small).color(p.on_surface_variant));
                                        });
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ui.add(touch_theme::tonal(p, "Add")).clicked() {
                                                *add = Some(f.address.clone());
                                            }
                                        });
                                    });
                                });
                            }
                        });
                    } else if which == 0 {
                        ui.scope(|ui| {
                            enter(ui, 3);
                            ui.label(RichText::new("On this network").text_style(touch_theme::title()).color(p.on_surface));
                            touch_theme::card(p, dark).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new("tapkvm-pi").text_style(touch_theme::title()).color(p.on_surface));
                                        ui.label(
                                            RichText::new("tapkvm-pi.lan · found just now")
                                                .text_style(TextStyle::Small)
                                                .color(p.on_surface_variant),
                                        );
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.add(touch_theme::tonal(p, "Add"))
                                    });
                                });
                            });
                        });
                    } else {
                        ui.scope(|ui| {
                            enter(ui, 4);
                            ui.label(RichText::new("Add a box").text_style(touch_theme::title()).color(p.on_surface));
                            touch_field(
                                ui,
                                egui::TextEdit::singleline(address)
                                    .hint_text("Address, e.g. tapkvm.lan or host:8443")
                                    .desired_width(f32::INFINITY)
                                    .min_size(Vec2::new(0.0, TOUCH))
                                    .margin(egui::Margin::symmetric(14, 14)),
                            );
                            ui.horizontal(|ui| {
                                let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                                if ui.add_sized([w, TOUCH], touch_theme::tonal(p, "Scan pairing code")).clicked() {
                                    *scan = true;
                                }
                                let ok = !address.trim().is_empty();
                                if ui.add_enabled_ui(ok, |ui| ui.add_sized([w, TOUCH], touch_theme::outlined(p, "Add"))).inner.clicked() {
                                    *add = Some(address.trim().to_string());
                                }
                            });
                            if let Some(n) = &note {
                                ui.label(RichText::new(n).text_style(TextStyle::Small).color(p.on_surface_variant));
                            }
                        });
                    }
                };
                // Side by side when there is room, else one under the other.
                let mut side = side;
                if cols >= 2 {
                    ui.columns(2, |c| {
                        side(&mut c[0], 0);
                        side(&mut c[1], 1);
                    });
                } else {
                    side(ui, 0);
                    side(ui, 1);
                }
                drop(side);
                if let Some(i) = tunnel_req {
                    self.tunnel_for = Some(i);
                    self.tunnel_text.clear();
                    self.tunnel_err = None;
                    self.edit_name = self.boxes[i].0.clone();
                    self.tunnel_saved = tunnels.get(i).cloned().flatten().is_some();
                    self.open(Sheet::Tunnel);
                }
                if let Some(i) = open_req {
                    self.open_saved(i);
                    self.screen = Screen::Box(i);
                }
                if want_sign_in {
                    self.open(Sheet::SignIn);
                }
                if scan_req {
                    self.open(Sheet::Scan);
                }
                // A pasted pairing link pairs; anything else is a box's address.
                if let Some(a) = add_req.take_if(|a| pairing::is_link(a)) {
                    self.code_seen(&a, now);
                    if self.pairing.is_some() {
                        self.address.clear();
                    }
                }
                if let Some(a) = add_req {
                    let slot: Contact = Default::default();
                    let s2 = slot.clone();
                    let a2 = a.clone();
                    std::thread::spawn(move || {
                        let r = first_contact(&a2);
                        log::info!("tapkvm-android: first contact {a2}: {r:?}");
                        *s2.lock().unwrap() = Some(r);
                    });
                    self.contact = Some((a, slot));
                    self.open(Sheet::Trust);
                }
            });
        });
        if !self.samples {
            self.pull_to_refresh(ui, p, list.inner_rect, list.state.clamped_offset().y <= 0.5, now);
        }
    }

    // ------------------------------------------------------------ a box's screen

    fn viewer(&mut self, ui: &mut egui::Ui, p: &Palette, i: usize, now: f64) {
        if self.full && !self.was_full {
            self.bars = true;
            self.bars_at = now;
        }
        self.was_full = self.full;
        if self.lay.side_rail && !self.full {
            return self.viewer_landscape(ui, p, i, now);
        }
        let name = self.boxes[i].0.clone();
        if !self.full {
            let mut more = false;
            let back = Self::top_bar(ui, p, Icon::Back, &name, |ui| {
                more = Self::icon(ui, p, Icon::More, p.on_surface).clicked();
                let (txt, c) = self.chip(p, now);
                egui::Frame::new().fill(p.surface_container).corner_radius(255).inner_margin(egui::Margin::symmetric(10, 4)).show(
                    ui,
                    |ui| {
                        ui.label(RichText::new(txt).text_style(TextStyle::Small).color(c));
                    },
                );
                if self.recording {
                    let a = 0.6 + 0.4 * ((now * 3.0).sin() as f32).abs();
                    ui.label(RichText::new("● REC").text_style(TextStyle::Small).color(p.error.gamma_multiply(a)));
                    ui.ctx().request_repaint();
                }
            });
            if back {
                self.back(now);
            }
            if more {
                self.open(Sheet::More);
            }
        }
        // Space for the bars below the picture.
        let avail = ui.available_rect_before_wrap();
        let kb = if !self.full && self.control && self.keyboard {
            let (h, one) = keyboard_bar_fit(avail.height() - (TOUCH + 24.0));
            self.kb_one_row = one;
            h
        } else {
            0.0
        };
        let below = if self.full { 0.0 } else { TOUCH + 24.0 + kb };
        let pic_area = Rect::from_min_max(avail.min, Pos2::new(avail.max.x, avail.max.y - below));
        let resp = ui.allocate_rect(pic_area, Sense::click());
        if !self.real_picture(ui, i, pic_area) {
            self.picture(ui, p, pic_area, now);
        }
        if resp.clicked()
            && self.control
            && let Some(at) = resp.interact_pointer_pos()
        {
            self.tap_real(i, pic_area, at);
        }
        if resp.double_clicked() {
            self.full = !self.full;
        } else if resp.clicked() && self.full && !self.control {
            self.bars = !self.bars;
            self.bars_at = now;
        } else if resp.clicked() && self.full && !self.bars {
            // In control a tap is a click on the source; it also brings the bar back.
            self.bars = true;
            self.bars_at = now;
        }
        if !self.full {
            if self.control && self.keyboard {
                self.keyboard_bar(ui, p);
            }
            self.control_bar(ui, p, now);
        } else {
            let inner = ui.max_rect();
            self.dock(&ui.ctx().clone(), p, inner, now);
        }
    }

    /// A phone on its side: the picture takes the full height, the controls a rail on the right.
    fn viewer_landscape(&mut self, ui: &mut egui::Ui, p: &Palette, i: usize, now: f64) {
        let name = self.boxes[i].0.clone();
        let all = ui.available_rect_before_wrap();
        let rail_w = 200.0;
        let kb = if self.control && self.keyboard {
            let (h, one) = keyboard_bar_fit(all.height());
            self.kb_one_row = one;
            h
        } else {
            0.0
        };
        let pic_area = Rect::from_min_max(all.min, Pos2::new(all.max.x - rail_w, all.max.y - kb));
        let resp = ui.allocate_rect(pic_area, Sense::click());
        if !self.real_picture(ui, i, pic_area) {
            self.picture(ui, p, pic_area, now);
        }
        // In control a tap is a click on the source, as upright.
        if resp.clicked()
            && self.control
            && let Some(at) = resp.interact_pointer_pos()
        {
            self.tap_real(i, pic_area, at);
        }
        if resp.double_clicked() {
            self.full = true;
            self.bars = true;
        }
        if kb > 0.0 {
            let r = Rect::from_min_max(Pos2::new(all.min.x, all.max.y - kb), Pos2::new(all.max.x - rail_w, all.max.y));
            ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                ui.add_space(6.0);
                self.keyboard_bar(ui, p);
            });
        }
        let rail = Rect::from_min_max(Pos2::new(all.max.x - rail_w, all.min.y), all.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rail), |ui| {
            egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.set_min_size(rail.size() - Vec2::new(20.0, 12.0));
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if Self::icon(ui, p, Icon::Back, p.on_surface).clicked() {
                            self.back(now);
                        }
                        ui.label(RichText::new(name).text_style(touch_theme::title()).color(p.on_surface));
                    });
                    let (txt, c) = self.chip(p, now);
                    ui.label(RichText::new(txt).text_style(TextStyle::Small).color(c));
                    let w = ui.available_width();
                    let label = if self.control { "Release" } else { "Take control" };
                    let b = if self.control { touch_theme::tonal(p, label) } else { touch_theme::primary(p, label) };
                    if ui.add_sized([w, TOUCH], b).clicked() {
                        self.toggle_control(now);
                    }
                    ui.add_enabled_ui(self.control, |ui| {
                        if ui.add_sized([w, TOUCH], touch_theme::outlined(p, "Keyboard")).clicked() {
                            self.keyboard = !self.keyboard;
                            self.kb_focus = self.keyboard;
                        }
                        if ui.add_sized([w, TOUCH], touch_theme::outlined(p, "Keys")).clicked() {
                            self.open(Sheet::Keys);
                        }
                    });
                    if ui.add_sized([w, TOUCH], touch_theme::outlined(p, "Full screen")).clicked() {
                        self.full = true;
                        self.bars = true;
                    }
                    if ui.add_sized([w, TOUCH], touch_theme::tonal(p, "More")).clicked() {
                        self.open(Sheet::More);
                    }
                });
            });
        });
    }

    /// The real box's picture (live.rs), when box `i` is the real one and signed in.
    /// How the picture is scaled: smooth, or sharp pixels ("Smooth when resized" off).
    pub fn texture_options(&self) -> egui::TextureOptions {
        if self.smooth { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST }
    }

    fn real_picture(&mut self, ui: &mut egui::Ui, i: usize, r: Rect) -> bool {
        let opts = self.texture_options();
        let Some(real) = self.real.as_mut() else { return false };
        if real.idx != i {
            return false;
        }
        let Some(token) = real.token.clone() else { return false };
        if real.live.is_none() {
            real.live = Some(live::start(&real.addr, &real.fp, real.tunnel.clone(), token, ui.ctx().clone()));
        }
        let lv = real.live.as_ref().unwrap();
        if let Some(f) = lv.frame.lock().unwrap().as_ref()
            && f.seq != real.tex_seq
        {
            let img = egui::ColorImage::from_rgba_unmultiplied([f.w, f.h], &f.rgba);
            match real.tex.as_mut() {
                Some(t) => t.set(img, opts),
                None => real.tex = Some(ui.ctx().load_texture("box-picture", img, opts)),
            }
            real.tex_seq = f.seq;
        }
        let pt = ui.painter();
        pt.rect_filled(r, 0.0, Color32::BLACK);
        let st = lv.stats.lock().unwrap().clone();
        match real.tex.as_ref() {
            Some(t) => {
                let [w, h] = t.resolution();
                let pic = fit(r, Vec2::new(w as f32, h as f32) / ui.ctx().pixels_per_point(), self.scaling);
                pt.image(t.id(), pic, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                pt.text(r.center(), Align2::CENTER_CENTER, &st.state, egui::FontId::proportional(16.0), Color32::from_gray(210));
            }
        }
        if self.stats || real.tex.is_none() {
            let s = format!(
                "{} · {}{}\n{} · input {}\nvideo frames {} in, {} shown ({:.1} fps) · errors {}\naudio packets {} · {:.1} MB · first picture {} ms",
                st.server.trim(),
                st.state,
                if st.route.is_empty() { String::new() } else { format!(" · {}", st.route) },
                st.video,
                st.input,
                st.frames_in,
                st.frames_decoded,
                st.fps_now(std::time::Instant::now()),
                st.decode_errors,
                st.audio_packets,
                st.bytes as f64 / 1e6,
                st.first_frame_ms.map_or("–".into(), |v| v.to_string())
            );
            let g = pt.layout_no_wrap(s, egui::FontId::monospace(11.0), Color32::WHITE);
            let br = Rect::from_min_size(r.min + Vec2::splat(8.0), g.size() + Vec2::splat(12.0));
            pt.rect_filled(br, CornerRadius::same(8), Color32::from_black_alpha(170));
            pt.galley(br.min + Vec2::splat(6.0), g, Color32::WHITE);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        true
    }

    /// The box's picture: here a test pattern (the real app draws the decoded frame).
    fn picture(&self, ui: &mut egui::Ui, p: &Palette, r: Rect, now: f64) {
        let pt = ui.painter();
        pt.rect_filled(r, 0.0, Color32::BLACK);
        let pic = fit(r, Vec2::new(1280.0, 720.0) / ui.ctx().pixels_per_point(), self.scaling);
        let bars = [0xC0C0C0, 0xC0C000, 0x00C0C0, 0x00C000, 0xC000C0, 0xC00000, 0x0000C0];
        let w = pic.width() / bars.len() as f32;
        for (k, c) in bars.iter().enumerate() {
            let x = pic.left() + k as f32 * w;
            pt.rect_filled(Rect::from_min_size(Pos2::new(x, pic.top()), Vec2::new(w + 0.5, pic.height() * 0.75)), 0.0, rgb(*c));
        }
        pt.rect_filled(Rect::from_min_max(Pos2::new(pic.left(), pic.top() + pic.height() * 0.75), pic.max), 0.0, rgb(0x101010));
        pt.text(
            pic.center_bottom() - Vec2::new(0.0, pic.height() * 0.12),
            Align2::CENTER_CENTER,
            "Sample picture (mock)",
            egui::FontId::proportional(14.0),
            Color32::from_gray(200),
        );
        if self.stats {
            let s = format!(
                "H.264 1920×1080 · {} fps · 6.0 Mbit/s\ndecode errors 0 · skipped 0 · audio 120 ms\nEncrypted (TLS, certificate pinned)",
                30 - (now as i32 % 2)
            );
            let g = pt.layout_no_wrap(s, egui::FontId::monospace(12.0), Color32::WHITE);
            let br = Rect::from_min_size(pic.min + Vec2::splat(8.0), g.size() + Vec2::splat(12.0));
            pt.rect_filled(br, CornerRadius::same(8), Color32::from_black_alpha(170));
            pt.galley(br.min + Vec2::splat(6.0), g, Color32::WHITE);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        if self.control {
            pt.rect_stroke(pic, 0.0, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        }
    }

    fn control_bar(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        ui.add_space(8.0);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let label = if self.control { "Release" } else { "Take control" };
                let b = if self.control { touch_theme::tonal(p, label) } else { touch_theme::primary(p, label) };
                if ui.add(b).clicked() {
                    self.toggle_control(now);
                }
                ui.add_enabled_ui(self.control, |ui| {
                    if ui.add(touch_theme::outlined(p, "Keyboard")).clicked() {
                        self.keyboard = !self.keyboard;
                        self.kb_focus = self.keyboard;
                    }
                    if ui.add(touch_theme::outlined(p, "Keys")).clicked() {
                        self.open(Sheet::Keys);
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Self::icon(ui, p, Icon::More, p.on_surface).clicked() {
                        self.open(Sheet::More);
                    }
                });
            });
        });
    }

    /// Keys a phone keyboard lacks, with sticky modifiers (as the web preview).
    /// The keyboard bar: the field the phone's keyboard types into, then the keys it has none of.
    fn keyboard_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if !self.kb_one_row {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                self.typing_field(ui, f32::INFINITY);
            });
        }
        egui::ScrollArea::horizontal().id_salt("kbbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                if self.kb_one_row {
                    self.typing_field(ui, 220.0);
                }
                self.key_buttons(ui, p);
            });
        });
    }

    /// The field the phone's keyboard types into: each frame's text goes to the box
    /// and the field empties again; Enter, and Backspace on the empty field, go as keys.
    fn typing_field(&mut self, ui: &mut egui::Ui, width: f32) {
        let now = ui.input(|i| i.time);
        let (enter, back) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Backspace)));
        let was_empty = self.typed.is_empty();
        let r = touch_field(
            ui,
            egui::TextEdit::singleline(&mut self.typed)
                // One id wherever the bar puts the field (one row or two), so it keeps focus
                // and the phone's keyboard stays up when the layout changes under it.
                .id(egui::Id::NULL.with("tapkvm-typing"))
                .hint_text("Type here")
                .desired_width(width.min(ui.available_width() - 12.0))
                .min_size(Vec2::new(0.0, TOUCH))
                .margin(egui::Margin::symmetric(14, 14)),
        );
        if std::mem::take(&mut self.kb_focus) {
            r.request_focus();
        }
        let mut events = typed_events(&std::mem::take(&mut self.typed), &self.sticky);
        if !events.is_empty() {
            self.sticky.clear();
        }
        if r.lost_focus() && enter {
            events.extend(key_press(&std::mem::take(&mut self.sticky), "Enter"));
            r.request_focus(); // stay ready for the next line
        } else if r.has_focus() && back && was_empty {
            events.extend(key_press(&std::mem::take(&mut self.sticky), "Backspace"));
        }
        self.send_keys(events, now);
    }

    fn send_keys(&mut self, events: Vec<Control>, now: f64) {
        if events.is_empty() {
            return;
        }
        match self.real_live() {
            Some(lv) if self.control => events.into_iter().for_each(|c| lv.control(c)),
            Some(_) => self.say("Take control first", now),
            None => {}
        }
    }

    fn key_buttons(&mut self, ui: &mut egui::Ui, p: &Palette) {
        for (label, code, sticky) in [
            ("Esc", "Escape", false),
            ("Tab", "Tab", false),
            ("Ctrl", "ControlLeft", true),
            ("Alt", "AltLeft", true),
            ("Shift", "ShiftLeft", true),
            ("Win", "MetaLeft", true),
            ("Left", "ArrowLeft", false),
            ("Up", "ArrowUp", false),
            ("Down", "ArrowDown", false),
            ("Right", "ArrowRight", false),
            ("Del", "Delete", false),
            ("F1", "F1", false),
            ("F2", "F2", false),
            ("F5", "F5", false),
            ("F12", "F12", false),
        ] {
            let on = self.sticky.contains(code);
            let b = if on { touch_theme::primary(p, label) } else { touch_theme::outlined(p, label) };
            if ui.add(b).clicked() {
                if !sticky {
                    // The key is pressed with the modifiers that are on, which it uses up.
                    let events = key_press(&std::mem::take(&mut self.sticky), code);
                    let now = ui.input(|i| i.time);
                    self.send_keys(events, now);
                } else if !self.sticky.remove(code) {
                    self.sticky.insert(code);
                }
            }
        }
        if ui.add(touch_theme::tonal(p, "Type text…")).clicked() {
            self.open(Sheet::Text);
        }
    }

    /// Full screen: one floating bar with every control, scrolling sideways; it hides itself
    /// after a few seconds without a touch and comes back with a tap on the picture.
    fn dock(&mut self, ctx: &egui::Context, p: &Palette, inner: Rect, now: f64) {
        if self.sheet.is_some() {
            self.bars_at = now;
        }
        if self.bars && now - self.bars_at > 4.0 {
            self.bars = false;
        }
        let t = ctx.animate_bool_with_time_and_easing(Id::unique("dock"), self.bars, 0.2, egui::emath::easing::cubic_out);
        if t <= 0.0 {
            return;
        }
        let w = (inner.width() - 24.0).max(200.0);
        let pos = Pos2::new(inner.center().x, inner.bottom() - 12.0 + (1.0 - t) * 90.0);
        let shown = egui::Area::new(Id::unique("dock"))
            .order(Order::Foreground)
            .constrain(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui.set_opacity(t);
                ui.set_max_width(w);
                egui::Frame::new()
                    .fill(p.surface.gamma_multiply(0.94))
                    .corner_radius(255)
                    .stroke(egui::Stroke::new(1.0, p.outline))
                    .inner_margin(6)
                    .show(ui, |ui| {
                        egui::ScrollArea::horizontal().id_salt("dock-scroll").max_width(w - 12.0).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let label = if self.control { "Release" } else { "Take control" };
                                let b = if self.control { touch_theme::tonal(p, label) } else { touch_theme::primary(p, label) };
                                if ui.add(b).clicked() {
                                    self.toggle_control(now);
                                }
                                if self.control {
                                    self.key_buttons(ui, p);
                                    if ui.add(touch_theme::outlined(p, "Keys")).clicked() {
                                        self.open(Sheet::Keys);
                                    }
                                }
                                let b =
                                    if self.stats { touch_theme::primary(p, "Statistics") } else { touch_theme::outlined(p, "Statistics") };
                                if ui.add(b).clicked() {
                                    self.stats = !self.stats;
                                }
                                if ui.add(touch_theme::outlined(p, "Exit full screen")).clicked() {
                                    self.full = false;
                                }
                                if Self::icon(ui, p, Icon::More, p.on_surface).clicked() {
                                    self.open(Sheet::More);
                                }
                            });
                        });
                    });
            });
        if shown.response.contains_pointer()
            || ctx.input(|i| i.pointer.any_down())
                && shown.response.rect.contains(ctx.input(|i| i.pointer.interact_pos().unwrap_or_default()))
        {
            self.bars_at = now;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }

    // ------------------------------------------------------------ overlays

    fn open(&mut self, s: Sheet) {
        if s == Sheet::Scan && self.sheet != Some(Sheet::Scan) {
            (self.camera, self.preview, self.scan_note) = (Camera::Starting, None, None);
        }
        self.sheet = Some(s);
        self.last_sheet = s;
        self.show_secret = false;
    }

    fn drawer_ui(&mut self, ctx: &egui::Context, p: &Palette, full: Rect, inner: Rect, now: f64) {
        let t = ctx.animate_bool_with_time_and_easing(Id::unique("drawer"), self.drawer, 0.22, egui::emath::easing::cubic_out);
        if t <= 0.0 {
            return;
        }
        let scrim = egui::Area::new(Id::unique("drawer-scrim")).order(Order::Middle).fixed_pos(full.min).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(full.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha((110.0 * t) as u8));
            resp
        });
        if scrim.inner.clicked() {
            self.drawer = false;
        }
        let w = (full.width() * 0.84).min(320.0);
        let x = full.left() - w * (1.0 - t);
        egui::Area::new(Id::unique("drawer")).order(Order::Foreground).fixed_pos(Pos2::new(x, full.top())).show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.surface)
                .corner_radius(CornerRadius { nw: 0, sw: 0, ne: 20, se: 20 })
                .inner_margin(egui::Margin { left: 12, right: 12, top: (inner.top() - full.top() + 8.0) as i8, bottom: 12 })
                .show(ui, |ui| {
                    ui.set_width(w - 24.0);
                    // As tall as the screen and no taller: the entries scroll (a phone on its side).
                    let h = full.height() - (inner.top() - full.top()) - 20.0;
                    ui.set_min_height(h);
                    ui.set_max_height(h);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("TapKVM").text_style(TextStyle::Heading).color(p.on_surface));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if Self::icon(ui, p, Icon::Close, p.on_surface_variant).clicked() {
                                self.drawer = false;
                            }
                        });
                    });
                    ui.label(
                        RichText::new(concat!("Client ", env!("CARGO_PKG_VERSION"), " · Android"))
                            .text_style(TextStyle::Small)
                            .color(p.on_surface_variant),
                    );
                    egui::ScrollArea::vertical().id_salt("drawer-scroll").show(ui, |ui| {
                        Self::section(ui, p, "BOXES");
                        for (i, b) in self.boxes.clone().iter().enumerate() {
                            if Self::row(ui, p, &b.0, Some(b.2.words()), None).clicked() {
                                self.drawer = false;
                                if b.2 == Status::Online {
                                    self.screen = Screen::Box(i);
                                }
                            }
                        }
                        if Self::row(ui, p, "Add a box", None, None).clicked() {
                            self.drawer = false;
                            self.screen = Screen::List;
                        }
                        if Self::row(ui, p, "Scan pairing code", None, None).clicked() {
                            self.drawer = false;
                            self.open(Sheet::Scan);
                        }
                        Self::section(ui, p, "APP");
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            ui.label(RichText::new("Theme").color(p.on_surface));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (c, l) in [(Some(true), "Dark"), (Some(false), "Light"), (None, "Auto")] {
                                    let b = if self.choice == c { touch_theme::primary(p, l) } else { touch_theme::outlined(p, l) };
                                    if ui.add(b.min_size(Vec2::new(56.0, TOUCH))).clicked() {
                                        self.choice = c;
                                    }
                                }
                            });
                        });
                        if !self.samples {
                            Self::row(ui, p, "About TapKVM client", Some(env!("CARGO_PKG_VERSION")), None);
                        }
                        for (label, msg) in [
                            ("Preferences…", "Preferences: the desktop's own settings"),
                            ("Check for a newer version", "Asking the box, then GitHub…"),
                            ("Keyboard shortcuts", "Shortcuts work with a hardware keyboard"),
                            ("About TapKVM client", "TapKVM client for Android (mock)"),
                        ]
                        .into_iter()
                        .take(if self.samples { 4 } else { 0 })
                        {
                            if Self::row(ui, p, label, None, None).clicked() {
                                self.say(msg, now);
                                self.drawer = false;
                            }
                        }
                        egui::CollapsingHeader::new(RichText::new("Diagnostics").color(p.on_surface_variant)).show(ui, |ui| {
                            for l in &self.report {
                                ui.label(RichText::new(l).text_style(TextStyle::Small).color(p.on_surface_variant));
                            }
                        });
                    });
                });
        });
    }

    fn sheet_ui(&mut self, ctx: &egui::Context, p: &Palette, full: Rect, inner: Rect, now: f64) {
        let t = ctx.animate_bool_with_time_and_easing(Id::unique("sheet"), self.sheet.is_some(), 0.22, egui::emath::easing::cubic_out);
        if t <= 0.0 {
            return;
        }
        let scrim = egui::Area::new(Id::unique("sheet-scrim")).order(Order::Middle).fixed_pos(full.min).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(full.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha((110.0 * t) as u8));
            resp
        });
        if scrim.inner.clicked() {
            self.sheet = None;
        }
        let max_h = (inner.height() * 0.75).max(200.0);
        self.sheet_room = max_h;
        let sw = self.lay.sheet_width.min(full.width());
        // Anchored by its bottom edge so it grows upward to fit; it slides in from below.
        // Its bottom sits on the content edge: above the navigation bar, or above Android's
        // keyboard while it is open (adjustResize shrinks the content rect).
        let slide = (full.bottom() - inner.bottom() + self.sheet_h) * (1.0 - t);
        let bottom = Pos2::new(full.center().x, inner.bottom() + slide);
        let shown = egui::Area::new(Id::unique("sheet"))
            .order(Order::Foreground)
            .constrain(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(bottom)
            .default_size(Vec2::new(sw, max_h))
            .show(ctx, |ui| {
                // An area's room is last frame's size; give it the full allowed height so the
                // sheet can grow when its content does (a result arrives, an error shows).
                ui.set_max_height(max_h + 80.0);
                ui.set_max_width(sw);
                egui::Frame::new()
                    .fill(p.surface)
                    .corner_radius(CornerRadius { nw: 20, ne: 20, sw: 0, se: 0 })
                    .inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 8 })
                    .show(ui, |ui| {
                        ui.set_width(sw - 24.0);
                        // The handle.
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), Sense::hover());
                        ui.painter().rect_filled(Rect::from_center_size(r.center(), Vec2::new(36.0, 4.0)), 2.0, p.outline);
                        egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| match self.last_sheet {
                            Sheet::More => self.more(ui, p, now),
                            Sheet::PictureSize => self.picture_size(ui, p),
                            Sheet::Keys => self.keys(ui, p, now),
                            Sheet::Text => self.type_text(ui, p, now),
                            Sheet::Trust => self.trust(ui, p, now),
                            Sheet::SignIn => self.sign_in(ui, p, now),
                            Sheet::Scan => self.scanner(ui, p),
                            Sheet::Pair => self.pair_ui(ui, p, now),
                            Sheet::Remove => self.remove_ui(ui, p),
                            Sheet::Tunnel => self.tunnel_ui(ui, p, now),
                        });
                    });
            });
        // The sheet's surface continues down behind the navigation bar or the keyboard.
        let r = shown.response.rect;
        ctx.layer_painter(shown.response.layer_id).rect_filled(
            Rect::from_min_max(Pos2::new(r.left(), r.bottom() - 1.0), Pos2::new(r.right(), full.bottom() + slide)),
            0.0,
            p.surface,
        );
        let h = shown.response.rect.height();
        // Its content changed size: place it again next frame (it was cut off).
        let moved = (h - self.sheet_h).abs() > 0.5;
        self.sheet_h = h;
        if t < 1.0 || moved {
            ctx.request_repaint();
        }
    }

    /// Edit a kept box, as the desktop's Server settings: its name, its internet address
    /// (the tunnel's host name, D159, for when the box does not answer on this network;
    /// private, so never shown: empty keeps the saved one), and Remove.
    fn tunnel_ui(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        let Some(i) = self.tunnel_for.filter(|&i| i < self.boxes.len()) else {
            self.sheet = None;
            return;
        };
        ui.label(RichText::new(format!("Edit {}", self.boxes[i].0)).text_style(touch_theme::title()).color(p.on_surface));
        ui.label(RichText::new("Name").color(p.on_surface_variant));
        touch_field(
            ui,
            egui::TextEdit::singleline(&mut self.edit_name)
                .char_limit(64)
                .desired_width(f32::INFINITY)
                .min_size(Vec2::new(0.0, TOUCH))
                .margin(egui::Margin::symmetric(14, 14)),
        );
        ui.label(RichText::new("Internet address").color(p.on_surface_variant));
        ui.label(
            RichText::new(
                "Only for using the box away from home through its Cloudflare tunnel: the host name from its admin page \
                 (Settings, Network, Remote access). The app tries this network first and uses it only when the box does not answer.",
            )
            .text_style(TextStyle::Small)
            .color(p.on_surface_variant),
        );
        let hint = if self.tunnel_saved { "Saved. Type a new one to replace it." } else { "Optional, e.g. kvm.example.com" };
        secret_field(ui, p, &mut self.tunnel_text, hint, &mut self.show_secret);
        if let Some(e) = self.tunnel_err {
            ui.label(RichText::new(e).color(p.error));
        }
        ui.horizontal(|ui| {
            if ui.add(touch_theme::primary(p, "Save")).clicked() {
                let name = self.edit_name.trim().to_string();
                match tapkvm_reach::tunnel_host(&self.tunnel_text) {
                    _ if name.is_empty() => self.tunnel_err = Some("Give the box a name."),
                    Err(e) => self.tunnel_err = Some(e),
                    Ok(t) => {
                        let addr = self.boxes[i].1.clone();
                        self.boxes[i].0 = name.clone();
                        if let Some(b) = self.saved.iter_mut().find(|b| same_box(&b.addr, &addr)) {
                            b.name = name.clone();
                            if t.is_some() {
                                b.tunnel = t.clone();
                            }
                        }
                        self.persist();
                        if let (Some(r), Some(_)) = (self.real.as_mut().filter(|r| r.idx == i), &t) {
                            r.tunnel = t;
                        }
                        self.checker.refresh();
                        self.sheet = None;
                        self.say(format!("Saved {name}"), now);
                    }
                }
            }
            if ui.add(touch_theme::outlined(p, "Cancel")).clicked() {
                self.sheet = None;
            }
        });
        ui.add_space(12.0);
        if ui.add(touch_theme::outlined(p, "Remove this box")).clicked() {
            self.removing = Some(i);
            self.open(Sheet::Remove);
        }
    }

    /// Remove a kept box: as the desktop's Forget, after asking.
    fn remove_ui(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let Some(i) = self.removing.filter(|&i| i < self.boxes.len()) else {
            self.sheet = None;
            return;
        };
        let name = self.boxes[i].0.clone();
        ui.label(RichText::new(format!("Remove {name}?")).text_style(touch_theme::title()).color(p.on_surface));
        ui.label(
            RichText::new(
                "Its address, certificate and sign-in are removed from this phone. To connect again you add it and sign in again. \
                 The device stays listed on the box until an admin removes it there.",
            )
            .color(p.on_surface_variant),
        );
        ui.horizontal(|ui| {
            if ui.add(touch_theme::primary(p, "Remove")).clicked() {
                self.forget(i);
                self.sheet = None;
            }
            if ui.add(touch_theme::outlined(p, "Cancel")).clicked() {
                self.sheet = None;
            }
        });
    }

    /// Box `i` leaves the list and the kept file (its sealed token with it).
    fn forget(&mut self, i: usize) {
        if self.real.as_ref().is_some_and(|r| r.idx == i) {
            self.leave_box();
            self.real = None;
        }
        let addr = self.boxes.remove(i).1;
        if let Some(r) = self.real.as_mut().filter(|r| r.idx > i) {
            r.idx -= 1;
        }
        self.saved.retain(|b| !same_box(&b.addr, &addr));
        self.persist();
        self.removing = None;
    }

    /// Picture size: the four choices, the current one marked.
    fn picture_size(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.label(RichText::new("Picture size").text_style(touch_theme::title()).color(p.on_surface));
        for (i, l) in SIZES.iter().enumerate() {
            let mark = if i == self.scaling { Some("Selected") } else { None };
            if Self::row(ui, p, l, mark, None).clicked() {
                self.scaling = i;
                self.sheet = None;
            }
        }
    }

    /// The desktop menus (File, View, Control, Sound, Help) with the same entries.
    fn more(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        Self::section(ui, p, "VIEW");
        if Self::row(ui, p, "Full screen", None, Some(self.full)).clicked() {
            self.full = !self.full;
            self.bars = true;
            self.sheet = None;
        }
        if Self::row(ui, p, "Picture size", Some(SIZES[self.scaling]), None).clicked() {
            self.open(Sheet::PictureSize);
        }
        let samples = self.samples;
        if Self::row(ui, p, "Smooth when resized", None, Some(self.smooth)).clicked() {
            self.smooth = !self.smooth;
        }
        if Self::row(ui, p, "Landscape when watching", None, Some(self.landscape)).clicked() {
            self.landscape = !self.landscape;
        }
        if Self::row(ui, p, "Statistics", None, Some(self.stats)).clicked() {
            self.stats = !self.stats;
        }
        let levels = ["Automatic", "1920×1080 at 30 fps, 6 Mbit/s", "1280×720 at 60 fps, 4 Mbit/s", "1280×720 at 30 fps, 2 Mbit/s"];
        if samples && Self::row(ui, p, "Stream quality", Some(levels[self.quality]), None).clicked() {
            self.quality = (self.quality + 1) % levels.len();
        }
        if Self::row(ui, p, "Refresh the picture", None, None).clicked() {
            match self.real_live() {
                Some(lv) => lv.control(Control::RequestKeyframe),
                None => self.say("Asked the box for a new keyframe", now),
            }
            self.sheet = None;
        }
        Self::section(ui, p, "CONTROL");
        let label = if self.control { "Release control" } else { "Take control" };
        if Self::row(ui, p, label, None, None).clicked() {
            self.toggle_control(now);
            self.sheet = None;
        }
        if Self::row(ui, p, "Send keys", Some(&format!("{} combinations", kvm_input::SPECIAL_KEYS.len())), None).clicked() {
            self.open(Sheet::Keys);
        }
        if Self::row(ui, p, "Type text…", None, None).clicked() {
            self.open(Sheet::Text);
        }
        // What the box cannot do from a phone yet: only in the dev build, with its sample answers.
        if !samples {
            if Self::row(ui, p, "Servers (disconnect)", None, None).clicked() {
                self.sheet = None;
                self.leave_box();
            }
            return;
        }
        if Self::row(ui, p, "Type the clipboard", None, None).clicked() {
            self.say("The box types the clipboard on the source", now);
        }
        if Self::row(ui, p, "Macros", Some("2 saved"), None).clicked() {
            self.say("Macros: the box's saved ones", now);
        }
        if Self::row(ui, p, "Reset the pointer position", None, None).clicked() {
            self.say("Pointer moved to the corner", now);
        }
        if Self::row(ui, p, "Mouse type", Some(if self.relative { "Relative" } else { "Absolute" }), None).clicked() {
            self.relative = !self.relative;
            self.say("The box asks first: the source sees the mouse unplugged and plugged in", now);
        }
        if Self::row(ui, p, "Wake over the network", None, None).clicked() {
            self.say("Wake-on-LAN sent", now);
        }
        if Self::row(ui, p, "Press the power button…", None, None).clicked() {
            self.say("Asks before pressing (Server settings)", now);
        }
        Self::section(ui, p, "SOUND");
        if Self::row(ui, p, "Mute", None, Some(self.muted)).clicked() {
            self.muted = !self.muted;
        }
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(RichText::new("Volume").color(p.on_surface));
            ui.spacing_mut().slider_width = (ui.available_width() - 80.0).max(80.0);
            ui.add_enabled(!self.muted, egui::Slider::new(&mut self.volume, 0.0..=1.0).show_value(false));
            ui.label(RichText::new(format!("{:.0} %", self.volume * 100.0)).color(p.on_surface_variant));
        });
        Self::section(ui, p, "FILE");
        if Self::row(ui, p, "Save snapshot", None, None).clicked() {
            self.say("Saved to Pictures/TapKVM", now);
        }
        let rec = if self.recording { "Stop recording" } else { "Start recording" };
        if Self::row(ui, p, rec, None, None).clicked() {
            self.recording = !self.recording;
            self.say(if self.recording { "Recording…" } else { "Saved to Movies/TapKVM" }, now);
        }
        for (l, m) in [
            ("Connection details…", "Server, version, encryption, fingerprint"),
            ("Server settings…", "Connection, Picture, Sound, Keyboard and mouse"),
            ("Open the box's admin page", "Opens the browser"),
        ] {
            if Self::row(ui, p, l, None, None).clicked() {
                self.say(m, now);
            }
        }
        if Self::row(ui, p, "Servers (disconnect)", None, None).clicked() {
            self.sheet = None;
            self.leave_box();
        }
    }

    /// First contact, as the desktop: show the certificate's fingerprint; Accept pins it.
    fn trust(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        let Some((addr, slot)) = self.contact.clone() else { return };
        ui.label(RichText::new("Check the certificate").text_style(touch_theme::title()).color(p.on_surface));
        let res = slot.lock().unwrap().clone();
        match res {
            None => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().color(p.accent));
                    ui.label(RichText::new(format!("Contacting {addr}…")).color(p.on_surface_variant));
                });
                ui.ctx().request_repaint();
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("Could not reach {addr}: {e}")).color(p.error));
                if ui.add(touch_theme::outlined(p, "Close")).clicked() {
                    self.sheet = None;
                }
            }
            Some(Ok((name, proto, fp, said))) => {
                ui.label(RichText::new(format!("{name} · protocol {proto}")).color(p.on_surface));
                ui.label(
                    RichText::new("TapKVM boxes use their own certificate. Accept only if this matches the box's dashboard.")
                        .text_style(TextStyle::Small)
                        .color(p.on_surface_variant),
                );
                egui::Frame::new().fill(p.surface_container).corner_radius(12).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(tls::pretty(&fp)).monospace().color(p.on_surface));
                });
                // The box reports the certificate it has; another one here means something
                // between this phone and the box answered for it.
                let differs = !said.is_empty() && tls::normalize_fp(&said) != fp;
                if !said.is_empty() {
                    let (t, c) = if differs {
                        (
                            "The box reports a different fingerprint: something between this phone and the box answered. Do not accept.",
                            p.error,
                        )
                    } else {
                        ("The box reports the same fingerprint.", p.success)
                    };
                    ui.label(RichText::new(t).text_style(TextStyle::Small).color(c));
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(!differs, touch_theme::primary(p, "Accept")).clicked() {
                        self.boxes.push((name.clone(), addr.clone(), Status::Offline, None));
                        self.set_real(Real {
                            idx: self.boxes.len() - 1,
                            addr: addr.clone(),
                            fp: fp.clone(),
                            user: String::new(),
                            pass: String::new(),
                            totp: String::new(),
                            signing: None,
                            token: None,
                            live: None,
                            tex: None,
                            tex_seq: 0,
                            tunnel: None,
                        });
                        self.keep(crate::store::Saved {
                            name: name.clone(),
                            addr: addr.clone(),
                            fp: fp.clone(),
                            token: None,
                            tunnel: None,
                        });
                        self.address.clear();
                        self.open(Sheet::SignIn);
                        self.say(format!("{name} added and its certificate pinned. Sign in next."), now);
                    }
                    if ui.add(touch_theme::outlined(p, "Reject")).clicked() {
                        self.sheet = None;
                    }
                });
            }
        }
    }

    /// Sign in as on the desktop: username, password, authenticator code if the account has one.
    fn sign_in(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        let Some(r) = self.real.as_mut() else { return };
        let name = self.boxes[r.idx].0.clone();
        ui.label(RichText::new(format!("Sign in to {name}")).text_style(touch_theme::title()).color(p.on_surface));
        ui.label(
            RichText::new("The password is not kept: the box gives this phone a device token.")
                .text_style(TextStyle::Small)
                .color(p.on_surface_variant),
        );
        let field = |ui: &mut egui::Ui, v: &mut String, hint: &str, secret: bool| {
            touch_field(
                ui,
                egui::TextEdit::singleline(v)
                    .password(secret)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY)
                    .min_size(Vec2::new(0.0, TOUCH))
                    .margin(egui::Margin::symmetric(14, 14)),
            )
        };
        field(ui, &mut r.user, "Username", false);
        secret_field(ui, p, &mut r.pass, "Password", &mut self.show_secret);
        field(ui, &mut r.totp, "Authenticator code (if the account has one)", false);
        let busy = r.signing.as_ref().is_some_and(|s| s.lock().unwrap().is_none());
        if let Some(res) = r.signing.as_ref().and_then(|s| s.lock().unwrap().clone()) {
            match res {
                Ok(token) => {
                    r.token = Some(token.clone());
                    r.pass.clear();
                    r.signing = None;
                    let (idx, addr, fp, tunnel) = (r.idx, r.addr.clone(), r.fp.clone(), r.tunnel.clone());
                    self.boxes[idx].2 = Status::Online;
                    self.sheet = None;
                    self.keep(crate::store::Saved { name: self.boxes[idx].0.clone(), addr, fp, token: Some(token), tunnel });
                    self.say(format!("Signed in to {name}"), now);
                    return;
                }
                Err(e) => {
                    ui.label(RichText::new(e).color(p.error));
                }
            }
        }
        ui.horizontal(|ui| {
            let ok = !busy && !r.user.trim().is_empty() && !r.pass.is_empty();
            if ui.add_enabled(ok, touch_theme::primary(p, if busy { "Signing in…" } else { "Sign in" })).clicked() {
                let slot: live::Slot<String> = Default::default();
                let (s2, a, f, u, pw, t) =
                    (slot.clone(), r.addr.clone(), r.fp.clone(), r.user.trim().to_string(), r.pass.clone(), r.totp.clone());
                std::thread::spawn(move || {
                    let res = live::sign_in(&a, &f, &u, &pw, &t);
                    *s2.lock().unwrap() = Some(res);
                });
                r.signing = Some(slot);
            }
            if busy {
                ui.add(egui::Spinner::new().color(p.accent));
                ui.ctx().request_repaint();
            }
            if ui.add(touch_theme::outlined(p, "Later")).clicked() {
                self.sheet = None;
            }
        });
    }

    /// The camera's view and what it read; a picture of the code instead.
    fn scanner(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.label(RichText::new("Scan the pairing code").text_style(touch_theme::title()).color(p.on_surface));
        ui.label(
            RichText::new("The box's admin page shows it under Clients › Add client.")
                .text_style(TextStyle::Small)
                .color(p.on_surface_variant),
        );
        let w = ui.available_width();
        // As large as fits, with room left for the text and buttons under it (a phone on its side).
        let h = (w * 0.75).min(360.0).min(self.sheet_room - 150.0).max(96.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        let pt = ui.painter().clone();
        pt.rect_filled(r, CornerRadius::same(16), Color32::from_gray(12));
        if let Some((g, fresh)) = self.preview.as_mut() {
            let img = egui::ColorImage::from_gray([g.w, g.h], &g.px);
            if std::mem::take(fresh) || self.preview_tex.is_none() {
                match self.preview_tex.as_mut() {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => self.preview_tex = Some(ui.ctx().load_texture("scanner", img, egui::TextureOptions::LINEAR)),
                }
            }
            if let Some(t) = &self.preview_tex {
                let [tw, th] = t.resolution();
                pt.image(
                    t.id(),
                    fit(r, Vec2::new(tw as f32, th as f32), 1),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            // The viewfinder: four corners around the middle.
            let v = Rect::from_center_size(r.center(), Vec2::splat(r.height() * 0.7));
            let len = v.width() * 0.18;
            let st = Stroke::new(4.0, p.accent);
            for (c, dx, dy) in
                [(v.left_top(), 1.0, 1.0), (v.right_top(), -1.0, 1.0), (v.left_bottom(), 1.0, -1.0), (v.right_bottom(), -1.0, -1.0)]
            {
                pt.line_segment([c, c + Vec2::new(dx * len, 0.0)], st);
                pt.line_segment([c, c + Vec2::new(0.0, dy * len)], st);
            }
        } else {
            let msg = match &self.camera {
                Camera::Starting | Camera::Live => "Starting the camera…".to_string(),
                Camera::Denied => {
                    "Camera access is off for TapKVM. Allow it in Android's settings (Apps › TapKVM › Permissions), or choose a picture of the code.".to_string()
                }
                Camera::Failed(e) => format!("The camera could not start: {e}"),
            };
            let g = pt.layout(msg, egui::FontId::proportional(15.0), Color32::from_gray(225), r.width() - 32.0);
            pt.galley(r.center() - g.size() / 2.0, g, Color32::from_gray(225));
        }
        if self.camera == Camera::Live {
            ui.label(RichText::new("Point the camera at the code.").color(p.on_surface_variant));
        }
        if let Some(n) = &self.scan_note {
            ui.label(RichText::new(n).color(p.error));
        }
        ui.horizontal(|ui| {
            if ui.add(touch_theme::tonal(p, "Choose a picture")).clicked() {
                self.requests.push(Request::PickPicture);
            }
            if ui.add(touch_theme::outlined(p, "Cancel")).clicked() {
                self.sheet = None;
            }
        });
    }

    /// Pairing with the box the code names: its certificate is pinned from the code.
    fn pair_ui(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        let Some((l, slot)) = self.pairing.clone() else { return };
        ui.label(RichText::new("Pair with this box").text_style(touch_theme::title()).color(p.on_surface));
        let row = |ui: &mut egui::Ui, k: &str, v: RichText| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(k).color(p.on_surface_variant));
                ui.label(v);
            })
        };
        row(ui, "Address", RichText::new(&l.host).color(p.on_surface));
        row(ui, "Code", RichText::new(format!("{} {}", &l.code[..3], &l.code[3..])).monospace().color(p.on_surface));
        egui::Frame::new().fill(p.surface_container).corner_radius(12).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(tls::pretty(&l.fp)).monospace().text_style(TextStyle::Small).color(p.on_surface));
        });
        ui.label(RichText::new("Certificate pinned from the code: nothing to compare.").text_style(TextStyle::Small).color(p.success));
        ui.label(
            RichText::new(format!("This phone is added to the box as \u{201c}{DEVICE_NAME}\u{201d}. No password is needed or kept."))
                .text_style(TextStyle::Small)
                .color(p.on_surface_variant),
        );
        let res = slot.as_ref().and_then(|s| s.lock().unwrap().clone());
        let busy = slot.is_some() && res.is_none();
        match res {
            Some(Ok(done)) => return self.paired(&l, done, now),
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(p.error));
            }
            None => {}
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, touch_theme::primary(p, if busy { "Pairing…" } else { "Pair" })).clicked() {
                let s: live::Slot<pairing::Paired> = Default::default();
                let (s2, l2) = (s.clone(), l.clone());
                std::thread::spawn(move || *s2.lock().unwrap() = Some(pairing::pair(&l2, DEVICE_NAME)));
                self.pairing = Some((l.clone(), Some(s)));
            }
            if busy {
                ui.add(egui::Spinner::new().color(p.accent));
                ui.ctx().request_repaint();
            }
            if ui.add(touch_theme::outlined(p, "Cancel")).clicked() {
                (self.sheet, self.pairing) = (None, None);
            }
        });
    }

    /// The box said yes: it is added (or updated) with its certificate pinned and the token kept in memory.
    fn paired(&mut self, l: &pairing::PairLink, done: pairing::Paired, now: f64) {
        let idx = match self.boxes.iter().position(|b| same_box(&b.1, &l.host)) {
            Some(i) => i,
            None => {
                self.boxes.push((done.name.clone(), l.host.clone(), Status::Online, None));
                self.boxes.len() - 1
            }
        };
        self.keep(crate::store::Saved {
            name: self.boxes[idx].0.clone(),
            addr: self.boxes[idx].1.clone(),
            fp: l.fp.clone(),
            token: Some(done.token.clone()),
            tunnel: done.tunnel.clone(),
        });
        self.boxes[idx].2 = Status::Online;
        self.set_real(Real {
            idx,
            addr: l.host.clone(),
            fp: l.fp.clone(),
            user: String::new(),
            pass: String::new(),
            totp: String::new(),
            signing: None,
            token: Some(done.token),
            live: None,
            tex: None,
            tex_seq: 0,
            tunnel: done.tunnel.clone(),
        });
        (self.sheet, self.pairing) = (None, None);
        self.say(format!("Paired with {}", done.name), now);
    }

    fn keys(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        ui.label(RichText::new("Send keys").text_style(touch_theme::title()).color(p.on_surface));
        for (label, codes) in kvm_input::SPECIAL_KEYS {
            if Self::row(ui, p, label, None, None).clicked() {
                let events = kvm_input::combo(codes);
                match self.real_live() {
                    Some(lv) if self.control => events.into_iter().for_each(|c| lv.control(c)),
                    Some(_) => self.say("Take control first", now),
                    None => self.say(format!("Sent {label} ({} key events)", events.len()), now),
                }
                self.sheet = None;
            }
        }
    }

    fn type_text(&mut self, ui: &mut egui::Ui, p: &Palette, now: f64) {
        ui.label(RichText::new("Type text on the source").text_style(touch_theme::title()).color(p.on_surface));
        ui.label(
            RichText::new("The box types it key by key in the source's keyboard layout.")
                .text_style(TextStyle::Small)
                .color(p.on_surface_variant),
        );
        secret_field(ui, p, &mut self.text, "Text or password", &mut self.show_secret);
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.text.is_empty(), touch_theme::primary(p, "Send")).clicked() {
                let text = std::mem::take(&mut self.text);
                self.sheet = None;
                match self.real_live() {
                    Some(lv) if self.control => lv.control(Control::KvmText { text }),
                    Some(_) => self.say("Take control first", now),
                    None => self.say(format!("Typed {} characters", text.chars().count()), now),
                }
            }
            if ui.add(touch_theme::outlined(p, "Cancel")).clicked() {
                self.sheet = None;
            }
        });
    }
}

fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// The picture sizes, as the desktop's View menu names them.
const SIZES: [&str; 4] = ["Stretch to window", "Fit to window", "Fill window (crop)", "Actual size (1:1)"];

/// The picture's rectangle in `r` for a picture of `size` points: 0 stretch,
/// 1 fit, 2 fill, 3 actual size (one source pixel per screen pixel).
fn fit(r: Rect, size: Vec2, mode: usize) -> Rect {
    let aspect = size.x / size.y.max(1e-3);
    match mode {
        0 => r,
        3 => Rect::from_center_size(r.center(), size),
        _ => {
            let by_w = Vec2::new(r.width(), r.width() / aspect);
            let by_h = Vec2::new(r.height() * aspect, r.height());
            let fits = by_w.y <= r.height();
            let s = if (mode == 1) == fits { by_w } else { by_h };
            Rect::from_center_size(r.center(), s)
        }
    }
}

/// Whether two addresses name the same box (`host` and `host:443`, any case).
fn same_box(a: &str, b: &str) -> bool {
    live::host_port(a).eq_ignore_ascii_case(&live::host_port(b))
}
