// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! SVG export for atomdance scenes.
//!
//! Produces a self-contained SVG string from a [`Scene`]. Useful for
//! publication-quality figures that can be edited in Inkscape or
//! embedded in LaTeX.

use std::fmt::Write;

use atomdance_scene::helpers::marker_polygon;
use atomdance_scene::{
    Anchor, Atom, Camera, CameraMode, Color, EntityLabel, MarkerShape, ResolvedAtomStyle,
    ResolvedTrapStyle, Scene, Shape, ShapeKind, ShapeStyle, Stroke, Trap, TrapKind, Waypoint,
};
use glam::{Vec2, Vec3};

use crate::wgpu_backend::{aod_spot_traps, drawn_shapes, tone_lines};

/// Options for SVG export.
pub struct SvgOptions {
    /// Width of the SVG document (its `width` attribute); the view box follows the
    /// scene camera.
    pub width: f32,
    /// Height of the SVG document.
    pub height: f32,
    /// Background fill.
    pub background: Color,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            width: 800.0,
            height: 600.0,
            background: Color::rgba(0.15, 0.15, 0.18, 1.0),
        }
    }
}

/// Render a scene to an SVG string.
pub fn export_svg(scene: &Scene, opts: &SvgOptions) -> String {
    let cam = scene.camera();
    let (vb_x, vb_y, vb_w, vb_h) = viewbox_from_camera(cam, opts.width, opts.height);

    let mut svg = String::with_capacity(4096);

    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{} {} {} {}">"#,
        opts.width, opts.height, vb_x, vb_y, vb_w, vb_h,
    );

    let _ = write!(
        svg,
        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
        vb_x, vb_y, vb_w, vb_h,
        color_to_css(&opts.background),
    );

    // Background and Default-layer shapes draw before traps/atoms, mirroring the
    // GPU path (wgpu_backend) so entities sit on top. Default is the actual
    // default layer, so omitting it dropped the most common case.
    for shape in drawn_shapes(scene).filter(|s| s.style.layer.draws_under_entities()) {
        write_shape(&mut svg, shape, vb_h);
    }

    // AODs draw like the GPU path: tone lines under everything else, spots as
    // tweezers styled by their AOD.
    let aods: Vec<_> = scene.aods().map(|(_, a)| a).filter(|a| a.enabled && a.visible).collect();
    let (lo, hi) = (Vec2::new(vb_x, -(vb_y + vb_h)), Vec2::new(vb_x + vb_w, -vb_y));
    for aod in aods.iter().filter(|a| a.tone_lines) {
        // At least 1.5 px wide, as on screen.
        for line in tone_lines(scene, aod, lo, hi, 1.5 * vb_w / opts.width.max(1.0)) {
            write_shape(&mut svg, &line, vb_h);
        }
    }

    for (_, trap) in scene.traps() {
        if trap.visible {
            let resolved = scene.resolve_trap_style(trap);
            write_trap(&mut svg, trap, &resolved);
        }
    }
    for trap in aods.iter().flat_map(|a| aod_spot_traps(a)) {
        write_trap(&mut svg, &trap, &scene.resolve_trap_style(&trap));
    }

    for (_, atom) in scene.atoms() {
        if atom.visible {
            let resolved = scene.resolve_atom_style(atom);
            write_atom(&mut svg, atom, &resolved);
        }
    }

    // Waypoint markers (their labels are backing Text shapes, drawn below).
    for (_, wp) in scene.waypoints() {
        write_waypoint(&mut svg, wp);
    }

    for shape in drawn_shapes(scene).filter(|s| !s.style.layer.draws_under_entities()) {
        write_shape(&mut svg, shape, vb_h);
    }

    // Labels are not theme-driven, so read the override directly.
    let atom_labels = scene.atoms().filter(|(_, a)| a.visible).filter_map(|(_, a)| Some((a.style.label.as_ref()?, a.position)));
    let trap_labels = scene.traps().filter(|(_, t)| t.visible).filter_map(|(_, t)| Some((t.style.label.as_ref()?, t.position)));
    for (label, position) in atom_labels.chain(trap_labels) {
        write_entity_label(&mut svg, label, position);
    }

    svg.push_str("</svg>");
    svg
}

fn viewbox_from_camera(cam: &Camera, w: f32, h: f32) -> (f32, f32, f32, f32) {
    match cam.mode {
        CameraMode::Orthographic { center, zoom, .. } => {
            let aspect = w / h;
            let half_h = zoom / 2.0;
            let half_w = half_h * aspect;
            // Negate Y: SVG is top-down, scene is bottom-up.
            (center.x - half_w, -(center.y + half_h), half_w * 2.0, half_h * 2.0)
        }
        CameraMode::Perspective { .. } => {
            // No meaningful 2D projection for 3D cameras; use a sensible default.
            let aspect = w / h;
            (-5.0 * aspect, -5.0, 10.0 * aspect, 10.0)
        }
    }
}

fn write_trap(svg: &mut String, trap: &Trap, style: &ResolvedTrapStyle) {
    let r = style.radius;
    let alpha = style.opacity * trap.intensity;
    let c = &style.color;

    if style.glow <= 0.0 && style.stroke_width > 0.0 {
        // Ring: the stroke sits inside the radius, as on the GPU.
        let sw = style.stroke_width * r;
        let fill = match trap.kind {
            TrapKind::Static => "none".to_string(),
            TrapKind::Dynamic => color_to_css(&c.with_alpha(alpha * 0.3)),
        };
        open_marker(svg, style.shape, trap.position, r - sw * 0.5);
        let _ = write!(svg, r#" fill="{fill}" stroke="{}" stroke-width="{sw:.3}""#, color_to_css(c));
    } else {
        open_marker(svg, style.shape, trap.position, r);
        let _ = write!(svg, r#" fill="{}""#, color_to_css(c));
    }
    let _ = write!(svg, r#" opacity="{alpha:.2}"/>"#);
}

fn write_atom(svg: &mut String, atom: &Atom, style: &ResolvedAtomStyle) {
    // The GPU draws the border inside the radius; SVG centres a stroke on the
    // outline, so inset the outline by half the border to keep the same size.
    let inset = style.border.as_ref().map_or(0.0, |b| b.width * 0.5);
    open_marker(svg, style.shape, atom.position, style.radius - inset);
    let _ = write!(svg, r#" fill="{}" opacity="{:.2}""#, color_to_css(&style.color), style.opacity);
    if let Some(border) = &style.border {
        // The border width is in world units.
        let _ = write!(svg, r#" stroke="{}" stroke-width="{:.3}""#, color_to_css(&border.color), border.width);
    }
    svg.push_str("/>");
}

fn write_waypoint(svg: &mut String, wp: &Waypoint) {
    // The colour carries the alpha; no separate opacity.
    open_marker(svg, wp.style.shape, wp.position, wp.style.radius.max(1e-4));
    let _ = write!(svg, r#" fill="{}"/>"#, color_to_css(&wp.style.color));
}

// Open a marker element: a <polygon> for polygon markers, a <circle> for round
// ones. The caller writes the paint attributes and closes it.
fn open_marker(svg: &mut String, shape: MarkerShape, center: Vec3, r: f32) {
    if let Some(verts) = marker_polygon(shape, center, r) {
        let _ = write!(svg, r#"<polygon points="{}""#, points_attr(&verts));
    } else {
        let _ = write!(svg, r#"<circle cx="{}" cy="{}" r="{r}""#, center.x, -center.y);
    }
}

fn points_attr(verts: &[Vec3]) -> String {
    let pts: Vec<String> = verts.iter().map(|v| format!("{:.3},{:.3}", v.x, -v.y)).collect();
    pts.join(" ")
}

// SVG text-anchor and dominant-baseline placing text at `anchor`.
fn anchor_attrs(anchor: Anchor) -> (&'static str, &'static str) {
    match anchor {
        Anchor::Center => ("middle", "central"),
        Anchor::TopLeft => ("start", "text-before-edge"),
        Anchor::TopRight => ("end", "text-before-edge"),
        Anchor::BottomLeft => ("start", "text-after-edge"),
        Anchor::BottomRight => ("end", "text-after-edge"),
    }
}

fn write_entity_label(svg: &mut String, label: &EntityLabel, position: Vec3) {
    let (text_anchor, baseline) = anchor_attrs(label.anchor);
    let _ = write!(
        svg,
        r#"<text x="{}" y="{}" font-size="{}" text-anchor="{text_anchor}" dominant-baseline="{baseline}" fill="{}">{}</text>"#,
        position.x + label.offset[0],
        -(position.y + label.offset[1]),
        label.scale,
        color_to_css(&label.color),
        escape_xml(&label.text),
    );
}

// Fill (or none), stroke and opacity of a filled shape, closing the element.
fn write_paint(svg: &mut String, style: &ShapeStyle) {
    match &style.fill {
        Some(fill) => {
            let _ = write!(svg, r#" fill="{}""#, color_to_css(fill));
        }
        None => svg.push_str(r#" fill="none""#),
    }
    if let Some(stroke) = &style.stroke {
        write_stroke(svg, stroke);
    }
    let _ = write!(svg, r#" opacity="{:.2}"/>"#, style.opacity);
}

// Write a stroke's colour, width, and (if set) its dash pattern.
fn write_stroke(svg: &mut String, stroke: &Stroke) {
    let _ = write!(
        svg,
        r#" stroke="{}" stroke-width="{:.3}""#,
        color_to_css(&stroke.color),
        stroke.width,
    );
    if let Some(d) = &stroke.dash {
        let _ = write!(svg, r#" stroke-dasharray="{:.3} {:.3}""#, d.dash, d.gap);
    }
}

fn write_shape(svg: &mut String, shape: &Shape, _vb_h: f32) {
    let opacity = shape.style.opacity;

    match &shape.kind {
        ShapeKind::Rect { min, max, corner_radius } => {
            let x = min.x;
            let y = -max.y; // SVG Y-axis is top-down
            let w = max.x - min.x;
            let h = max.y - min.y;

            let _ = write!(svg, r#"<rect x="{x}" y="{y}" width="{w}" height="{h}""#);
            if *corner_radius > 0.0 {
                // Capped like the GPU path, so a large radius gives a stadium.
                let rx = corner_radius.min(w * 0.5).min(h * 0.5);
                let _ = write!(svg, r#" rx="{rx}""#);
            }
            write_paint(svg, &shape.style);
        }
        ShapeKind::Circle { center, radius } => {
            let _ = write!(svg, r#"<circle cx="{}" cy="{}" r="{radius}""#, center.x, -center.y);
            write_paint(svg, &shape.style);
        }
        ShapeKind::Polygon { vertices } => {
            if vertices.len() < 3 {
                return;
            }
            let _ = write!(svg, r#"<polygon points="{}""#, points_attr(vertices));
            write_paint(svg, &shape.style);
        }
        ShapeKind::Line { points, closed } => {
            if points.len() < 2 {
                return;
            }
            let _ = write!(svg, r#"<polyline points=""#);
            for p in points {
                let _ = write!(svg, "{},{} ", p.x, -p.y);
            }
            // A closed outline (gate circle/stadium, etc.) must return to its
            // first point — a polyline would otherwise leave the loop open.
            if *closed {
                let _ = write!(svg, "{},{} ", points[0].x, -points[0].y);
            }
            let _ = write!(svg, r#"" fill="none""#);
            if let Some(stroke) = &shape.style.stroke {
                write_stroke(svg, stroke);
            }
            let _ = write!(svg, r#" opacity="{opacity:.2}"/>"#);
        }
        ShapeKind::Arrow { from, to } => {
            let _ = write!(
                svg,
                r#"<line x1="{}" y1="{}" x2="{}" y2="{}""#,
                from.x, -from.y, to.x, -to.y,
            );
            if let Some(stroke) = &shape.style.stroke {
                write_stroke(svg, stroke);
            }
            let _ = write!(svg, r#" opacity="{opacity:.2}"/>"#);
        }
        ShapeKind::Text { position, text, anchor, rotation, scale, font, weight } => {
            let cx = position.x;
            let cy = -position.y;
            let (text_anchor, baseline) = anchor_attrs(*anchor);
            let _ = write!(
                svg,
                r#"<text x="{cx}" y="{cy}" font-size="{scale}" text-anchor="{text_anchor}" dominant-baseline="{baseline}""#,
            );
            if let Some(font) = font {
                let _ = write!(svg, r#" font-family="{}""#, escape_xml(font));
            }
            if *weight != atomdance_scene::DEFAULT_FONT_WEIGHT {
                let _ = write!(svg, r#" font-weight="{weight}""#);
            }
            if rotation.abs() > f32::EPSILON {
                // Scene rotation is CCW in math convention (Y up); SVG Y-axis
                // points down, so we negate the angle and convert to degrees.
                let deg = -rotation.to_degrees();
                let _ = write!(svg, r#" transform="rotate({deg:.3} {cx} {cy})""#);
            }
            if let Some(fill) = &shape.style.fill {
                let _ = write!(svg, r#" fill="{}""#, color_to_css(fill));
            }
            let _ = write!(svg, r#" opacity="{opacity:.2}">{}</text>"#, escape_xml(text));
        }
    }
}

fn color_to_css(c: &Color) -> String {
    let r = (c.r * 255.0).round() as u8;
    let g = (c.g * 255.0).round() as u8;
    let b = (c.b * 255.0).round() as u8;
    if c.a < 1.0 {
        format!("rgba({r},{g},{b},{:.2})", c.a)
    } else {
        format!("rgb({r},{g},{b})")
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomdance_scene::{Anchor, Layer, Scene, Shape, ShapeKind, ShapeStyle};
    use glam::Vec3;

    fn add_text_at(scene: &mut Scene, text: &str, rotation: f32) {
        scene.add_shape(Shape {
            kind: ShapeKind::Text {
                position: Vec3::new(1.0, 2.0, 0.0),
                text: text.into(),
                anchor: Anchor::Center,
                rotation,
                scale: atomdance_scene::DEFAULT_TEXT_SCALE,
                font: None,
                weight: atomdance_scene::DEFAULT_FONT_WEIGHT,
            },
            style: ShapeStyle {
                fill: Some(Color::rgba(1.0, 1.0, 1.0, 1.0)),
                stroke: None,
                opacity: 1.0,
                layer: Layer::Overlay,
                label: None,
            },
            visible: true,
        });
    }

    #[test]
    fn svg_dashed_gate_emits_dasharray() {
        let mut scene = Scene::new();
        atomdance_scene::helpers::create_gate_1q(
            &mut scene,
            Vec3::ZERO,
            0.5,
            &atomdance_scene::helpers::GateStyle::default(),
        );
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains("stroke-dasharray="), "svg was: {out}");
        assert!(out.contains("<polyline"), "svg was: {out}");
    }

    #[test]
    fn svg_renders_fired_gate_overlay() {
        use atomdance_scene::{Gate, Sequence, Trap, TrapKind};
        let mut scene = Scene::new();
        let a = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let b = scene.add_trap(Trap::new(Vec3::new(2.0, 0.0, 0.0), TrapKind::Static));
        let cz = scene.add_gate(Gate::new("CZ"));
        let mut seq = Sequence::new(5.0);
        seq.gate(cz, vec![vec![a, b]], 2.0);
        scene.append(&seq).unwrap();

        scene.seek(1.0); // inside the fire
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains("stroke-dasharray="), "dashed overlay expected: {out}");
        assert!(out.contains(">CZ</text>"), "gate label expected: {out}");

        scene.seek(4.0); // after the fire — overlay gone
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(!out.contains(">CZ</text>"), "overlay should be gone: {out}");
    }

    #[test]
    fn svg_horizontal_text_has_no_transform() {
        let mut scene = Scene::new();
        add_text_at(&mut scene, "hello", 0.0);
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains(">hello</text>"));
        assert!(!out.contains("transform=\"rotate"));
    }

    #[test]
    fn svg_rotated_text_emits_rotate_transform() {
        let mut scene = Scene::new();
        add_text_at(&mut scene, "y [µm]", std::f32::consts::FRAC_PI_2);
        let out = export_svg(&scene, &SvgOptions::default());
        // Scene angle π/2 CCW → SVG rotate(-90, cx, cy). cy is negated (SVG Y-down).
        assert!(out.contains("transform=\"rotate(-90"), "svg was: {out}");
        // Pivot matches the text position (x=1, y_svg=-2).
        assert!(out.contains(" 1 -2)\""), "svg was: {out}");
    }

    #[test]
    fn svg_includes_default_layer_shapes() {
        // Default is the default shape layer; the GPU path draws it (pre-trap),
        // so SVG must too — it was previously dropped.
        let mut scene = Scene::new();
        scene.add_shape(Shape {
            kind: ShapeKind::Circle { center: Vec3::ZERO, radius: 1.0 },
            style: ShapeStyle {
                fill: Some(Color::rgba(0.1, 0.2, 0.3, 1.0)),
                stroke: None,
                opacity: 1.0,
                layer: Layer::Default,
                label: None,
            },
            visible: true,
        });
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains("<circle"), "default-layer circle should appear: {out}");
    }

    #[test]
    fn svg_exports_polygon_shapes() {
        let mut scene = Scene::new();
        scene.add_shape(Shape {
            kind: ShapeKind::Polygon {
                vertices: vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            },
            style: ShapeStyle {
                fill: Some(Color::rgba(0.1, 0.2, 0.3, 1.0)),
                stroke: Some(Stroke::new(Color::WHITE, 0.05)),
                opacity: 1.0,
                layer: Layer::Background,
                label: None,
            },
            visible: true,
        });
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains("<polygon points="), "svg was: {out}");
        assert!(out.contains(r#" 0.000,-1.000" fill="rgb(26,51,77)""#), "svg was: {out}");
        assert!(out.contains(r#"stroke-width="0.050""#), "svg was: {out}");
    }

    #[test]
    fn svg_trap_honours_marker_shape() {
        use atomdance_scene::{MarkerShape, TrapStyle};
        let mut scene = Scene::new();
        let style = TrapStyle { shape: Some(MarkerShape::Square), ..TrapStyle::default() };
        scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static).with_style(style));
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains("<polygon"), "square trap should be a polygon: {out}");
        assert!(!out.contains("<circle"), "svg was: {out}");
    }

    #[test]
    fn svg_exports_aod_spots() {
        use atomdance_scene::{Aod, TrapStyle};
        let mut scene = Scene::new();
        scene.add_aod(Aod::grid(Vec3::ZERO, 3, 2, 1.0, TrapStyle::default()));
        let out = export_svg(&scene, &SvgOptions::default());
        assert_eq!(out.matches("<circle").count(), 6, "svg was: {out}");
    }

    #[test]
    fn svg_atom_border_width_is_in_world_units() {
        use atomdance_scene::{AtomStyle, Border};
        let mut scene = Scene::new();
        let style = AtomStyle {
            radius: Some(0.15),
            border: Some(Border::new(Color::WHITE, 0.05)),
            ..AtomStyle::default()
        };
        scene.add_atom(Atom::new(Vec3::ZERO).with_style(style));
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains(r#"stroke-width="0.050""#), "svg was: {out}");
        // Inset by half the border, so the outer edge stays at the radius.
        assert!(out.contains(r#"r="0.125""#), "svg was: {out}");
    }

    #[test]
    fn svg_waypoint_alpha_applies_once() {
        let mut scene = Scene::new();
        let mut wp = Waypoint::new(&mut scene, Vec3::ZERO, None::<String>);
        wp.style.color = Color::rgba(1.0, 0.0, 0.0, 0.5);
        scene.add_waypoint(wp);
        let out = export_svg(&scene, &SvgOptions::default());
        assert!(out.contains("rgba(255,0,0,0.50)"), "svg was: {out}");
        assert!(!out.contains(r#"opacity="0.50""#), "alpha applied twice: {out}");
    }

    #[test]
    fn svg_exports_labels_of_visible_entities() {
        use atomdance_scene::{AtomStyle, EntityLabel, TrapStyle};
        let mut scene = Scene::new();
        let label = |t: &str| Some(EntityLabel::new(t));
        scene.add_atom(Atom::new(Vec3::ZERO).with_style(AtomStyle { label: label("q0"), ..AtomStyle::default() }));
        let mut hidden = Atom::new(Vec3::X).with_style(AtomStyle { label: label("gone"), ..AtomStyle::default() });
        hidden.visible = false;
        scene.add_atom(hidden);
        let trap_label = EntityLabel { anchor: Anchor::TopLeft, ..EntityLabel::new("t0") };
        let trap_style = TrapStyle { label: Some(trap_label), ..TrapStyle::default() };
        scene.add_trap(Trap::new(Vec3::Y, TrapKind::Static).with_style(trap_style));
        let out = export_svg(&scene, &SvgOptions::default());
        // The default anchor centres the label on the atom.
        assert!(out.contains(r#"text-anchor="middle" dominant-baseline="central""#), "svg was: {out}");
        assert!(out.contains(">q0</text>"), "svg was: {out}");
        assert!(out.contains(r#"text-anchor="start" dominant-baseline="text-before-edge""#), "svg was: {out}");
        assert!(out.contains(">t0</text>"), "svg was: {out}");
        assert!(!out.contains("gone"), "hidden atom's label exported: {out}");
    }
}
