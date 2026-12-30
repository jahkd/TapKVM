//! The look of the window (D182): the colours of the Android app (`touch_theme`), in the sizes of a
//! desktop. Every screen takes its cards, titles and main buttons from here.

use crate::touch_theme::{DARK, LIGHT, Palette};
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, RichText, Shadow, Stroke, TextStyle, Vec2};

/// The widest a list or a form gets: on a large window it stays in the middle.
pub(super) const PAGE: f32 = 880.0;
/// A question or a sign-in.
pub(super) const FORM: f32 = 600.0;

/// The colours of the theme that shows now.
pub(super) fn palette(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// Colours, sizes and spacing of one theme.
pub(super) fn style(s: &mut egui::Style, dark: bool) {
    let p = if dark { &DARK } else { &LIGHT };
    let v = &mut s.visuals;
    v.panel_fill = p.background;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.outline);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(if dark { 130 } else { 50 }) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 40 }) };
    v.extreme_bg_color = p.surface_container;
    v.faint_bg_color = p.surface_container;
    v.text_edit_bg_color = Some(p.surface_container);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.error;
    v.weak_text_color = Some(p.on_surface_variant);
    v.selection.bg_fill = p.accent_container;
    v.selection.stroke = Stroke::new(1.0, p.on_accent_container);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.outline);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.on_surface);
    for (wv, fill, stroke) in [
        (&mut w.inactive, p.surface_container, p.outline),
        (&mut w.hovered, p.accent_container, p.accent),
        (&mut w.active, p.accent_container, p.accent),
        (&mut w.open, p.accent_container, p.accent),
    ] {
        wv.weak_bg_fill = fill;
        wv.bg_fill = fill;
        wv.bg_stroke = Stroke::new(1.0, stroke);
        wv.fg_stroke = Stroke::new(1.0, p.on_surface);
        wv.expansion = 0.0;
    }
    w.active.bg_stroke.width = 2.0;
    for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        wv.corner_radius = CornerRadius::same(7);
    }
    let sp = &mut s.spacing;
    sp.item_spacing = Vec2::new(8.0, 7.0);
    sp.button_padding = Vec2::new(12.0, 5.0);
    sp.interact_size.y = 28.0;
    sp.window_margin = Margin::same(20);
    sp.menu_margin = Margin::same(6);
    let f = |size| FontId::new(size, FontFamily::Proportional);
    s.text_styles = [
        (TextStyle::Heading, f(20.0)),
        (TextStyle::Body, f(14.0)),
        (TextStyle::Button, f(14.0)),
        (TextStyle::Small, f(12.0)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
}

/// A bar at the top or bottom of the window: lower rows than in a page, so that the picture
/// gets the room.
pub(super) fn bar(ui: &mut egui::Ui) {
    let sp = ui.spacing_mut();
    sp.interact_size.y = 24.0;
    sp.button_padding = Vec2::new(8.0, 2.0);
    sp.item_spacing.y = 3.0;
}

/// A window narrower than this has no room for two columns: a small window, or large text.
const TWO_COLUMNS: f32 = 720.0;

pub(super) fn narrow(ui: &egui::Ui) -> bool {
    ui.ctx().content_rect().width() < TWO_COLUMNS
}

/// The rows of a form: the names and the fields in two columns. In a narrow window each field
/// is under its name, where a long text wraps. (Outside a grid, `end_row` does nothing.)
pub(super) fn form(ui: &mut egui::Ui, id: &str, gap: f32, add: impl FnOnce(&mut egui::Ui)) {
    if narrow(ui) {
        ui.vertical(add);
    } else {
        egui::Grid::new(id).num_columns(2).spacing([16.0, gap]).show(ui, add);
    }
}

/// The empty name of a form's row. In a narrow window there is no first column to fill.
pub(super) fn no_name(ui: &mut egui::Ui) {
    if !narrow(ui) {
        ui.label("");
    }
}

/// Fields side by side. In a narrow window they continue on the next row.
pub(super) fn line<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if narrow(ui) { ui.horizontal_wrapped(add).inner } else { ui.horizontal(add).inner }
}

/// The one main action of a screen or a dialog. It shows the pointer, the press and the keyboard
/// focus as the other buttons do (egui draws a button with the focus as `active`).
pub(super) fn primary(text: impl Into<String>) -> impl egui::Widget {
    let text = text.into();
    move |ui: &mut egui::Ui| {
        let p = palette(ui);
        ui.scope(|ui| {
            let w = &mut ui.visuals_mut().widgets;
            for (v, line) in [
                (&mut w.inactive, Stroke::new(1.0, p.accent)),
                (&mut w.hovered, Stroke::new(1.0, p.on_surface)),
                (&mut w.active, Stroke::new(2.0, p.on_surface)),
            ] {
                v.weak_bg_fill = p.accent;
                v.bg_stroke = line;
                v.fg_stroke.color = p.on_accent;
            }
            ui.button(RichText::new(text))
        })
        .inner
    }
}

/// A card: a group of things that belong together, as wide as its place.
pub(super) fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = palette(ui);
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.outline))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A page of at most `width`, in the middle of the window.
pub(super) fn page<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let side = ((ui.available_width() - width) / 2.0).max(4.0);
    ui.horizontal_top(|ui| {
        ui.add_space(side);
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - side).max(200.0));
            add(ui)
        })
        .inner
    })
    .inner
}

/// The title of a screen's part.
pub(super) fn title(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).size(16.0).strong())
}

/// A symbol in a rounded tile, at the start of a row.
pub(super) fn tile(ui: &mut egui::Ui, symbol: &str) {
    let p = palette(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(9), p.accent_container);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, symbol, FontId::proportional(18.0), p.on_accent_container);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::touch_theme::contrast;

    /// WCAG AA: every text on what is behind it, in both themes.
    #[test]
    fn the_text_is_readable_in_both_themes() {
        for dark in [false, true] {
            let mut s = egui::Style::default();
            style(&mut s, dark);
            let v = &s.visuals;
            let text = v.widgets.noninteractive.fg_stroke.color;
            let weak = v.weak_text_color.unwrap();
            for (what, fg, bg) in [
                ("text on the page", text, v.panel_fill),
                ("text on a card", text, v.window_fill),
                ("weak text on the page", weak, v.panel_fill),
                ("weak text on a card", weak, v.window_fill),
                ("a button", v.widgets.inactive.fg_stroke.color, v.widgets.inactive.weak_bg_fill),
                ("a button under the pointer", v.widgets.hovered.fg_stroke.color, v.widgets.hovered.weak_bg_fill),
                ("a chosen tab", v.selection.stroke.color, v.selection.bg_fill),
                ("an error", v.error_fg_color, v.panel_fill),
                ("a warning", v.warn_fg_color, v.window_fill),
            ] {
                let c = contrast(fg, bg);
                assert!(c >= 4.5, "{what}, dark {dark}: {c:.1}");
            }
            let p = if dark { &DARK } else { &LIGHT };
            assert!(contrast(p.on_accent, p.accent) >= 4.5, "the main button, dark {dark}");
        }
    }

    /// A page never leaves its window, on a small one either.
    #[test]
    fn a_page_fits_every_window() {
        for w in [420.0, 900.0, 1920.0, 3840.0] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, 600.0))),
                ..Default::default()
            };
            let mut r = egui::Rect::NOTHING;
            ctx.run_ui(input, |ui| r = page(ui, PAGE, |ui| ui.max_rect())).textures_delta.clear();
            assert!(r.left() >= 0.0 && r.right() <= w && r.width() <= PAGE + 8.0, "{w}: {r:?}");
            assert!((r.left() - (w - r.right())).abs() < 12.0, "in the middle of {w}: {r:?}");
        }
    }

    /// The keyboard focus on a main button is in view: Enter or Space would press it.
    #[test]
    fn a_main_button_shows_the_focus() {
        let ctx = egui::Context::default();
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.style_mut_of(theme, |s| style(s, theme == egui::Theme::Dark));
        }
        let mut lines = vec![];
        for focus in [false, true, true] {
            let mut out = ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |ui| {
                let r = ui.add(primary("Accept"));
                if focus {
                    r.request_focus();
                }
            });
            out.textures_delta.clear();
            fn width(s: &egui::Shape) -> f32 {
                match s {
                    egui::Shape::Rect(r) => r.stroke.width,
                    egui::Shape::Vec(v) => v.iter().map(width).fold(0.0, f32::max),
                    _ => 0.0,
                }
            }
            lines.push(out.shapes.iter().map(|s| width(&s.shape)).fold(0.0, f32::max));
        }
        assert!(lines[2] > lines[0], "{lines:?}");
    }
}
