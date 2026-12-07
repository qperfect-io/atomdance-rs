// Copyright (c) 2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! The viewer's chrome: colour tokens, the egui style built from them, and the
//! small painted pieces (the AtomDance mark, transport icons, the scrub bar)
//! that egui has no widget for.
//!
//! The tokens are the same values the web player uses. The chrome is dark or
//! light to match the scene's background, so it never fights the render theme.

use atomdance_scene::Color;
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shadow, Stroke, Vec2};

/// The chrome's colours. Overlays (`hover`, `pressed`, `row_alt`,
/// `accent_soft`) are premultiplied and meant to sit on another surface.
pub(crate) struct Palette {
    pub ground: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub row_alt: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub accent_fill: Color32,
    pub accent_soft: Color32,
    /// Opacity of an idle lane bar's fill.
    pub bar_tint: f32,
    pub shadow: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const fn over(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(r, g, b, a)
}

pub(crate) const DARK: Palette = Palette {
    ground: rgb(0x11, 0x12, 0x15),
    panel: rgb(0x18, 0x19, 0x1d),
    raised: rgb(0x20, 0x21, 0x26),
    border: rgb(0x2a, 0x2b, 0x31),
    border_strong: rgb(0x3a, 0x3b, 0x43),
    hover: over(14, 14, 14, 14),
    pressed: over(23, 23, 23, 23),
    row_alt: over(6, 6, 6, 6),
    text: rgb(0xe7, 0xe7, 0xea),
    text2: rgb(0xa6, 0xa7, 0xb0),
    text3: rgb(0x85, 0x87, 0x8f),
    accent: rgb(0x4b, 0x8b, 0xff),
    accent_fill: rgb(0x25, 0x63, 0xeb),
    accent_soft: over(12, 22, 41, 41),
    bar_tint: 0.24,
    shadow: over(0, 0, 0, 115),
};

pub(crate) const LIGHT: Palette = Palette {
    ground: rgb(0xe6, 0xe7, 0xea),
    panel: rgb(0xf7, 0xf7, 0xf8),
    raised: rgb(0xff, 0xff, 0xff),
    border: rgb(0xdc, 0xdd, 0xe1),
    border_strong: rgb(0xc3, 0xc5, 0xcc),
    hover: over(0, 0, 0, 11),
    pressed: over(0, 0, 0, 20),
    row_alt: over(0, 0, 0, 6),
    text: rgb(0x1b, 0x1c, 0x20),
    text2: rgb(0x4f, 0x52, 0x5a),
    text3: rgb(0x68, 0x6b, 0x74),
    accent: rgb(0x25, 0x63, 0xeb),
    accent_fill: rgb(0x25, 0x63, 0xeb),
    accent_soft: over(4, 12, 28, 31),
    bar_tint: 0.18,
    shadow: over(0, 0, 0, 41),
};

pub(crate) const ON_ACCENT: Color32 = Color32::WHITE;

/// The palette in use for `ctx`.
pub(crate) fn palette(ctx: &egui::Context) -> &'static Palette {
    if ctx.global_style().visuals.dark_mode { &DARK } else { &LIGHT }
}

/// Whether a scene background calls for the light chrome.
pub(crate) fn is_light(background: &Color) -> bool {
    0.2126 * background.r + 0.7152 * background.g + 0.0722 * background.b > 0.5
}

/// Style `ctx` for the scene's background, if it is not styled that way yet.
/// Cheap to call every frame.
pub(crate) fn follow_background(ctx: &egui::Context, background: &Color) {
    let light = is_light(background);
    let id = egui::Id::unique("ad_viewer_chrome_light");
    if ctx.data(|d| d.get_temp::<bool>(id)) != Some(light) {
        ctx.data_mut(|d| d.insert_temp(id, light));
        apply(ctx, light);
    }
}

fn apply(ctx: &egui::Context, light: bool) {
    let (p, theme) = if light { (&LIGHT, egui::Theme::Light) } else { (&DARK, egui::Theme::Dark) };
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    let r4 = CornerRadius::same(4);
    let line = |c| Stroke::new(1.0, c);

    v.panel_fill = p.panel;
    v.window_fill = p.raised;
    v.window_stroke = line(p.border_strong);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(6);
    let float = Shadow { offset: [0, 10], blur: 30, spread: 0, color: p.shadow };
    v.window_shadow = float;
    v.popup_shadow = float;
    v.extreme_bg_color = p.ground;
    v.faint_bg_color = p.row_alt;
    v.code_bg_color = p.ground;
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = line(p.accent);
    v.slider_trailing_fill = true;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = line(p.border);
    w.noninteractive.fg_stroke = line(p.text);
    for (state, edge, fill) in [
        (&mut w.inactive, p.border_strong, p.raised),
        (&mut w.hovered, p.text3, p.raised),
        (&mut w.active, p.text3, p.border_strong),
        (&mut w.open, p.border_strong, p.raised),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = line(edge);
        state.fg_stroke = line(p.text);
        state.expansion = 0.0;
    }
    for state in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.corner_radius = r4;
    }

    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, v);
    ctx.all_styles_mut(|style| {
        use egui::TextStyle::*;
        let sizes = [(Small, 11.0), (Body, 13.0), (Button, 13.0), (Heading, 14.0), (Monospace, 12.0)];
        for (text_style, size) in sizes {
            let family = if text_style == Monospace {
                egui::FontFamily::Monospace
            } else {
                egui::FontFamily::Proportional
            };
            style.text_styles.insert(text_style, FontId::new(size, family));
        }
        style.spacing.item_spacing = Vec2::new(8.0, 4.0);
        style.spacing.button_padding = Vec2::new(10.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.interaction.selectable_labels = false;
    });
}

/// `c` moved away from the accent: a lane colour close enough to read as the
/// accent becomes teal, so the accent keeps meaning "live or chosen".
pub(crate) fn away_from_accent(c: Color32, accent: Color32) -> Color32 {
    let d = |a: u8, b: u8| (a as f32 - b as f32).powi(2);
    let dist = (d(c.r(), accent.r()) + d(c.g(), accent.g()) + d(c.b(), accent.b())).sqrt();
    if dist < 90.0 { Color32::from_rgba_unmultiplied(45, 190, 200, c.a()) } else { c }
}

pub(crate) fn color32(c: Color) -> Color32 {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(u(c.r), u(c.g), u(c.b), u(c.a))
}

/// Black or white, whichever reads better on `fill`; see [`Color::contrast_ink`].
pub(crate) fn ink_on(fill: Color32) -> Color32 {
    let [r, g, b, _] = fill.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0);
    color32(Color::rgb(r, g, b).contrast_ink())
}

// The Tracing A mark in its 120-unit view box: (x, y, radius, rgba).
const MARK: [(f32, f32, f32, [u8; 4]); 27] = [
    (59.00, 25.40, 5.95, [141, 120, 181, 214]),
    (27.00, 83.00, 1.05, [131, 219, 220, 255]),
    (30.60, 77.30, 1.32, [131, 219, 220, 255]),
    (34.00, 70.80, 1.59, [131, 219, 220, 255]),
    (37.40, 64.00, 1.86, [131, 219, 220, 255]),
    (40.70, 57.00, 2.14, [131, 219, 220, 255]),
    (44.00, 49.70, 2.41, [131, 219, 220, 255]),
    (47.80, 42.50, 2.68, [131, 219, 220, 255]),
    (51.70, 35.80, 2.95, [131, 219, 220, 255]),
    (59.00, 25.40, 3.65, [131, 219, 220, 255]),
    (88.50, 81.60, 5.95, [141, 120, 181, 214]),
    (64.00, 33.70, 1.05, [243, 203, 145, 255]),
    (66.80, 39.60, 1.37, [243, 203, 145, 255]),
    (69.10, 46.00, 1.68, [243, 203, 145, 255]),
    (71.30, 52.80, 2.00, [243, 203, 145, 255]),
    (73.70, 59.60, 2.32, [243, 203, 145, 255]),
    (76.50, 66.30, 2.63, [243, 203, 145, 255]),
    (80.00, 72.30, 2.95, [243, 203, 145, 255]),
    (88.50, 81.60, 3.65, [243, 203, 145, 255]),
    (84.00, 55.90, 5.95, [141, 120, 181, 214]),
    (37.10, 72.70, 1.05, [174, 198, 242, 255]),
    (43.00, 70.70, 1.43, [174, 198, 242, 255]),
    (49.10, 67.50, 1.81, [174, 198, 242, 255]),
    (55.10, 64.00, 2.19, [174, 198, 242, 255]),
    (61.70, 61.40, 2.57, [174, 198, 242, 255]),
    (67.40, 60.10, 2.95, [174, 198, 242, 255]),
    (84.00, 55.90, 3.65, [174, 198, 242, 255]),
];

/// Paint the AtomDance mark on its navy tile, filling the square `rect`.
pub(crate) fn paint_mark(painter: &egui::Painter, rect: Rect) {
    let s = rect.width() / 120.0;
    painter.rect_filled(rect, CornerRadius::same((rect.width() * 0.22) as u8), rgb(0x1b, 0x29, 0x3d));
    for (x, y, r, [cr, cg, cb, ca]) in MARK {
        let c = Color32::from_rgba_unmultiplied(cr, cg, cb, ca);
        // Below half a pixel a dot only smears; keep the small ones visible.
        painter.circle_filled(rect.min + Vec2::new(x, y) * s, (r * s).max(0.5), c);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Play,
    Pause,
    StepBack,
    StepForward,
    Lanes,
    Inspector,
    Cube,
    Help,
}

/// Paint `icon` centred in `rect` in colour `c`.
pub(crate) fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, c: Color32) {
    let o = rect.center();
    let p = |x: f32, y: f32| o + Vec2::new(x, y);
    let stroke = Stroke::new(1.5, c);
    let tri = |pts: Vec<Pos2>| egui::Shape::convex_polygon(pts, c, Stroke::NONE);
    match icon {
        Icon::Play => {
            painter.add(tri(vec![p(-3.5, -6.0), p(6.0, 0.0), p(-3.5, 6.0)]));
        }
        Icon::Pause => {
            for x in [-4.5, 1.5] {
                painter.rect_filled(Rect::from_min_size(p(x, -6.0), Vec2::new(3.0, 12.0)), 1, c);
            }
        }
        Icon::StepBack => {
            painter.rect_filled(Rect::from_min_size(p(-5.5, -5.0), Vec2::new(2.0, 10.0)), 0, c);
            painter.add(tri(vec![p(5.0, -5.0), p(5.0, 5.0), p(-3.0, 0.0)]));
        }
        Icon::StepForward => {
            painter.rect_filled(Rect::from_min_size(p(3.5, -5.0), Vec2::new(2.0, 10.0)), 0, c);
            painter.add(tri(vec![p(-5.0, -5.0), p(3.0, 0.0), p(-5.0, 5.0)]));
        }
        Icon::Lanes => {
            for (y, x0, x1) in [(-4.0, -6.0, 2.0), (0.0, -2.0, 6.0), (4.0, -6.0, 0.0)] {
                painter.line_segment([p(x0, y), p(x1, y)], Stroke::new(2.0, c));
            }
        }
        Icon::Inspector => {
            let r = Rect::from_center_size(o, Vec2::new(14.0, 12.0));
            painter.rect_stroke(r, 2, stroke, egui::StrokeKind::Inside);
            painter.line_segment([p(2.0, -6.0), p(2.0, 6.0)], stroke);
        }
        Icon::Cube => {
            let top = [p(0.0, -7.0), p(6.0, -3.5), p(0.0, 0.0), p(-6.0, -3.5)];
            painter.add(egui::Shape::closed_line(top.to_vec(), stroke));
            painter.line_segment([p(-6.0, -3.5), p(-6.0, 3.5)], stroke);
            painter.line_segment([p(6.0, -3.5), p(6.0, 3.5)], stroke);
            painter.line_segment([p(0.0, 0.0), p(0.0, 7.0)], stroke);
            painter.line_segment([p(-6.0, 3.5), p(0.0, 7.0)], stroke);
            painter.line_segment([p(6.0, 3.5), p(0.0, 7.0)], stroke);
        }
        Icon::Help => {
            painter.text(o, egui::Align2::CENTER_CENTER, "?", FontId::proportional(14.0), c);
        }
    }
}

/// A square icon button, `size` points wide. `on` marks a pressed toggle.
pub(crate) fn icon_button(ui: &mut egui::Ui, icon: Icon, on: bool, tip: &str, size: f32) -> egui::Response {
    let p = palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    let bg = if on {
        p.accent_soft
    } else if resp.is_pointer_button_down_on() {
        p.pressed
    } else if resp.hovered() {
        p.hover
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, 4, bg);
    let ink = if on { p.accent } else if resp.hovered() { p.text } else { p.text2 };
    paint_icon(painter, rect, icon, ink);
    resp.on_hover_text(tip)
}

/// The solid accent play/pause button.
pub(crate) fn play_button(ui: &mut egui::Ui, playing: bool, tip: &str) -> egui::Response {
    let p = palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let lift = if resp.hovered() { 0.1 } else { 0.0 };
    let fill = p.accent_fill.lerp_to_gamma(Color32::WHITE, lift);
    let r = if resp.is_pointer_button_down_on() { 15.2 } else { 16.0 };
    ui.painter().circle_filled(rect.center(), r, fill);
    let icon = if playing { Icon::Pause } else { Icon::Play };
    paint_icon(ui.painter(), rect, icon, ON_ACCENT);
    resp.on_hover_text(tip)
}

/// The scrub bar: a track filled with the accent up to `t`, a tick at each of
/// `marks`, and a thumb at `t`. Returns the time clicked or dragged to.
pub(crate) fn scrub(ui: &mut egui::Ui, t: f32, duration: f32, marks: &[f32], width: f32) -> Option<f32> {
    let p = palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.max(40.0), 24.0), Sense::click_and_drag());
    let duration = duration.max(1e-6);
    let pad = 7.0;
    let (x0, x1) = (rect.left() + pad, rect.right() - pad);
    let to_x = |time: f32| x0 + (time / duration).clamp(0.0, 1.0) * (x1 - x0);
    let painter = ui.painter_at(rect.expand(2.0));
    let cy = rect.center().y;
    let track = Rect::from_x_y_ranges(x0..=x1, cy - 2.0..=cy + 2.0);
    painter.rect_filled(track, 2, p.border_strong);
    for &m in marks {
        let x = to_x(m);
        painter.line_segment([Pos2::new(x, cy - 6.0), Pos2::new(x, cy + 6.0)], Stroke::new(1.0, p.text3));
    }
    let xt = to_x(t);
    painter.rect_filled(Rect::from_x_y_ranges(x0..=xt, track.y_range()), 2, p.accent);
    let live = resp.hovered() || resp.dragged();
    let r = if live { 6.0 } else { 5.1 };
    painter.circle(Pos2::new(xt, cy), r, Color32::WHITE, Stroke::new(2.0, p.accent));
    resp.interact_pointer_pos().map(|pos| ((pos.x - x0) / (x1 - x0)).clamp(0.0, 1.0) * duration)
}

/// A segmented control over `options`; returns the index clicked.
pub(crate) fn segments(ui: &mut egui::Ui, options: &[&str], active: Option<usize>, tip: &str) -> Option<usize> {
    let p = palette(ui.ctx());
    let font = FontId::proportional(12.0);
    let widths: Vec<f32> = options
        .iter()
        .map(|o| ui.painter().layout_no_wrap(o.to_string(), font.clone(), p.text).size().x + 14.0)
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total, 26.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 6, p.ground);
    let mut x = rect.left() + 2.0;
    let mut clicked = None;
    for (i, (label, w)) in options.iter().zip(&widths).enumerate() {
        let seg = Rect::from_min_size(Pos2::new(x, rect.top() + 2.0), Vec2::new(*w, 22.0));
        let r = ui.interact(seg, resp.id.with(i), Sense::click());
        let on = active == Some(i);
        if on {
            painter.rect(seg, 4, p.raised, Stroke::new(1.0, p.border_strong), egui::StrokeKind::Inside);
        } else if r.hovered() {
            painter.rect_filled(seg, 4, p.hover);
        }
        let ink = if on || r.hovered() { p.text } else { p.text2 };
        painter.text(seg.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), ink);
        if r.on_hover_text(tip).clicked() {
            clicked = Some(i);
        }
        x += w;
    }
    clicked
}

/// An inspector section heading.
pub(crate) fn section(ui: &mut egui::Ui, title: &str) {
    let p = palette(ui.ctx());
    ui.label(egui::RichText::new(title.to_uppercase()).size(11.0).strong().color(p.text3));
    ui.add_space(2.0);
}

/// One row of a property list: a fixed label column, then the value.
pub(crate) fn property(ui: &mut egui::Ui, label: &str, value: impl Into<egui::WidgetText>) {
    let p = palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.add_sized(
            [84.0, 18.0],
            egui::Label::new(egui::RichText::new(label).size(12.0).color(p.text3)).halign(egui::Align::Min),
        );
        ui.add(egui::Label::new(value).truncate());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_follows_background_luminance() {
        assert!(!is_light(&Color { r: 0.15, g: 0.15, b: 0.18, a: 1.0 }));
        assert!(is_light(&Color { r: 0.95, g: 0.95, b: 0.95, a: 1.0 }));
    }

    #[test]
    fn accent_like_lane_colours_turn_teal() {
        let teal = Color32::from_rgb(45, 190, 200);
        assert_eq!(away_from_accent(Color32::from_rgb(70, 130, 250), DARK.accent), teal);
        let red = Color32::from_rgb(220, 60, 60);
        assert_eq!(away_from_accent(red, DARK.accent), red);
    }
}
