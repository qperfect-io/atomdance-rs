// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Heads-up display: a clock, a progress bar and a minimap drawn on top of the
//! scene in screen space.
//!
//! The HUD is configured on the [`Scene`] and saved with it. Renderers ask for
//! its geometry with [`Scene::hud_overlays`] for a given viewport size; the
//! result is ordinary [`Shape`]s in world coordinates, placed so they land on
//! fixed pixel positions whatever the camera does.

use glam::{Vec2, Vec3};

pub use crate::generated_enums::HudCorner;
use crate::{Anchor, Color, Layer, Scene, Shape, ShapeKind, ShapeStyle, Stroke};

/// Elapsed-time readout, e.g. `t = 12.50 µs`.
///
/// The unit comes from [`Scene::set_time_unit`]; without one the time is shown
/// bare.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HudClock {
    /// Viewport corner the clock sits in.
    pub corner: HudCorner,
    /// Text height in pixels.
    pub size: f32,
    /// Digits after the decimal point.
    pub decimals: u32,
    /// Also show the total duration: `t = 12.50 / 40.00 µs`.
    pub show_total: bool,
    /// `None` picks white or black, whichever contrasts with the background.
    pub color: Option<Color>,
}

impl Default for HudClock {
    fn default() -> Self {
        Self { corner: HudCorner::TopLeft, size: 18.0, decimals: 2, show_total: false, color: None }
    }
}

/// A bar along the top or bottom edge that fills as the cursor advances.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HudProgress {
    /// Draw along the top edge instead of the bottom one.
    pub top: bool,
    /// Bar thickness in pixels.
    pub thickness: f32,
    /// Fill colour. `None` contrasts with the background.
    pub color: Option<Color>,
}

impl Default for HudProgress {
    fn default() -> Self {
        Self { top: false, thickness: 4.0, color: None }
    }
}

/// A small map of a fixed region of the scene in a corner, with the camera's
/// view outlined.
///
/// The map's own field of view never moves: it shows `region`, or the authored
/// figure (every trap, atom and shape before playback moves anything) when
/// `region` is `None`. Traps and atoms are drawn as dots, and the camera's view
/// moves across the map as the camera pans and zooms.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HudMinimap {
    /// Viewport corner the map sits in.
    pub corner: HudCorner,
    /// Width of the longer side of the panel, in pixels.
    pub size: f32,
    /// Outline colour of the camera view. `None` contrasts with the background.
    pub color: Option<Color>,
    /// The world rectangle `(min, max)` the map shows. `None` frames the
    /// authored figure with a small margin.
    pub region: Option<(Vec2, Vec2)>,
}

impl Default for HudMinimap {
    fn default() -> Self {
        Self { corner: HudCorner::BottomRight, size: 160.0, color: None, region: None }
    }
}

/// The scene's [`Gantt`](crate::Gantt) chart as a strip along the top or
/// bottom edge, with a line marking the cursor.
///
/// With a `window`, the strip shows that much scene time and scrolls to keep
/// the cursor in view; without one it fits the whole program. Nothing is drawn
/// while the chart has no lanes.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HudGantt {
    /// Draw along the top edge instead of the bottom one.
    pub top: bool,
    /// Strip height in pixels, shared by all lanes.
    pub height: f32,
    /// Span of scene time shown at once. `None` fits the whole program.
    pub window: Option<f32>,
}

impl Default for HudGantt {
    fn default() -> Self {
        Self { top: false, height: 120.0, window: None }
    }
}

/// Screen-space overlays shown during playback and in exported videos.
///
/// Each part is off when `None`. Set it with [`Scene::set_hud`].
///
/// ```
/// use atomdance_scene::{Hud, HudClock, HudMinimap, HudProgress, Scene};
///
/// let mut scene = Scene::new();
/// scene.set_time_unit("µs", 1.0);
/// scene.set_hud(Hud {
///     clock: Some(HudClock::default()),        // "t = 0.00 µs", top-left
///     progress: Some(HudProgress::default()),  // bar along the bottom
///     minimap: Some(HudMinimap::default()),    // map in the bottom-right
///     gantt: None,                             // see `HudGantt`
/// });
/// // Renderers ask for the geometry at their viewport size.
/// let shapes = scene.hud_overlays(1280.0, 720.0);
/// assert!(!shapes.is_empty());
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Hud {
    /// Elapsed-time readout.
    pub clock: Option<HudClock>,
    /// Progress bar.
    pub progress: Option<HudProgress>,
    /// Minimap with the camera view outlined.
    pub minimap: Option<HudMinimap>,
    /// Gantt chart strip. Added in document v6.
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::since::<6, _, _>"))]
    pub gantt: Option<HudGantt>,
}

impl Hud {
    /// True when no part is enabled.
    pub fn is_empty(&self) -> bool {
        self.clock.is_none() && self.progress.is_none() && self.minimap.is_none() && self.gantt.is_none()
    }
}

// Distance from the viewport edge, in pixels.
const MARGIN: f32 = 12.0;

impl Scene {
    /// The HUD configuration.
    pub fn hud(&self) -> &Hud {
        &self.evaluated.hud
    }

    /// Replace the HUD configuration. `Hud::default()` turns it off.
    pub fn set_hud(&mut self, hud: Hud) {
        self.evaluated.hud = hud;
    }

    /// HUD geometry for a `width` × `height` pixel viewport at the current
    /// cursor, as overlay-layer shapes in world coordinates.
    ///
    /// Renderers draw these after everything else. They are rebuilt on every
    /// call, since they depend on the viewport and camera.
    pub fn hud_overlays(&self, width: f32, height: f32) -> Vec<Shape> {
        self.hud_overlays_in(width, height, (Vec2::ZERO, Vec2::new(width, height)))
    }

    /// Like [`hud_overlays`](Self::hud_overlays), but laid out inside `area`
    /// (`(min, max)` pixels, origin top-left) instead of the whole viewport.
    ///
    /// A host that draws its own chrome over the edges of the scene, such as
    /// rulers or a status bar, passes the part that stays visible, so the HUD
    /// is not hidden under it and the minimap outlines what can be seen.
    pub fn hud_overlays_in(&self, width: f32, height: f32, area: (Vec2, Vec2)) -> Vec<Shape> {
        let hud = &self.evaluated.hud;
        let (a0, a1) = area;
        if hud.is_empty() || width <= 0.0 || height <= 0.0 || a1.x <= a0.x || a1.y <= a0.y {
            return Vec::new();
        }
        let px = Px::new(self, width, height);
        let ink = self.evaluated.background.contrast_ink();
        let mut out = Vec::new();

        let duration = self.timeline_duration();
        let t = self.cursor();

        if let Some(p) = &hud.progress {
            let color = p.color.unwrap_or(ink);
            let (y0, y1) = if p.top { (a0.y, a0.y + p.thickness) } else { (a1.y - p.thickness, a1.y) };
            out.push(px.rect(a0.x, y0, a1.x, y1, color.with_alpha(color.a * 0.25)));
            let frac = if duration > 0.0 { (t / duration).clamp(0.0, 1.0) } else { 0.0 };
            if frac > 0.0 {
                out.push(px.rect(a0.x, y0, a0.x + (a1.x - a0.x) * frac, y1, color));
            }
        }

        // The strip takes its edge of the area (inside the progress bar), and
        // the clock and minimap lay out in what is left.
        let (mut a0, mut a1) = (a0, a1);
        if let Some(g) = hud.gantt.as_ref().filter(|_| !self.gantt().is_empty()) {
            let inset = hud.progress.as_ref().filter(|p| p.top == g.top).map_or(0.0, |p| p.thickness);
            let h = g.height.min(a1.y - a0.y - inset).max(0.0);
            let (y0, y1) = if g.top { (a0.y + inset, a0.y + inset + h) } else { (a1.y - inset - h, a1.y - inset) };
            self.gantt_shapes(g, &px, (Vec2::new(a0.x, y0), Vec2::new(a1.x, y1)), ink, &mut out);
            if g.top { a0.y = y1 } else { a1.y = y0 }
        }
        let area = (a0, a1);

        if let Some(c) = &hud.clock {
            let d = c.decimals as usize;
            let unit = self.time_unit().map(|(label, _)| format!(" {label}")).unwrap_or_default();
            let text = if c.show_total {
                format!("t = {t:.d$} / {duration:.d$}{unit}")
            } else {
                format!("t = {t:.d$}{unit}")
            };
            let (x, y, anchor) = corner_point(c.corner, area);
            out.push(px.text(x, y, anchor, text, c.size, c.color.unwrap_or(ink)));
        }

        if let Some(m) = &hud.minimap {
            self.minimap_shapes(m, &px, area, ink, &mut out);
        }
        out
    }

    fn gantt_shapes(&self, g: &HudGantt, px: &Px, (a0, a1): (Vec2, Vec2), ink: Color, out: &mut Vec<Shape>) {
        let gantt = self.gantt();
        let bg = self.evaluated.background;
        let mut panel = px.rect(a0.x, a0.y, a1.x, a1.y, bg.with_alpha(0.85));
        panel.style.stroke = Some(Stroke::new(ink.with_alpha(0.3), px.world(1.0)));
        out.push(panel);

        let pad = 4.0;
        let n = gantt.lanes.len() as f32;
        let row = (a1.y - a0.y - 2.0 * pad) / n;
        if row <= 1.0 {
            return;
        }
        let size = (row * 0.6).clamp(6.0, 14.0);
        let gutter = (0.15 * (a1.x - a0.x)).clamp(60.0, 140.0);
        let (x0, x1) = (a0.x + gutter, a1.x - pad);

        let t = self.cursor();
        let total = gantt.end().max(self.timeline_duration()).max(1e-6);
        let (v0, span) = match g.window {
            // Keep the cursor a quarter of the way in, except at the ends.
            Some(w) if w > 0.0 && w < total => ((t - 0.25 * w).clamp(0.0, total - w), w),
            _ => (0.0, total),
        };
        let to_x = |time: f32| x0 + (time - v0) / span * (x1 - x0);

        for (i, lane) in gantt.lanes.iter().enumerate() {
            let y = a0.y + pad + i as f32 * row;
            if i > 0 {
                out.push(px.rect(a0.x, y, a1.x, y + 1.0, ink.with_alpha(0.12)));
            }
            out.push(px.text(a0.x + 6.0, y + 0.5 * (row - size), Anchor::TopLeft, fit(&lane.name, gutter - 10.0, size), size, ink));

            let (top, bottom) = (y + 0.15 * row, y + 0.85 * row);
            for op in &lane.ops {
                let (s, e) = (to_x(op.start).max(x0), to_x(op.end).min(x1));
                if e < s || (e == s && op.end > op.start) {
                    continue;
                }
                // A 1 px gap keeps back-to-back operations apart; instant ones
                // still get a visible sliver.
                let (s, e) = if e - s > 4.0 { (s + 0.5, e - 0.5) } else { (s, e.max(s + 3.0)) };
                let fill = op.style.fill.unwrap_or_else(|| self.gantt_lane_color(i));
                let mut bar = px.rect(s, top, e, bottom, fill);
                bar.style.stroke = op.style.stroke.map(|c| Stroke::new(c, px.world(1.0)));
                out.push(bar);
                let title = fit(&op.title, e - s - 4.0, size);
                if title == op.title && !title.is_empty() {
                    let color = op.style.text.unwrap_or_else(|| fill.contrast_ink());
                    out.push(px.text(0.5 * (s + e), 0.5 * (top + bottom), Anchor::Center, title, size, color));
                }
            }
        }

        let x = to_x(t).clamp(x0, x1);
        let line = vec![px.at(x, a0.y), px.at(x, a1.y)];
        out.push(overlay(ShapeKind::Line { points: line, closed: false }, overlay_style(None, Some(Stroke::new(ink, px.world(1.5))))));
    }

    fn minimap_shapes(&self, m: &HudMinimap, px: &Px, area: (Vec2, Vec2), ink: Color, out: &mut Vec<Shape>) {
        let (a0, a1) = area;
        // The visible view as a world-space quad (rotated when the camera is).
        let view = [(a0.x, a0.y), (a1.x, a0.y), (a1.x, a1.y), (a0.x, a1.y)]
            .map(|(x, y)| self.screen_to_world(x, y, px.width, px.height));

        let (lo, hi) = m.region.or_else(|| {
            self.authored_bounds().map(|(lo, hi)| {
                let margin = Vec2::splat(0.05 * (hi - lo).max_element().max(1.0));
                (lo - margin, hi + margin)
            })
        }).unwrap_or_else(|| {
            // An empty scene: frame the view itself.
            view.iter().fold((view[0], view[0]), |(lo, hi), &p| (lo.min(p), hi.max(p)))
        });
        let span = (hi - lo).max(Vec2::splat(1e-3));

        // Panel keeps the region's aspect, longer side = `size`.
        let k = m.size / span.x.max(span.y);
        let (pw, ph) = (span.x * k, span.y * k);
        let pad = 6.0;
        let (ox, oy) = match m.corner {
            HudCorner::TopLeft => (a0.x + MARGIN, a0.y + MARGIN),
            HudCorner::TopRight => (a1.x - MARGIN - pw - 2.0 * pad, a0.y + MARGIN),
            HudCorner::BottomLeft => (a0.x + MARGIN, a1.y - MARGIN - ph - 2.0 * pad),
            HudCorner::BottomRight => (a1.x - MARGIN - pw - 2.0 * pad, a1.y - MARGIN - ph - 2.0 * pad),
        };
        // World → panel pixels; world y is up, screen y is down. Points outside
        // the region are pinned to its edge.
        let to_panel = |p: Vec2| {
            let p = p.clamp(lo, hi);
            (ox + pad + (p.x - lo.x) * k, oy + pad + (hi.y - p.y) * k)
        };

        let bg = self.evaluated.background;
        let mut panel = px.rect(ox, oy, ox + pw + 2.0 * pad, oy + ph + 2.0 * pad, bg.with_alpha(1.0));
        panel.style.stroke = Some(Stroke::new(ink.with_alpha(0.5), px.world(1.0)));
        out.push(panel);

        let traps = self.traps().filter(|(_, t)| t.visible).map(|(_, t)| (t.position, self.resolve_trap_style(t).color));
        let atoms = self.atoms().filter(|(_, a)| a.visible).map(|(_, a)| (a.position, self.resolve_atom_style(a).color));
        for (p, color) in traps.chain(atoms) {
            let p = p.truncate();
            if p.cmpge(lo).all() && p.cmple(hi).all() {
                let (x, y) = to_panel(p);
                out.push(px.dot(x, y, 2.0, color));
            }
        }

        // shortcut: clamping the corners clips an axis-aligned view exactly but
        // only approximates a rotated one; clip the polygon if that matters.
        let outline: Vec<Vec3> = view.iter().map(|&p| { let (x, y) = to_panel(p); px.at(x, y) }).collect();
        out.push(overlay(
            ShapeKind::Line { points: outline, closed: true },
            overlay_style(None, Some(Stroke::new(m.color.unwrap_or(ink), px.world(1.5)))),
        ));
    }
}

// Maps pixel coordinates of one viewport to world points on the z = 0 plane.
struct Px<'a> {
    scene: &'a Scene,
    width: f32,
    height: f32,
    // World units per pixel, measured at the viewport centre.
    wpp: f32,
}

impl<'a> Px<'a> {
    fn new(scene: &'a Scene, width: f32, height: f32) -> Self {
        let (cx, cy) = (width * 0.5, height * 0.5);
        let a = scene.screen_to_world(cx, cy, width, height);
        let b = scene.screen_to_world(cx + 1.0, cy, width, height);
        Self { scene, width, height, wpp: (b - a).length() }
    }

    fn at(&self, x: f32, y: f32) -> Vec3 {
        self.scene.screen_to_world(x, y, self.width, self.height).extend(0.0)
    }

    fn world(&self, pixels: f32) -> f32 {
        pixels * self.wpp
    }

    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, fill: Color) -> Shape {
        // A polygon, not a Rect: screen-aligned rectangles are rotated in world
        // space when the camera is.
        let vertices = vec![self.at(x0, y1), self.at(x1, y1), self.at(x1, y0), self.at(x0, y0)];
        overlay(ShapeKind::Polygon { vertices }, overlay_style(Some(fill), None))
    }

    fn dot(&self, x: f32, y: f32, radius: f32, fill: Color) -> Shape {
        let kind = ShapeKind::Circle { center: self.at(x, y), radius: self.world(radius) };
        overlay(kind, overlay_style(Some(fill), None))
    }

    fn text(&self, x: f32, y: f32, anchor: Anchor, text: String, size: f32, fill: Color) -> Shape {
        let kind = ShapeKind::Text {
            position: self.at(x, y),
            text,
            anchor,
            // Text renderers apply rotation in screen space, so 0 stays level
            // whatever the camera rotation.
            rotation: 0.0,
            scale: self.world(size),
            font: None,
            weight: crate::DEFAULT_FONT_WEIGHT,
        };
        overlay(kind, overlay_style(Some(fill), None))
    }
}

fn overlay(kind: ShapeKind, style: ShapeStyle) -> Shape {
    Shape { kind, style, visible: true }
}

fn overlay_style(fill: Option<Color>, stroke: Option<Stroke>) -> ShapeStyle {
    ShapeStyle { fill, stroke, opacity: 1.0, layer: Layer::Overlay, label: None }
}

fn corner_point(corner: HudCorner, (a0, a1): (Vec2, Vec2)) -> (f32, f32, Anchor) {
    match corner {
        HudCorner::TopLeft => (a0.x + MARGIN, a0.y + MARGIN, Anchor::TopLeft),
        HudCorner::TopRight => (a1.x - MARGIN, a0.y + MARGIN, Anchor::TopRight),
        HudCorner::BottomLeft => (a0.x + MARGIN, a1.y - MARGIN, Anchor::BottomLeft),
        HudCorner::BottomRight => (a1.x - MARGIN, a1.y - MARGIN, Anchor::BottomRight),
    }
}

// `text` cut to fit `width` pixels, ending in `…` when cut.
// shortcut: estimates glyphs at 0.55 em since the scene has no font metrics;
// measure with the text atlas if labels overflow or truncate too eagerly.
fn fit(text: &str, width: f32, size: f32) -> String {
    let max = (width / (0.55 * size)).floor().max(0.0) as usize;
    if text.chars().count() <= max {
        text.to_string()
    } else if max == 0 {
        String::new()
    } else {
        text.chars().take(max - 1).chain(std::iter::once('…')).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, CameraMode, Sequence};

    fn text_of(shapes: &[Shape]) -> Option<String> {
        shapes.iter().find_map(|s| match &s.kind {
            ShapeKind::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
    }

    #[test]
    fn empty_hud_draws_nothing() {
        assert!(Scene::new().hud_overlays(640.0, 480.0).is_empty());
    }

    #[test]
    fn clock_shows_cursor_and_unit() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(10.0);
        seq.move_atom_in(atom, Vec3::new(4.0, 0.0, 0.0), 4.0);
        scene.append(&seq).unwrap();
        scene.set_time_unit("µs", 1.0);
        scene.set_hud(Hud { clock: Some(HudClock { show_total: true, ..Default::default() }), ..Default::default() });
        scene.seek(1.5);
        assert_eq!(text_of(&scene.hud_overlays(640.0, 480.0)).as_deref(), Some("t = 1.50 / 4.00 µs"));
    }

    #[test]
    fn hud_lands_on_fixed_pixels_under_any_camera() {
        let mut scene = Scene::new();
        scene.set_hud(Hud { clock: Some(HudClock::default()), ..Default::default() });
        for (center, zoom, rotation) in [(Vec2::ZERO, 10.0, 0.0), (Vec2::new(30.0, -5.0), 2.0, 0.7)] {
            scene.set_camera(CameraMode::Orthographic { center, zoom, rotation });
            let shapes = scene.hud_overlays(800.0, 600.0);
            let ShapeKind::Text { position, scale, .. } = shapes[0].kind else { panic!("expected text") };
            let s = scene.world_to_screen(position.truncate(), 800.0, 600.0);
            assert!((s - Vec2::new(MARGIN, MARGIN)).length() < 1e-2, "{s:?}");
            // 18 px text whatever the zoom.
            assert!((scale / (zoom / 600.0) - 18.0).abs() < 1e-2, "{scale} {zoom}");
        }
    }

    #[test]
    fn progress_fills_with_cursor() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(10.0);
        seq.move_atom_in(atom, Vec3::new(4.0, 0.0, 0.0), 4.0);
        scene.append(&seq).unwrap();
        scene.set_hud(Hud { progress: Some(HudProgress::default()), ..Default::default() });
        scene.seek(0.0);
        assert_eq!(scene.hud_overlays(400.0, 300.0).len(), 1, "track only at t = 0");
        scene.seek(1.0);
        let shapes = scene.hud_overlays(400.0, 300.0);
        let ShapeKind::Polygon { vertices } = &shapes[1].kind else { panic!("expected fill") };
        let right = scene.world_to_screen(vertices[1].truncate(), 400.0, 300.0).x;
        assert!((right - 100.0).abs() < 1e-2, "quarter of 400 px, got {right}");
    }

    #[test]
    fn minimap_has_panel_dots_and_view() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(-5.0, 0.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(5.0, 2.0, 0.0)));
        scene.set_hud(Hud { minimap: Some(HudMinimap::default()), ..Default::default() });
        let shapes = scene.hud_overlays(800.0, 600.0);
        assert_eq!(shapes.len(), 4, "panel + 2 dots + view outline");
        assert!(matches!(shapes[3].kind, ShapeKind::Line { closed: true, .. }));
    }

    // Pixel rectangle of the minimap panel (the first shape).
    fn panel_px(scene: &Scene, shapes: &[Shape], w: f32, h: f32) -> (Vec2, Vec2) {
        let ShapeKind::Polygon { vertices } = &shapes[0].kind else { panic!("expected panel") };
        let pts: Vec<Vec2> = vertices.iter().map(|v| scene.world_to_screen(v.truncate(), w, h)).collect();
        pts.iter().fold((pts[0], pts[0]), |(lo, hi), &p| (lo.min(p), hi.max(p)))
    }

    #[test]
    fn minimap_frame_stays_put_while_the_camera_moves() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(-5.0, 0.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(5.0, 2.0, 0.0)));
        scene.set_hud(Hud { minimap: Some(HudMinimap::default()), ..Default::default() });
        let mut panels = Vec::new();
        let mut outlines = Vec::new();
        for (center, zoom) in [(Vec2::ZERO, 20.0), (Vec2::new(4.0, 1.0), 3.0), (Vec2::new(-30.0, 0.0), 50.0)] {
            scene.set_camera(CameraMode::Orthographic { center, zoom, rotation: 0.0 });
            let shapes = scene.hud_overlays(800.0, 600.0);
            panels.push(panel_px(&scene, &shapes, 800.0, 600.0));
            let ShapeKind::Line { points, .. } = &shapes.last().unwrap().kind else { panic!("outline") };
            outlines.push(scene.world_to_screen(points[0].truncate(), 800.0, 600.0));
        }
        for p in &panels[1..] {
            assert!((p.0 - panels[0].0).length() < 0.1 && (p.1 - panels[0].1).length() < 0.1, "{panels:?}");
        }
        assert!((outlines[0] - outlines[1]).length() > 1.0, "the view moves on the map");
    }

    #[test]
    fn minimap_uses_an_explicit_region() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::ZERO));
        let region = (Vec2::new(-10.0, -5.0), Vec2::new(10.0, 5.0));
        scene.set_hud(Hud { minimap: Some(HudMinimap { size: 200.0, region: Some(region), ..Default::default() }), ..Default::default() });
        let shapes = scene.hud_overlays(800.0, 600.0);
        let (lo, hi) = panel_px(&scene, &shapes, 800.0, 600.0);
        // 20 × 10 world units → 200 × 100 px, plus 6 px padding each side.
        assert!(((hi - lo) - Vec2::new(212.0, 112.0)).length() < 0.1, "{:?}", hi - lo);
    }

    fn two_lane_scene() -> Scene {
        use crate::{Gantt, GanttLane, GanttOp};
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(10.0);
        seq.move_atom_in(atom, Vec3::new(4.0, 0.0, 0.0), 10.0);
        scene.append(&seq).unwrap();
        let gantt = Gantt::new()
            .lane(GanttLane::new("AOD").op(GanttOp::new(0.0, 5.0, "move")))
            .lane(GanttLane::new("Rydberg").op(GanttOp::new(6.0, 7.0, "CZ")));
        scene.set_gantt(gantt).unwrap();
        scene
    }

    fn texts(shapes: &[Shape]) -> Vec<String> {
        shapes.iter().filter_map(|s| match &s.kind { ShapeKind::Text { text, .. } => Some(text.clone()), _ => None }).collect()
    }

    fn cursor_x(scene: &Scene, shapes: &[Shape]) -> f32 {
        let ShapeKind::Line { points, closed: false } = &shapes.last().unwrap().kind else { panic!("cursor line") };
        scene.world_to_screen(points[0].truncate(), 800.0, 600.0).x
    }

    #[test]
    fn gantt_strip_draws_lanes_bars_and_cursor() {
        let mut scene = two_lane_scene();
        scene.set_hud(Hud { gantt: Some(HudGantt::default()), ..Default::default() });
        scene.seek(5.0);
        let shapes = scene.hud_overlays(800.0, 600.0);
        assert_eq!(texts(&shapes), ["AOD", "move", "Rydberg", "CZ"]);
        // Whole program fitted: the cursor at 5 of 10 sits mid-way along the plot.
        let gutter = 0.15 * 800.0;
        let mid = gutter + 0.5 * (800.0 - 4.0 - gutter);
        assert!((cursor_x(&scene, &shapes) - mid).abs() < 0.5);
    }

    #[test]
    fn gantt_window_scrolls_with_the_cursor() {
        let mut scene = two_lane_scene();
        scene.set_hud(Hud { gantt: Some(HudGantt { window: Some(2.0), ..Default::default() }), ..Default::default() });
        scene.seek(6.5);
        let shapes = scene.hud_overlays(800.0, 600.0);
        // Window [6, 8]: the CZ bar is in view, the move bar is not.
        assert_eq!(texts(&shapes), ["AOD", "Rydberg", "CZ"]);
        let gutter = 0.15 * 800.0;
        let quarter = gutter + 0.25 * (800.0 - 4.0 - gutter);
        assert!((cursor_x(&scene, &shapes) - quarter).abs() < 0.5);
    }

    #[test]
    fn gantt_strip_pushes_the_clock_out_of_its_edge() {
        let mut scene = two_lane_scene();
        let hud = Hud {
            clock: Some(HudClock { corner: HudCorner::BottomLeft, ..Default::default() }),
            gantt: Some(HudGantt::default()),
            ..Default::default()
        };
        scene.set_hud(hud);
        let shapes = scene.hud_overlays(800.0, 600.0);
        let clock = shapes.iter().find(|s| matches!(&s.kind, ShapeKind::Text { text, .. } if text.starts_with("t = "))).unwrap();
        let ShapeKind::Text { position, .. } = clock.kind else { unreachable!() };
        let y = scene.world_to_screen(position.truncate(), 800.0, 600.0).y;
        assert!((y - (600.0 - 120.0 - MARGIN)).abs() < 0.5, "{y}");
    }

    #[test]
    fn gantt_hud_without_a_chart_draws_nothing() {
        let mut scene = Scene::new();
        scene.set_hud(Hud { gantt: Some(HudGantt::default()), ..Default::default() });
        assert!(scene.hud_overlays(800.0, 600.0).is_empty());
    }

    #[test]
    fn fit_truncates_with_an_ellipsis() {
        assert_eq!(fit("hello", 100.0, 10.0), "hello");
        assert_eq!(fit("hello world", 33.0, 10.0), "hello…");
        assert_eq!(fit("hello", 1.0, 10.0), "");
    }

    #[test]
    fn hud_lays_out_inside_the_given_area() {
        let mut scene = Scene::new();
        scene.set_hud(Hud { clock: Some(HudClock::default()), ..Default::default() });
        let area = (Vec2::new(30.0, 20.0), Vec2::new(770.0, 550.0));
        let shapes = scene.hud_overlays_in(800.0, 600.0, area);
        let ShapeKind::Text { position, .. } = shapes[0].kind else { panic!("expected text") };
        let s = scene.world_to_screen(position.truncate(), 800.0, 600.0);
        assert!((s - (area.0 + Vec2::splat(MARGIN))).length() < 1e-2, "{s:?}");
    }
}
