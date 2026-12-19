//! The Android client's look (android/DESIGN.md): a light and a dark theme
//! that follow the system, with large touch targets, one accent colour and
//! short, eased transitions. Pure egui: no Android calls here, so it is
//! tested on the host like the rest of the client (D142).

// On the desktop only the tests use it, until the Android app does (plan §2).
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, Vec2};

/// Every colour role of one theme (DESIGN.md `colors.light` / `colors.dark`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Color32,
    pub surface: Color32,
    pub surface_container: Color32,
    pub outline: Color32,
    pub on_surface: Color32,
    pub on_surface_variant: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub accent_container: Color32,
    pub on_accent_container: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const LIGHT: Palette = Palette {
    background: hex(0xF6F8FA),
    surface: hex(0xFFFFFF),
    surface_container: hex(0xEEF2F6),
    outline: hex(0xC9D2DC),
    on_surface: hex(0x0F172A),
    on_surface_variant: hex(0x475569),
    accent: hex(0x0A6E9C),
    on_accent: hex(0xFFFFFF),
    accent_container: hex(0xD6EEF9),
    on_accent_container: hex(0x063448),
    success: hex(0x166534),
    warning: hex(0x92400E),
    error: hex(0xB91C1C),
};

pub const DARK: Palette = Palette {
    background: hex(0x0B1015),
    surface: hex(0x141B22),
    surface_container: hex(0x1C252F),
    outline: hex(0x2E3A47),
    on_surface: hex(0xE6EDF3),
    on_surface_variant: hex(0x9AA8B6),
    accent: hex(0x5CC8F2),
    on_accent: hex(0x00283B),
    accent_container: hex(0x0C3A52),
    on_accent_container: hex(0xCDEBFA),
    success: hex(0x4ADE80),
    warning: hex(0xFBBF24),
    error: hex(0xF87171),
};

/// The roles by their DESIGN.md names, for the test that keeps both in step.
#[cfg(test)]
pub fn roles(p: &Palette) -> [(&'static str, Color32); 13] {
    [
        ("background", p.background),
        ("surface", p.surface),
        ("surface-container", p.surface_container),
        ("outline", p.outline),
        ("on-surface", p.on_surface),
        ("on-surface-variant", p.on_surface_variant),
        ("accent", p.accent),
        ("on-accent", p.on_accent),
        ("accent-container", p.accent_container),
        ("on-accent-container", p.on_accent_container),
        ("success", p.success),
        ("warning", p.warning),
        ("error", p.error),
    ]
}

/// Dark or light: the person's choice (`Some(dark)`), else the system's,
/// else light (Android's default).
pub fn resolve(choice: Option<bool>, system_dark: Option<bool>) -> bool {
    choice.or(system_dark).unwrap_or(false)
}

/// WCAG 2 contrast ratio of two opaque colours (1 to 21).
#[cfg(test)]
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let lum = |c: Color32| {
        let ch = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.039_28 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

impl Palette {
    /// Between `self` (t = 0) and `other` (t = 1): the theme cross-fade.
    pub fn mix(&self, other: &Palette, t: f32) -> Palette {
        let f = |a, b| mix(a, b, t);
        Palette {
            background: f(self.background, other.background),
            surface: f(self.surface, other.surface),
            surface_container: f(self.surface_container, other.surface_container),
            outline: f(self.outline, other.outline),
            on_surface: f(self.on_surface, other.on_surface),
            on_surface_variant: f(self.on_surface_variant, other.on_surface_variant),
            accent: f(self.accent, other.accent),
            on_accent: f(self.on_accent, other.on_accent),
            accent_container: f(self.accent_container, other.accent_container),
            on_accent_container: f(self.on_accent_container, other.on_accent_container),
            success: f(self.success, other.success),
            warning: f(self.warning, other.warning),
            error: f(self.error, other.error),
        }
    }
}

/// DESIGN.md `spacing.touch`: the smallest control, in points (= dp).
pub const TOUCH: f32 = 48.0;
/// DESIGN.md `motion`, in seconds.
pub const STATE_CHANGE: f32 = 0.12;
pub const THEME_CHANGE: f32 = 0.25;
/// The `title` text style (card headings).
pub fn title() -> TextStyle {
    TextStyle::Name("title".into())
}

/// The egui style for a palette; `dark` picks egui's base visuals and shadows.
pub fn style(p: &Palette, dark: bool) -> egui::Style {
    let mut s = egui::Style::default();
    let v = &mut s.visuals;
    *v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let full = CornerRadius::same(255);
    v.panel_fill = p.background;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.outline);
    v.window_corner_radius = CornerRadius::same(20);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_shadow =
        if dark { Shadow::NONE } else { Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(36) } };
    v.popup_shadow = v.window_shadow;
    v.extreme_bg_color = p.surface_container;
    v.faint_bg_color = p.surface_container;
    v.text_edit_bg_color = Some(p.surface_container);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.accent_container;
    v.selection.stroke = Stroke::new(1.0, p.on_accent_container);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent);
    v.override_text_color = None;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.outline);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.on_surface);
    w.noninteractive.corner_radius = CornerRadius::same(12);
    // Plain buttons are tonal; text fields get a 2 px accent ring when focused.
    let hover = mix(p.accent_container, p.accent, 0.15);
    let press = mix(p.accent_container, p.accent, 0.3);
    for (wv, fill, stroke, grow) in [
        (&mut w.inactive, p.accent_container, Stroke::new(1.0, p.outline), 0.0),
        (&mut w.hovered, hover, Stroke::new(1.0, p.accent), 1.0),
        (&mut w.active, press, Stroke::new(2.0, p.accent), 1.0),
        (&mut w.open, hover, Stroke::new(1.0, p.accent), 0.0),
    ] {
        wv.weak_bg_fill = fill;
        wv.bg_fill = p.surface_container;
        wv.bg_stroke = stroke;
        wv.fg_stroke = Stroke::new(1.5, p.on_accent_container);
        wv.corner_radius = full;
        wv.expansion = grow;
    }
    w.inactive.bg_stroke = Stroke::NONE;
    let sp = &mut s.spacing;
    sp.item_spacing = Vec2::new(12.0, 12.0);
    sp.button_padding = Vec2::new(20.0, 12.0);
    sp.interact_size = Vec2::new(TOUCH, TOUCH);
    sp.window_margin = egui::Margin::same(16);
    sp.menu_margin = egui::Margin::same(8);
    sp.indent = 20.0;
    sp.icon_width = 22.0;
    sp.icon_width_inner = 12.0;
    sp.icon_spacing = 10.0;
    let f = |size| FontId::new(size, FontFamily::Proportional);
    s.text_styles = [
        (TextStyle::Heading, f(28.0)),
        (title(), f(20.0)),
        (TextStyle::Body, f(16.0)),
        (TextStyle::Button, f(15.0)),
        (TextStyle::Small, f(13.0)),
        (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
    ]
    .into();
    s.animation_time = STATE_CHANGE;
    s
}

/// Apply the theme for this frame, cross-fading over THEME_CHANGE when `dark` flips.
/// Returns the palette in use, for the app's own painting.
/// `ui` gets it this frame too (the context's style applies from the next).
pub fn apply(ui: &mut egui::Ui, dark: bool) -> Palette {
    let ctx = ui.ctx().clone();
    let t = ctx.animate_bool_with_time_and_easing(egui::Id::unique("tapkvm-theme"), dark, THEME_CHANGE, egui::emath::easing::cubic_in_out);
    let p = LIGHT.mix(&DARK, t);
    let theme = if t >= 0.5 { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(theme);
    let s = style(&p, t >= 0.5);
    ctx.set_style_of(theme, s.clone());
    ui.set_style(s);
    p
}

// ------------------------------------------------------------ responsive layout

/// Android's window size classes by width (dp): phones, small tablets and
/// foldables, large tablets and desktops (Material 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeClass {
    Compact,
    Medium,
    Expanded,
}

/// How a screen of this size is laid out (sizes in dp = egui points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub class: SizeClass,
    /// Cards per row in the box list.
    pub columns: usize,
    /// The box screen puts its controls in a side rail (landscape, short screens).
    pub side_rail: bool,
    /// Sheets and dialogs are at most this wide, centred.
    pub sheet_width: f32,
    /// Side margin of the content.
    pub margin: f32,
}

pub fn layout(width: f32, height: f32) -> Layout {
    let class = match width {
        w if w < 600.0 => SizeClass::Compact,
        w if w < 840.0 => SizeClass::Medium,
        _ => SizeClass::Expanded,
    };
    let columns = match class {
        SizeClass::Compact => 1,
        SizeClass::Medium => 2,
        SizeClass::Expanded if width >= 1200.0 => 3,
        SizeClass::Expanded => 2,
    };
    Layout {
        class,
        columns,
        // A phone on its side: too short for bars above and below the picture.
        side_rail: height < 480.0 && width > height,
        sheet_width: width.clamp(1.0, 640.0),
        margin: if class == SizeClass::Compact { 16.0 } else { 24.0 },
    }
}

// ------------------------------------------------------------ components

/// The one main action of a screen (DESIGN.md `button-primary`).
pub fn primary<'a>(p: &Palette, text: &str) -> egui::Button<'a> {
    egui::Button::new(egui::RichText::new(text).color(p.on_accent).text_style(TextStyle::Button))
        .fill(p.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(255))
        .min_size(Vec2::new(TOUCH, TOUCH))
}

/// A secondary action (`button-tonal`).
pub fn tonal<'a>(p: &Palette, text: &str) -> egui::Button<'a> {
    egui::Button::new(egui::RichText::new(text).color(p.on_accent_container).text_style(TextStyle::Button))
        .fill(p.accent_container)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(255))
        .min_size(Vec2::new(TOUCH, TOUCH))
}

/// Any other action (`button-outlined`).
pub fn outlined<'a>(p: &Palette, text: &str) -> egui::Button<'a> {
    egui::Button::new(egui::RichText::new(text).color(p.accent).text_style(TextStyle::Button))
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.outline))
        .corner_radius(CornerRadius::same(255))
        .min_size(Vec2::new(TOUCH, TOUCH))
}

/// A card (`card`): surface, outline, 20 px corners, soft shadow in light.
pub fn card(p: &Palette, dark: bool) -> egui::Frame {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.outline))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(egui::Margin::same(16))
        .shadow(if dark { Shadow::NONE } else { Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(20) } })
}

/// Where a box stands, for its status chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Online,
    Connecting,
    Offline,
}

impl Status {
    pub fn words(self) -> &'static str {
        match self {
            Status::Online => "Online",
            Status::Connecting => "Connecting",
            Status::Offline => "Offline",
        }
    }
    pub fn color(self, p: &Palette) -> Color32 {
        match self {
            Status::Online => p.success,
            Status::Connecting => p.warning,
            Status::Offline => p.on_surface_variant,
        }
    }
}

/// How bright the status dot is at `time` seconds: steady, or a gentle
/// 1.2 s pulse while connecting (between 0.45 and 1).
pub fn pulse(status: Status, time: f64) -> f32 {
    match status {
        Status::Connecting => 0.725 + 0.275 * ((time * std::f64::consts::TAU / 1.2).sin() as f32),
        _ => 1.0,
    }
}

/// A status chip: a dot plus the word (colour is never the only signal).
pub fn status_chip(ui: &mut egui::Ui, p: &Palette, status: Status) {
    let a = pulse(status, ui.input(|i| i.time));
    if status == Status::Connecting {
        ui.ctx().request_repaint();
    }
    egui::Frame::new().fill(p.surface_container).corner_radius(CornerRadius::same(255)).inner_margin(egui::Margin::symmetric(10, 4)).show(
        ui,
        |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, status.color(p).gamma_multiply(a));
                ui.label(egui::RichText::new(status.words()).text_style(TextStyle::Small).color(p.on_surface_variant));
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESIGN: &str = include_str!("../../../android/DESIGN.md");

    /// The `colors.<group>` block of DESIGN.md as (name, colour) pairs.
    fn design_colors(group: &str) -> Vec<(String, Color32)> {
        let mut out = Vec::new();
        let mut inside = false;
        for line in DESIGN.lines() {
            if line == format!("  {group}:") {
                inside = true;
                continue;
            }
            if inside && !line.starts_with("    ") {
                break;
            }
            if inside {
                let (k, v) = line.trim().split_once(": ").expect("key: value");
                let v = v.trim_matches('"').trim_start_matches('#');
                out.push((k.to_string(), hex(u32::from_str_radix(v, 16).expect("hex colour"))));
            }
        }
        out
    }

    #[test]
    fn the_palettes_are_the_ones_in_design_md() {
        for (group, p) in [("light", LIGHT), ("dark", DARK)] {
            let want = design_colors(group);
            assert_eq!(want.len(), 13, "{group}: every role in DESIGN.md");
            for (name, c) in roles(&p) {
                let d = want.iter().find(|(k, _)| k == name).unwrap_or_else(|| panic!("{group}.{name} missing in DESIGN.md")).1;
                assert_eq!(c, d, "{group}.{name}");
            }
        }
    }

    /// WCAG AA (4.5:1) for every text/background pair the app uses, in both themes.
    #[test]
    fn every_text_colour_is_readable_in_both_themes() {
        for (name, p) in [("light", LIGHT), ("dark", DARK)] {
            let pairs = [
                ("on-surface/background", p.on_surface, p.background),
                ("on-surface/surface", p.on_surface, p.surface),
                ("on-surface/surface-container", p.on_surface, p.surface_container),
                ("on-surface-variant/surface", p.on_surface_variant, p.surface),
                ("on-surface-variant/background", p.on_surface_variant, p.background),
                ("on-surface-variant/surface-container", p.on_surface_variant, p.surface_container),
                ("on-accent/accent", p.on_accent, p.accent),
                ("on-accent-container/accent-container", p.on_accent_container, p.accent_container),
                ("accent/surface", p.accent, p.surface),
                ("accent/background", p.accent, p.background),
                ("error/surface", p.error, p.surface),
                ("success/surface-container", p.success, p.surface_container),
                ("warning/surface-container", p.warning, p.surface_container),
            ];
            for (pair, fg, bg) in pairs {
                let c = contrast(fg, bg);
                assert!(c >= 4.5, "{name} {pair}: {c:.2}:1");
            }
            // Surfaces must be told apart from the background (cards).
            assert_ne!(p.surface, p.background, "{name}");
        }
    }

    #[test]
    fn the_system_decides_unless_the_person_chose() {
        assert!(resolve(None, Some(true)));
        assert!(!resolve(None, Some(false)));
        assert!(!resolve(None, None), "light when the system doesn't say");
        assert!(resolve(Some(true), Some(false)));
        assert!(!resolve(Some(false), Some(true)));
    }

    #[test]
    fn controls_are_big_enough_to_touch() {
        for (p, dark) in [(LIGHT, false), (DARK, true)] {
            let s = style(&p, dark);
            assert!(s.spacing.interact_size.y >= TOUCH && s.spacing.interact_size.x >= TOUCH, "{:?}", s.spacing.interact_size);
            assert_eq!(s.visuals.dark_mode, dark);
            assert_eq!(s.visuals.panel_fill, p.background);
            assert_eq!(s.text_styles[&TextStyle::Body].size, 16.0);
            assert!(s.text_styles.contains_key(&title()));
            assert!((s.animation_time - STATE_CHANGE).abs() < 1e-6);
        }
    }

    #[test]
    fn the_theme_change_cross_fades() {
        assert_eq!(LIGHT.mix(&DARK, 0.0), LIGHT);
        assert_eq!(LIGHT.mix(&DARK, 1.0), DARK);
        let half = LIGHT.mix(&DARK, 0.5).background;
        assert!(half != LIGHT.background && half != DARK.background);
    }

    /// The first frame already has the theme's text styles (the device
    /// panicked on a missing `title` style before this).
    #[test]
    fn the_first_frame_is_themed() {
        let ctx = egui::Context::default();
        for dark in [false, true] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let p = apply(ui, dark);
                assert!(ui.style().text_styles.contains_key(&title()), "dark {dark}");
                assert_eq!(ui.style().spacing.interact_size.y, TOUCH);
                ui.label(egui::RichText::new("x").text_style(title()).color(p.on_surface));
            });
            // Nothing paints this frame; the font textures are not needed.
            out.textures_delta.clear();
        }
    }

    /// Phones, tablets, foldables, both ways round (sizes in dp).
    #[test]
    fn the_layout_fits_every_screen() {
        let phone = layout(412.0, 915.0);
        assert_eq!((phone.class, phone.columns, phone.side_rail), (SizeClass::Compact, 1, false));
        assert_eq!(phone.sheet_width, 412.0, "a phone's sheet is full width");
        // The same phone turned: short and wide, so the controls go to the side.
        let turned = layout(915.0, 412.0);
        assert!(turned.side_rail);
        assert_eq!(turned.class, SizeClass::Expanded);
        assert!(turned.columns >= 2);
        // A small phone (360 × 640) and a foldable's inner screen (673 × 841).
        assert_eq!(layout(360.0, 640.0).columns, 1);
        let fold = layout(673.0, 841.0);
        assert_eq!((fold.class, fold.columns, fold.side_rail), (SizeClass::Medium, 2, false));
        // A tablet, upright and turned.
        let tab = layout(800.0, 1280.0);
        assert_eq!((tab.class, tab.columns, tab.side_rail), (SizeClass::Medium, 2, false));
        let tab_l = layout(1280.0, 800.0);
        assert_eq!((tab_l.class, tab_l.columns), (SizeClass::Expanded, 3));
        assert!(!tab_l.side_rail, "tall enough for a bottom bar");
        for l in [tab, tab_l, fold, turned] {
            assert!(l.sheet_width <= 640.0, "{l:?}");
            assert!(l.margin >= 16.0);
        }
        // Never zero columns or a negative size, even in a tiny split-screen window.
        let tiny = layout(200.0, 150.0);
        assert_eq!(tiny.columns, 1);
        assert!(tiny.sheet_width > 0.0);
    }

    #[test]
    fn only_connecting_pulses() {
        assert_eq!(pulse(Status::Online, 0.3), 1.0);
        let v: Vec<f32> = (0..12).map(|i| pulse(Status::Connecting, i as f64 * 0.1)).collect();
        assert!(v.iter().all(|a| (0.44..=1.0).contains(a)), "{v:?}");
        assert!(v.iter().cloned().fold(1.0, f32::min) < 0.6);
    }
}
