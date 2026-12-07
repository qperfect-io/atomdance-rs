// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

mod rotated_text_pipeline;
pub(crate) mod text_pipeline;
pub use text_pipeline::register_font;

use std::mem;

use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use wgpu::util::DeviceExt;

use atomdance_scene::ccd::{CcdImager, Emitter, SensorWindow};
use atomdance_scene::{
    Anchor, Atom, Color, ResolvedAtomStyle, ResolvedTrapStyle, Scene, SelectableEntity,
    Shape, ShapeKind, Trap, TrapKind,
};
use glam::Vec2;

// GPU instance types

/// Per-instance data for a circle drawn via SDF (atoms, traps).
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct CircleInstance {
    /// Centre in world units (x, y).
    pub center: [f32; 2],         //  0 .. 8
    /// Radius in world units.
    pub radius: f32,              //  8 .. 12
    /// Fill colour, RGBA.
    pub fill_color: [f32; 4],     // 12 .. 28
    /// Border colour, RGBA.
    pub stroke_color: [f32; 4],   // 28 .. 44
    /// Border width as a fraction of the radius; with glow, the glow core
    /// brightness shift instead.
    pub stroke_width: f32,        // 44 .. 48
    /// Glow strength (0 = no glow).
    pub glow_intensity: f32,      // 48 .. 52
    /// Glow extent as a multiple of the radius.
    pub glow_radius_scale: f32,   // 52 .. 56
    /// Relative CCD fluorescence brightness (1.0 = full). Read CPU-side by the
    /// CCD splat; the schematic circle pipeline's vertex attributes don't bind
    /// it, so it is trailing data there (the stride tracks `size_of`).
    pub emission: f32,            // 56 .. 60
    /// Marker shape as `MarkerShape as u32` (0=Circle…3=Cross). Bound by the
    /// circle pipeline so the shader can overlay a crosshair for AOD tweezers.
    pub shape: u32,               // 60 .. 64
}

/// Per-instance data for an axis-aligned rectangle (shapes, grid lines).
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct QuadInstance {
    /// Lower-left corner in world units.
    pub min_pos: [f32; 2],
    /// Upper-right corner in world units.
    pub max_pos: [f32; 2],
    /// Fill colour, RGBA.
    pub color: [f32; 4],
}

/// Per-vertex data for filled polygon triangles (fan-triangulated on CPU).
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct TriVertex {
    /// Vertex position in world units.
    pub pos: [f32; 2],
    /// Vertex colour, RGBA.
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct ViewportUniform {
    projection: [[f32; 4]; 4], // 64 bytes, 16-byte aligned
}

// Render data extracted from a Scene

/// A text item to be rendered (extracted from ShapeKind::Text and entity labels).
#[derive(Clone, Debug)]
pub struct TextItem {
    /// The string to draw.
    pub text: String,
    /// Anchor x in world units.
    pub x: f32,
    /// Anchor y in world units.
    pub y: f32,
    /// Text colour, RGBA.
    pub color: [f32; 4],
    /// Text height in world units.
    pub scale: f32,
    /// Counter-clockwise rotation in radians around `(x, y)`. 0 = horizontal.
    /// Entity labels (atom/trap) always use 0; only text shapes carry rotation.
    pub rotation: f32,
    /// Where `(x, y)` sits on the rendered glyph box: the text shape's or
    /// entity label's own anchor.
    pub anchor: Anchor,
    /// Font family; `None` is the bundled Inter.
    pub font: Option<String>,
    /// CSS-style font weight (400 regular, 700 bold).
    pub weight: u16,
}

/// Per-frame renderable data extracted from a Scene.
pub struct RenderData {
    /// Rectangles on the background layer.
    pub background_quads: Vec<QuadInstance>,
    /// Filled polygon triangles on the background layer.
    pub background_tris: Vec<TriVertex>,
    /// Trap/tweezer circles (always drawn schematically).
    pub trap_circles: Vec<CircleInstance>,
    /// Atom circles (drawn schematically; replaced by the camera image in CCD mode).
    pub atom_circles: Vec<CircleInstance>,
    /// Visible atoms as light sources for the camera image in CCD mode.
    pub ccd_emitters: Vec<Emitter>,
    /// Selection highlight rings for selected entities.
    pub selection_circles: Vec<CircleInstance>,
    /// Rectangles on the foreground and overlay layers.
    pub foreground_quads: Vec<QuadInstance>,
    /// Filled polygon triangles on the foreground/overlay layer.
    pub foreground_tris: Vec<TriVertex>,
    /// Text shapes and entity labels.
    pub text_items: Vec<TextItem>,
    /// World-to-clip projection of the scene camera.
    pub projection: Mat4,
    /// Viewport width in pixels.
    pub viewport_width: f32,
    /// Viewport height in pixels.
    pub viewport_height: f32,
}

impl RenderData {
    /// Extract renderable instances from a scene for a given viewport size.
    pub fn extract(scene: &Scene, viewport_width: f32, viewport_height: f32) -> Self {
        let full = (glam::Vec2::ZERO, glam::Vec2::new(viewport_width, viewport_height));
        Self::extract_with_hud_area(scene, viewport_width, viewport_height, full)
    }

    /// Like [`extract`](Self::extract), with the HUD laid out inside
    /// `hud_area` (`(min, max)` pixels) rather than the whole viewport. See
    /// [`Scene::hud_overlays_in`].
    pub fn extract_with_hud_area(
        scene: &Scene,
        viewport_width: f32,
        viewport_height: f32,
        hud_area: (glam::Vec2, glam::Vec2),
    ) -> Self {
        let projection = scene.camera().projection(viewport_width, viewport_height);

        let mut background_quads = Vec::new();
        let mut background_tris = Vec::new();
        let mut trap_circles = Vec::new();
        let mut atom_circles = Vec::new();
        let mut ccd_emitters = Vec::new();
        let mut foreground_quads = Vec::new();
        let mut foreground_tris = Vec::new();
        let mut text_items = Vec::new();

        // Text is handled in the text pass.
        for shape in drawn_shapes(scene) {
            if shape.style.layer.draws_under_entities() {
                extract_shape(shape, &mut background_quads, &mut background_tris)
            } else {
                extract_shape(shape, &mut foreground_quads, &mut foreground_tris)
            }
        }

        // HUD last among shapes so it sits on top; its text joins the text pass below.
        let hud = scene.hud_overlays_in(viewport_width, viewport_height, hud_area);
        for shape in &hud {
            extract_shape(shape, &mut foreground_quads, &mut foreground_tris);
        }

        // Atom trails, fading in from their oldest point. Long trails are
        // downsampled to cap the segment count per atom.
        const MAX_TRAIL_SEGMENTS: usize = 512;
        const TRAIL_HALF_WIDTH: f32 = 0.03;
        for (id, trail) in scene.trajectories() {
            let color = scene.atom(*id).map_or(Color::WHITE, |a| scene.resolve_atom_style(a).color);
            let stride = trail.len().div_ceil(MAX_TRAIL_SEGMENTS).max(1);
            let points: Vec<Vec2> = trail.iter().step_by(stride).chain(trail.last()).map(|p| p.truncate()).collect();
            let n = points.len().saturating_sub(1).max(1) as f32;
            for (i, pair) in points.windows(2).enumerate() {
                // No round caps: they would overlap at every joint and stack
                // the trail's translucency into beads.
                let c = color.with_alpha(i as f32 / n * 0.5).to_array();
                segment_quad(&mut background_tris, pair[0], pair[1], TRAIL_HALF_WIDTH, c);
            }
        }

        for (_, trap) in scene.traps() {
            if !trap.visible {
                continue;
            }
            let resolved = scene.resolve_trap_style(trap);
            trap_circles.push(trap_to_circle(trap, &resolved));
        }

        // AOD spots: each enabled array draws one spot per tone crossing through
        // the exact tweezer path (a Dynamic trap styled by the AOD), so spots are
        // visually identical to tweezer traps. Positions reflect the live
        // (timeline-evaluated) tone state held on the AOD.
        for (_, aod) in scene.aods() {
            if !aod.enabled || !aod.visible {
                continue;
            }
            for trap in aod_spot_traps(aod) {
                let resolved = scene.resolve_trap_style(&trap);
                trap_circles.push(trap_to_circle(&trap, &resolved));
            }
            if aod.tone_lines {
                let (lo, hi) = view_bounds(scene.camera().projection(viewport_width, viewport_height));
                // At least 1.5 px wide, so the lines survive zooming out.
                let min_width = 1.5 * (hi.x - lo.x) / viewport_width.max(1.0);
                for line in tone_lines(scene, aod, lo, hi, min_width) {
                    extract_shape(&line, &mut background_quads, &mut background_tris);
                }
            }
        }

        for (_, atom) in scene.atoms() {
            if !atom.visible {
                continue;
            }
            let resolved = scene.resolve_atom_style(atom);
            atom_circles.push(atom_to_circle(atom, &resolved));
            ccd_emitters.push(Emitter { position: atom.position, brightness: resolved.emission });
        }

        // Waypoint markers render through the SDF circle pipeline (anti-aliased,
        // matching atom/trap markers) rather than as jagged fill polygons.
        // `emission = 0` keeps them out of the CCD fluorescence splat — they are
        // schematic annotations, not atoms.
        for (_, wp) in scene.waypoints() {
            atom_circles.push(CircleInstance {
                center: [wp.position.x, wp.position.y],
                radius: wp.style.radius.max(1e-4),
                fill_color: wp.style.color.to_array(),
                stroke_color: [0.0; 4],
                stroke_width: 0.0,
                glow_intensity: 0.0,
                glow_radius_scale: 1.0,
                emission: 0.0,
                shape: wp.style.shape as u32,
            });
        }

        // Selection highlight rings
        let ss = scene.selection_style();
        let selection_circles = scene
            .selection()
            .iter()
            .filter_map(|entity| match entity {
                SelectableEntity::Atom(id) => scene
                    .atom(*id)
                    .filter(|a| a.visible)
                    .map(|a| (a.position, scene.resolve_atom_style(a).radius)),
                SelectableEntity::Trap(id) => scene
                    .trap(*id)
                    .filter(|t| t.visible)
                    .map(|t| (t.position, scene.resolve_trap_style(t).radius)),
            })
            .map(|(p, radius)| CircleInstance {
                center: [p.x, p.y],
                radius: radius + ss.expansion,
                fill_color: [0.0, 0.0, 0.0, 0.0],
                stroke_color: ss.color.to_array(),
                stroke_width: ss.ring_width,
                glow_intensity: 0.0,
                glow_radius_scale: 1.0,
                emission: 1.0,
                shape: 0,
            })
            .collect();

        text_items.extend(scene_labels(scene).into_iter().map(|(item, _)| item));

        text_items.extend(hud_text(&hud));

        Self {
            background_quads,
            background_tris,
            trap_circles,
            atom_circles,
            ccd_emitters,
            selection_circles,
            foreground_quads,
            foreground_tris,
            text_items,
            projection,
            viewport_width,
            viewport_height,
        }
    }
}

impl RenderData {
    /// Only the scene's HUD (clock, progress bar, markers, minimap), laid out
    /// inside `hud_area` as [`extract_with_hud_area`](Self::extract_with_hud_area)
    /// does. For drawing the HUD over a view of the scene made some other way,
    /// such as the 3D view, with [`SceneRenderer::render_over`].
    pub fn hud_only(
        scene: &Scene,
        viewport_width: f32,
        viewport_height: f32,
        hud_area: (glam::Vec2, glam::Vec2),
    ) -> Self {
        let hud = scene.hud_overlays_in(viewport_width, viewport_height, hud_area);
        let (mut foreground_quads, mut foreground_tris) = (Vec::new(), Vec::new());
        for shape in &hud {
            extract_shape(shape, &mut foreground_quads, &mut foreground_tris);
        }
        Self {
            background_quads: Vec::new(),
            background_tris: Vec::new(),
            trap_circles: Vec::new(),
            atom_circles: Vec::new(),
            ccd_emitters: Vec::new(),
            selection_circles: Vec::new(),
            foreground_quads,
            foreground_tris,
            text_items: hud_text(&hud).collect(),
            projection: scene.camera().projection(viewport_width, viewport_height),
            viewport_width,
            viewport_height,
        }
    }
}

/// An AOD's spots as the traps they draw as: dynamic tweezers styled by the
/// AOD, so every renderer (2D, 3D, SVG) shows spots exactly like tweezers.
pub(crate) fn aod_spot_traps(aod: &atomdance_scene::Aod) -> impl Iterator<Item = Trap> + '_ {
    aod.spot_positions().into_iter().map(|pos| Trap::new(pos, TrapKind::Dynamic).with_style(aod.style.clone()))
}

/// The faint lines along an AOD's tones, spanning `lo..hi`, in its resolved
/// spot colour, at least `min_width` wide.
pub(crate) fn tone_lines(scene: &Scene, aod: &atomdance_scene::Aod, lo: Vec2, hi: Vec2, min_width: f32) -> Vec<Shape> {
    let spot = scene.resolve_trap_style(&Trap::new(aod.anchor, TrapKind::Dynamic).with_style(aod.style.clone()));
    let color = spot.color.with_alpha(spot.color.a * 0.25);
    aod.tone_line_shapes(lo, hi, color, (spot.radius * 0.15).max(min_width))
}

/// World-space box the view covers: the projection's clip-space corners
/// unprojected at mid depth. Exact for an orthographic camera, where depth
/// does not move x or y; only approximate under perspective. Tone lines use it
/// rather than `visible_world_rect`, which has no answer once the horizon is
/// in view.
fn view_bounds(projection: glam::Mat4) -> (Vec2, Vec2) {
    let inv = projection.inverse();
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(x, y)| inv.project_point3(glam::Vec3::new(x, y, 0.5)).truncate());
    let lo = corners.iter().copied().fold(Vec2::splat(f32::INFINITY), Vec2::min);
    let hi = corners.iter().copied().fold(Vec2::splat(f32::NEG_INFINITY), Vec2::max);
    (lo, hi)
}

/// The scene's visible shapes, then its transient overlays (move paths, gate
/// outlines and illumination), in draw order.
pub(crate) fn drawn_shapes(scene: &Scene) -> impl Iterator<Item = &Shape> {
    scene.shapes().map(|(_, s)| s).chain(scene.overlays()).filter(|s| s.visible)
}

/// The colour to clear a render target with, from a scene colour.
///
/// ```
/// use atomdance_scene::Color;
/// let c = atomdance_render::clear_color(Color::rgb(1.0, 0.5, 0.0));
/// assert_eq!((c.r, c.g, c.b, c.a), (1.0, 0.5, 0.0, 1.0));
/// ```
pub fn clear_color(c: Color) -> wgpu::Color {
    wgpu::Color { r: c.r.into(), g: c.g.into(), b: c.b.into(), a: c.a.into() }
}

/// The text of the HUD's shapes.
fn hud_text(hud: &[Shape]) -> impl Iterator<Item = TextItem> + '_ {
    hud.iter().filter_map(|shape| match shape.kind {
        ShapeKind::Text { position, ref text, anchor, rotation, scale, ref font, weight } => Some(TextItem {
            text: text.clone(),
            font: font.clone(),
            weight,
            x: position.x,
            y: position.y,
            color: shape.style.fill.unwrap_or(Color::WHITE).to_array(),
            scale,
            rotation,
            anchor,
        }),
        _ => None,
    })
}

/// The scene's world-space text: visible text shapes, gate labels (the gate
/// name over each fired group), and the labels of visible atoms and traps,
/// each with the height (`z`) it sits at. Colours fold in the shape opacity.
/// The HUD's text is not included.
///
/// The 2D and 3D renderers draw these; an embedder painting the scene's text
/// itself can use them to place the text the same way.
///
/// ```
/// use atomdance_scene::{Anchor, Atom, AtomStyle, EntityLabel, Scene};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let style = AtomStyle { label: Some(EntityLabel::new("q0")), ..AtomStyle::default() };
/// scene.add_atom(Atom::new(Vec3::ZERO).with_style(style));
///
/// let labels = atomdance_render::scene_labels(&scene);
/// let (item, z) = &labels[0];
/// assert_eq!(item.text, "q0");
/// assert_eq!(item.anchor, Anchor::Center); // centred on the atom by default
/// assert_eq!(*z, 0.0);
/// ```
pub fn scene_labels(scene: &Scene) -> Vec<(TextItem, f32)> {
    let mut out = Vec::new();
    let text_shapes = scene.shapes().map(|(_, s)| s).chain(scene.gate_overlays());
    for shape in text_shapes.filter(|s| s.visible) {
        if let ShapeKind::Text { position, ref text, anchor, rotation, scale, ref font, weight } = shape.kind {
            let c = shape.style.fill.unwrap_or(Color::WHITE);
            let item = TextItem {
                text: text.clone(),
                font: font.clone(),
                weight,
                x: position.x,
                y: position.y,
                color: c.with_alpha(c.a * shape.style.opacity).to_array(),
                scale,
                rotation,
                anchor,
            };
            out.push((item, position.z));
        }
    }
    // Labels are not theme-driven, so read the override directly — no
    // theme resolution needed.
    let atom_labels = scene.atoms().filter(|(_, a)| a.visible).filter_map(|(_, a)| Some((a.style.label.as_ref()?, a.position)));
    let trap_labels = scene.traps().filter(|(_, t)| t.visible).filter_map(|(_, t)| Some((t.style.label.as_ref()?, t.position)));
    for (label, position) in atom_labels.chain(trap_labels) {
        let item = TextItem {
            text: label.text.clone(),
            x: position.x + label.offset[0],
            y: position.y + label.offset[1],
            color: label.color.to_array(),
            scale: label.scale,
            rotation: 0.0,
            anchor: label.anchor,
            font: None,
            weight: atomdance_scene::DEFAULT_FONT_WEIGHT,
        };
        out.push((item, position.z));
    }
    out
}

pub(crate) fn trap_to_circle(trap: &Trap, style: &ResolvedTrapStyle) -> CircleInstance {
    // Fold the colour's own alpha in alongside opacity and intensity, so a
    // translucent trap colour renders translucent (matching shapes and atoms).
    let alpha = style.opacity * trap.intensity * style.color.a;
    let has_glow = style.glow > 0.0;

    let fill_color = if has_glow {
        style.color.with_alpha(alpha).to_array()
    } else if style.stroke_width > 0.0 {
        // Ring mode: interior fill depends on trap kind.
        match trap.kind {
            TrapKind::Static => Color::TRANSPARENT.to_array(),
            TrapKind::Dynamic => style.color.with_alpha(alpha * 0.3).to_array(),
        }
    } else {
        // Filled disc mode (tight/CCD themes). `alpha` already folds in the
        // colour's own alpha.
        style.color.with_alpha(alpha).to_array()
    };

    let (stroke_color, stroke_width) = if has_glow {
        // stroke_width repurposed for core-brightness shift in glow mode.
        ([0.0; 4], style.glow_core)
    } else {
        (
            style.color.with_alpha(alpha).to_array(),
            style.stroke_width,
        )
    };

    CircleInstance {
        center: [trap.position.x, trap.position.y],
        radius: style.radius,
        fill_color,
        stroke_color,
        stroke_width,
        glow_intensity: style.glow,
        glow_radius_scale: style.glow_radius,
        emission: 1.0,
        shape: style.shape as u32,
    }
}

pub(crate) fn atom_to_circle(atom: &Atom, style: &ResolvedAtomStyle) -> CircleInstance {
    let alpha = style.opacity;
    let has_glow = style.glow > 0.0;

    let mut ci = CircleInstance {
        center: [atom.position.x, atom.position.y],
        radius: style.radius,
        // Honour the fill colour's own alpha (times opacity); the border keeps
        // its own alpha below.
        fill_color: style.color.with_alpha(style.color.a * alpha).to_array(),
        stroke_color: [0.0; 4],
        stroke_width: 0.0,
        glow_intensity: style.glow,
        glow_radius_scale: style.glow_radius,
        emission: style.emission,
        shape: style.shape as u32,
    };

    if has_glow {
        // stroke_width repurposed for core-brightness shift in glow mode.
        ci.stroke_width = style.glow_core;
    } else if let Some(border) = &style.border {
        ci.stroke_color = border.color.with_alpha(border.color.a * alpha).to_array();
        ci.stroke_width = border.width / style.radius;
    }
    ci
}

/// Check if point (px,py) is strictly inside triangle (ax,ay)-(bx,by)-(cx,cy).
/// Uses epsilon to exclude points on the boundary.
fn point_in_triangle_strict(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> bool {
    let eps = 1e-4;
    let d1 = (px - bx) * (ay - by) - (ax - bx) * (py - by);
    let d2 = (px - cx) * (by - cy) - (bx - cx) * (py - cy);
    let d3 = (px - ax) * (cy - ay) - (cx - ax) * (py - ay);
    // Point is strictly inside if all three have the same sign (not zero).
    (d1 > eps && d2 > eps && d3 > eps) || (d1 < -eps && d2 < -eps && d3 < -eps)
}

/// Check if a simple polygon is convex (all cross products have the same sign).
fn is_polygon_convex(vertices: &[glam::Vec3]) -> bool {
    let n = vertices.len();
    if n < 3 {
        return true;
    }
    let mut sign = 0i32;
    for i in 0..n {
        let a = vertices[i];
        let b = vertices[(i + 1) % n];
        let c = vertices[(i + 2) % n];
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross > 1e-6 {
            if sign < 0 { return false; }
            sign = 1;
        } else if cross < -1e-6 {
            if sign > 0 { return false; }
            sign = -1;
        }
    }
    true
}

/// Triangulate a simple polygon.
///
/// Uses fan triangulation for convex polygons (fast, always correct).
/// Falls back to ear clipping for concave polygons.
fn triangulate_polygon(vertices: &[glam::Vec3]) -> Vec<(usize, usize, usize)> {
    let n = vertices.len();
    if n < 3 {
        return vec![];
    }

    // Fast path: convex polygon → fan triangulation.
    if is_polygon_convex(vertices) {
        return (1..n - 1).map(|i| (0, i, i + 1)).collect();
    }

    // Slow path: concave polygon → ear clipping.
    let mut indices: Vec<usize> = (0..n).collect();
    let mut triangles = Vec::with_capacity(n - 2);

    // Determine winding (signed area > 0 = CCW).
    let mut area = 0.0f32;
    for i in 0..n {
        let j = (i + 1) % n;
        area += vertices[i].x * vertices[j].y - vertices[j].x * vertices[i].y;
    }
    let ccw = area > 0.0;

    let mut safety = n * n; // prevent infinite loop
    while indices.len() > 2 && safety > 0 {
        safety -= 1;
        let m = indices.len();
        let mut found_ear = false;

        for i in 0..m {
            let pi = (i + m - 1) % m;
            let ni = (i + 1) % m;
            let (prev, curr, next) = (indices[pi], indices[i], indices[ni]);

            let (ax, ay) = (vertices[prev].x, vertices[prev].y);
            let (bx, by) = (vertices[curr].x, vertices[curr].y);
            let (cx, cy) = (vertices[next].x, vertices[next].y);

            // Check if curr is a convex vertex (ear candidate).
            let cross = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
            let is_convex = if ccw { cross > 1e-6 } else { cross < -1e-6 };
            if !is_convex {
                continue;
            }

            // Check no other vertex is strictly inside this triangle.
            let mut ear_ok = true;
            for j in 0..m {
                if j == pi || j == i || j == ni {
                    continue;
                }
                let (px, py) = (vertices[indices[j]].x, vertices[indices[j]].y);
                if point_in_triangle_strict(px, py, ax, ay, bx, by, cx, cy) {
                    ear_ok = false;
                    break;
                }
            }

            if ear_ok {
                triangles.push((prev, curr, next));
                indices.remove(i);
                found_ear = true;
                break;
            }
        }

        if !found_ear {
            // Last resort: clip the first convex vertex regardless of containment.
            // This prevents infinite loops for near-degenerate polygons.
            for i in 0..m {
                let pi = (i + m - 1) % m;
                let ni = (i + 1) % m;
                let (prev, curr, next) = (indices[pi], indices[i], indices[ni]);
                let (ax, ay) = (vertices[prev].x, vertices[prev].y);
                let (bx, by) = (vertices[curr].x, vertices[curr].y);
                let (cx, cy) = (vertices[next].x, vertices[next].y);
                let cross = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
                let is_convex = if ccw { cross > -1e-6 } else { cross < 1e-6 };
                if is_convex {
                    triangles.push((prev, curr, next));
                    indices.remove(i);
                    break;
                }
            }
        }
    }

    triangles
}

pub(crate) fn extract_shape(shape: &Shape, quads: &mut Vec<QuadInstance>, tris: &mut Vec<TriVertex>) {
    match &shape.kind {
        ShapeKind::Rect { min, max, corner_radius }
            if *corner_radius > 0.0 || shape.style.stroke.is_some_and(|s| s.dash.is_some()) =>
        {
            let ring = rounded_rect_outline(min.truncate(), max.truncate(), *corner_radius);
            if let Some(fill) = shape.style.fill {
                let color = fill.with_alpha(fill.a * shape.style.opacity).to_array();
                // Convex, so a fan from the centre fills it.
                let c = (min.truncate() + max.truncate()) * 0.5;
                for (i, a) in ring.iter().enumerate() {
                    let b = ring[(i + 1) % ring.len()];
                    tris.push(TriVertex { pos: [c.x, c.y], color });
                    tris.push(TriVertex { pos: [a.x, a.y], color });
                    tris.push(TriVertex { pos: [b.x, b.y], color });
                }
            }
            if let Some(stroke) = &shape.style.stroke {
                let color = stroke.color.with_alpha(stroke.color.a * shape.style.opacity).to_array();
                let dash = stroke.dash.map(|d| (d.dash, d.gap));
                // Centre the line half a width out, so it sits outside the
                // outline like the solid square stroke below.
                let (lo, hi) = (min.truncate().min(max.truncate()), min.truncate().max(max.truncate()));
                let h = Vec2::splat(stroke.width * 0.5);
                let r = corner_radius.clamp(0.0, 0.5 * (hi - lo).min_element());
                let r = if r > 0.0 { r + h.x } else { 0.0 };
                stroke_polyline(tris, &rounded_rect_outline(lo - h, hi + h, r), true, stroke.width, dash, color);
            }
        }
        ShapeKind::Rect { min, max, .. } => {
            if let Some(fill) = shape.style.fill {
                quads.push(QuadInstance {
                    min_pos: [min.x, min.y],
                    max_pos: [max.x, max.y],
                    color: fill.with_alpha(fill.a * shape.style.opacity).to_array(),
                });
            }
            if let Some(stroke) = &shape.style.stroke {
                let c = stroke.color.with_alpha(stroke.color.a * shape.style.opacity).to_array();
                let w = stroke.width;
                quads.push(QuadInstance { min_pos: [min.x, min.y - w], max_pos: [max.x, min.y], color: c });
                quads.push(QuadInstance { min_pos: [min.x, max.y], max_pos: [max.x, max.y + w], color: c });
                quads.push(QuadInstance { min_pos: [min.x - w, min.y - w], max_pos: [min.x, max.y + w], color: c });
                quads.push(QuadInstance { min_pos: [max.x, min.y - w], max_pos: [max.x + w, max.y + w], color: c });
            }
        }
        ShapeKind::Polygon { vertices } => {
            // Fill: triangulate polygon (fan for convex, ear-clip for concave).
            if let Some(fill) = shape.style.fill {
                let color = fill.with_alpha(fill.a * shape.style.opacity).to_array();
                if vertices.len() >= 3 {
                    let tri_indices = triangulate_polygon(vertices);
                    for (i0, i1, i2) in tri_indices {
                        tris.push(TriVertex { pos: [vertices[i0].x, vertices[i0].y], color });
                        tris.push(TriVertex { pos: [vertices[i1].x, vertices[i1].y], color });
                        tris.push(TriVertex { pos: [vertices[i2].x, vertices[i2].y], color });
                    }
                }
            }
            // Stroke: outer ring with miter joins.
            // The ring extends from the polygon boundary (inner) outward by
            // stroke_width. This avoids overlap with the fill and produces
            // proper joints at corners.
            if let Some(stroke) = shape.style.stroke.filter(|s| s.dash.is_some()) {
                let color = stroke.color.with_alpha(stroke.color.a * shape.style.opacity).to_array();
                let mut ring: Vec<Vec2> = vertices.iter().map(|v| v.truncate()).collect();
                // Half a width out, like the solid stroke; the offset wants CCW.
                if ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| a.perp_dot(*b)).sum::<f32>() < 0.0 {
                    ring.reverse();
                }
                let ring = atomdance_scene::expand_polygon(&ring, stroke.width * 0.5);
                stroke_polyline(tris, &ring, true, stroke.width, stroke.dash.map(|d| (d.dash, d.gap)), color);
            } else if let Some(stroke) = &shape.style.stroke {
                let c = stroke.color.with_alpha(stroke.color.a * shape.style.opacity).to_array();
                let sw = stroke.width;
                let max_offset = sw * 3.0;
                let n = vertices.len();
                if n >= 3 {
                    // Compute outer vertices using miter/bisector expansion.
                    struct OuterPt { x: f32, y: f32 }
                    let mut outer: Vec<Vec<OuterPt>> = Vec::with_capacity(n);

                    for i in 0..n {
                        let prev = vertices[(i + n - 1) % n];
                        let curr = vertices[i];
                        let next = vertices[(i + 1) % n];

                        let e1x = curr.x - prev.x;
                        let e1y = curr.y - prev.y;
                        let l1 = (e1x * e1x + e1y * e1y).sqrt().max(1e-6);
                        let e1x = e1x / l1; let e1y = e1y / l1;

                        let e2x = next.x - curr.x;
                        let e2y = next.y - curr.y;
                        let l2 = (e2x * e2x + e2y * e2y).sqrt().max(1e-6);
                        let e2x = e2x / l2; let e2y = e2y / l2;

                        // Outward normals (CCW polygon).
                        let n1x = e1y; let n1y = -e1x;
                        let n2x = e2y; let n2y = -e2x;

                        let cross_val = (curr.x - prev.x) * (next.y - curr.y)
                                      - (curr.y - prev.y) * (next.x - curr.x);

                        if cross_val > 0.0 {
                            // Convex vertex: single miter point.
                            let bx = n1x + n2x; let by = n1y + n2y;
                            let bl = (bx * bx + by * by).sqrt().max(1e-6);
                            let bx = bx / bl; let by = by / bl;
                            let cos_half = (bx * n1x + by * n1y).max(0.01);
                            let offset = (sw / cos_half).min(max_offset);
                            outer.push(vec![OuterPt {
                                x: curr.x + bx * offset,
                                y: curr.y + by * offset,
                            }]);
                        } else {
                            // Reflex vertex: single corner point at offset intersection.
                            outer.push(vec![OuterPt {
                                x: curr.x + n1x * sw + n2x * sw,
                                y: curr.y + n1y * sw + n2y * sw,
                            }]);
                        }
                    }

                    // Triangulate ring: for each polygon edge i→i+1, connect
                    // the last outer point of vertex i to the first outer point
                    // of vertex i+1, forming quads with the inner edge.
                    // Also triangulate any extra outer points at reflex vertices.
                    for i in 0..n {
                        let j = (i + 1) % n;
                        let ix = vertices[i].x; let iy = vertices[i].y;
                        let jx = vertices[j].x; let jy = vertices[j].y;

                        // Extra triangles for multi-point outer vertices.
                        let pts_i = &outer[i];
                        for k in 1..pts_i.len() {
                            tris.push(TriVertex { pos: [ix, iy], color: c });
                            tris.push(TriVertex { pos: [pts_i[k - 1].x, pts_i[k - 1].y], color: c });
                            tris.push(TriVertex { pos: [pts_i[k].x, pts_i[k].y], color: c });
                        }

                        // Quad from last outer[i] → first outer[j], connecting inner edge.
                        // Each outer[i] is pushed with >= 1 point in the loop above.
                        let oi = pts_i.last().expect("outer vertex has at least one point");
                        let oj = &outer[j][0];
                        // Two triangles for the quad.
                        tris.push(TriVertex { pos: [ix, iy], color: c });
                        tris.push(TriVertex { pos: [oi.x, oi.y], color: c });
                        tris.push(TriVertex { pos: [oj.x, oj.y], color: c });
                        tris.push(TriVertex { pos: [ix, iy], color: c });
                        tris.push(TriVertex { pos: [oj.x, oj.y], color: c });
                        tris.push(TriVertex { pos: [jx, jy], color: c });
                    }
                }
            }
        }
        ShapeKind::Line { points, closed } => {
            if let Some(stroke) = &shape.style.stroke {
                let color = stroke.color.with_alpha(stroke.color.a * shape.style.opacity).to_array();
                let pts: Vec<Vec2> = points.iter().map(|p| Vec2::new(p.x, p.y)).collect();
                let dash = stroke.dash.map(|d| (d.dash, d.gap));
                stroke_polyline(tris, &pts, *closed, stroke.width, dash, color);
            }
        }
        ShapeKind::Circle { center, radius } => {
            // Approximated by a triangle fan (fill) and a closed stroked ring.
            const SEG: usize = 32;
            let ring: Vec<Vec2> = (0..SEG)
                .map(|i| {
                    let a = i as f32 / SEG as f32 * std::f32::consts::TAU;
                    Vec2::new(center.x + radius * a.cos(), center.y + radius * a.sin())
                })
                .collect();
            if let Some(fill) = shape.style.fill {
                let color = fill.with_alpha(fill.a * shape.style.opacity).to_array();
                let c = [center.x, center.y];
                for i in 0..SEG {
                    let j = (i + 1) % SEG;
                    tris.push(TriVertex { pos: c, color });
                    tris.push(TriVertex { pos: [ring[i].x, ring[i].y], color });
                    tris.push(TriVertex { pos: [ring[j].x, ring[j].y], color });
                }
            }
            if let Some(stroke) = &shape.style.stroke {
                let color = stroke.color.with_alpha(stroke.color.a * shape.style.opacity).to_array();
                let dash = stroke.dash.map(|d| (d.dash, d.gap));
                stroke_polyline(tris, &ring, true, stroke.width, dash, color);
            }
        }
        ShapeKind::Arrow { from, to } => {
            if let Some(stroke) = &shape.style.stroke {
                let color = stroke.color.with_alpha(stroke.color.a * shape.style.opacity).to_array();
                let (a, b) = (Vec2::new(from.x, from.y), Vec2::new(to.x, to.y));
                let span = b - a;
                let len = span.length();
                if len >= 1e-6 {
                    let dir = span / len;
                    let perp = Vec2::new(-dir.y, dir.x);
                    // Head scales with stroke width but never eats more than half
                    // the arrow, so short arrows still read as arrows.
                    let head_len = (stroke.width * 6.0).min(len * 0.5);
                    let half_w = head_len * 0.5;
                    let base = b - dir * head_len;
                    // Shaft stops at the head base so the round cap doesn't poke
                    // through the tip.
                    let dash = stroke.dash.map(|d| (d.dash, d.gap));
                    stroke_polyline(tris, &[a, base], false, stroke.width, dash, color);
                    for p in [b, base + perp * half_w, base - perp * half_w] {
                        tris.push(TriVertex { pos: [p.x, p.y], color });
                    }
                }
            }
        }
        // Text is drawn separately (glyph atlas / egui painter).
        _ => {}
    }
}

// Outline of a rectangle with rounded corners, counter-clockwise. The radius
// is capped at half the shorter side; 0 gives the four corners.
fn rounded_rect_outline(min: Vec2, max: Vec2, radius: f32) -> Vec<Vec2> {
    const ARC: usize = 8;
    let (lo, hi) = (min.min(max), min.max(max));
    let r = radius.clamp(0.0, 0.5 * (hi - lo).min_element());
    if r <= 0.0 {
        return vec![lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
    }
    let centres = [
        Vec2::new(hi.x - r, lo.y + r),
        Vec2::new(hi.x - r, hi.y - r),
        Vec2::new(lo.x + r, hi.y - r),
        Vec2::new(lo.x + r, lo.y + r),
    ];
    let mut out = Vec::with_capacity(4 * (ARC + 1));
    for (k, c) in centres.iter().enumerate() {
        let a0 = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::FRAC_PI_2;
        for i in 0..=ARC {
            let a = a0 + std::f32::consts::FRAC_PI_2 * i as f32 / ARC as f32;
            out.push(*c + r * Vec2::new(a.cos(), a.sin()));
        }
    }
    out
}

// Emit a stroked polyline. Dash phase accumulates by arc length across
// segments, keeping dashes continuous around corners and closed loops. Each
// dash (or the whole undashed line) is one mitred strip with round caps only at
// its ends, so a translucent stroke never overlaps itself: separate per-segment
// quads with round joins would double-blend into dots along curves.
fn stroke_polyline(
    tris: &mut Vec<TriVertex>,
    points: &[Vec2],
    closed: bool,
    width: f32,
    dash: Option<(f32, f32)>,
    color: [f32; 4],
) {
    if points.len() < 2 {
        return;
    }
    let half = width * 0.5;
    let n = points.len();
    let segs = if closed { n } else { n - 1 };
    let Some((on, off)) = dash else {
        stroke_run(tris, points, closed, half, color);
        return;
    };

    // Chain dash intervals into runs: an interval starting where the previous
    // one ended (across a vertex, or after a rounding sliver) continues it.
    let joins = |p: Vec2, q: Vec2| (p - q).length() < 1e-4;
    let mut runs: Vec<Vec<Vec2>> = Vec::new();
    let mut phase = 0.0;
    for i in 0..segs {
        let a = points[i];
        let b = points[(i + 1) % n];
        let seglen = (b - a).length();
        if seglen < 1e-6 {
            continue;
        }
        let dir = (b - a) / seglen;
        let (intervals, next) = dash_intervals(seglen, phase, on, off);
        for (s, e) in intervals {
            let (ps, pe) = (a + dir * s, a + dir * e);
            match runs.last_mut() {
                Some(run) if run.last().is_some_and(|&q| joins(q, ps)) => run.push(pe),
                _ => runs.push(vec![ps, pe]),
            }
        }
        phase = next;
    }
    // On a closed loop, a last dash that reaches the first is the same dash.
    if closed && runs.len() > 1 && joins(runs[runs.len() - 1][runs[runs.len() - 1].len() - 1], runs[0][0]) {
        let first = runs.remove(0);
        if let Some(last) = runs.last_mut() {
            last.extend_from_slice(&first[1..]);
        }
    }
    for run in &runs {
        stroke_run(tris, run, false, half, color);
    }
}

// One continuous stroke through `points`, `half` wide on each side: a strip
// with mitred joins, plus round caps at both ends unless it is a closed loop.
fn stroke_run(tris: &mut Vec<TriVertex>, points: &[Vec2], closed: bool, half: f32, color: [f32; 4]) {
    let mut pts: Vec<Vec2> = Vec::with_capacity(points.len());
    for &p in points {
        if pts.last().is_none_or(|q: &Vec2| (p - *q).length() > 1e-6) {
            pts.push(p);
        }
    }
    if closed && pts.len() > 2 && (pts[0] - pts[pts.len() - 1]).length() <= 1e-6 {
        pts.pop();
    }
    let n = pts.len();
    if n < 2 {
        return;
    }
    let closed = closed && n > 2;
    let normal = |a: Vec2, b: Vec2| {
        let d = (b - a).normalize();
        Vec2::new(-d.y, d.x)
    };
    // Offset of each vertex: the segment normal at open ends, the mitre between
    // the two adjacent normals elsewhere (capped so hairpins stay bounded).
    let offset = |i: usize| -> Vec2 {
        let prev = if i > 0 { Some(i - 1) } else if closed { Some(n - 1) } else { None };
        let next = if i + 1 < n { Some(i + 1) } else if closed { Some(0) } else { None };
        match (prev, next) {
            (Some(p), Some(q)) => {
                let (n0, n1) = (normal(pts[p], pts[i]), normal(pts[i], pts[q]));
                let m = (n0 + n1).normalize_or(n0);
                let cos = m.dot(n0).max(0.25);
                m * (half / cos)
            }
            (None, Some(q)) => normal(pts[i], pts[q]) * half,
            (Some(p), None) => normal(pts[p], pts[i]) * half,
            (None, None) => Vec2::ZERO,
        }
    };
    let offs: Vec<Vec2> = (0..n).map(offset).collect();
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let j = (i + 1) % n;
        let (p0, p1, p2, p3) = (pts[i] + offs[i], pts[i] - offs[i], pts[j] - offs[j], pts[j] + offs[j]);
        for p in [p0, p1, p2, p0, p2, p3] {
            tris.push(TriVertex { pos: [p.x, p.y], color });
        }
    }
    if closed {
        return;
    }
    // Half-disc caps facing outward, so they do not overlap the strip.
    const CAP_SEGS: usize = 6;
    for (c, nrm) in [(pts[0], normal(pts[0], pts[1])), (pts[n - 1], -normal(pts[n - 2], pts[n - 1]))] {
        let base = nrm.y.atan2(nrm.x);
        for k in 0..CAP_SEGS {
            let a0 = base + std::f32::consts::PI * k as f32 / CAP_SEGS as f32;
            let a1 = base + std::f32::consts::PI * (k + 1) as f32 / CAP_SEGS as f32;
            tris.push(TriVertex { pos: [c.x, c.y], color });
            tris.push(TriVertex { pos: [c.x + half * a0.cos(), c.y + half * a0.sin()], color });
            tris.push(TriVertex { pos: [c.x + half * a1.cos(), c.y + half * a1.sin()], color });
        }
    }
}

// One straight segment `a`→`b`, `half` wide on each side, as two triangles;
// nothing for a degenerate segment.
fn segment_quad(tris: &mut Vec<TriVertex>, a: Vec2, b: Vec2, half: f32, color: [f32; 4]) {
    let d = b - a;
    let len = d.length();
    if len < 1e-6 {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / len * half;
    let (p0, p1, p2, p3) = (a + n, a - n, b - n, b + n);
    for p in [p0, p1, p2, p0, p2, p3] {
        tris.push(TriVertex { pos: [p.x, p.y], color });
    }
}

// On-dash sub-intervals `[start, end]` within a segment of length `seglen`,
// given the dash `phase` (distance already consumed in the dash cycle) and the
// `dash`/`gap` lengths; also returns the phase to carry to the next segment.
fn dash_intervals(seglen: f32, phase: f32, dash: f32, gap: f32) -> (Vec<(f32, f32)>, f32) {
    let period = (dash + gap).max(1e-4);
    let mut out = Vec::new();
    let mut pos = 0.0;
    while pos < seglen - 1e-6 {
        let cyc = (phase + pos).rem_euclid(period);
        let step = if cyc < dash {
            let s = (dash - cyc).min(seglen - pos).max(1e-6);
            out.push((pos, pos + s));
            s
        } else {
            (period - cyc).min(seglen - pos).max(1e-6)
        };
        pos += step;
    }
    (out, (phase + seglen).rem_euclid(period))
}

/// Camera-mode state: the imager (with its PSF cache) and the latest exposure
/// as a texture, drawn as a world-space quad by [`SceneRenderer::paint`].
struct CcdLayer {
    imager: CcdImager,
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    rect_buffer: wgpu::Buffer,
    image: Option<CcdImage>,
    texture_format: wgpu::TextureFormat,
    /// Whether the frame being drawn is a camera frame.
    active: bool,
    show_traps: bool,
}

struct CcdImage {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
}

/// World rectangle of the camera image, and the height of its plane.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct CcdRectUniform {
    bounds: [f32; 4], // min.x, min.y, max.x, max.y
    z: [f32; 4],
}

impl CcdLayer {
    fn new(
        device: &wgpu::Device,
        viewport_bgl: &wgpu::BindGroupLayout,
        target_format: wgpu::TextureFormat,
        sample_count: u32,
        params: &atomdance_scene::CcdParams,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atomdance_ccd_image"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ccd_image.wgsl").into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atomdance_ccd_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("atomdance_ccd_pl_layout"),
            bind_group_layouts: &[Some(viewport_bgl), Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("atomdance_ccd_pl"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState { count: sample_count, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        // Sensor pixels stay crisp squares, as in an image viewer.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atomdance_ccd_sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let rect_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("atomdance_ccd_rect"),
            size: mem::size_of::<CcdRectUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // The display bytes are meant as final pixel values. On an sRGB target
        // an sRGB texture decodes them and the target re-encodes them, so they
        // land unchanged — counts map linearly to bytes, like `imshow`.
        let texture_format = if target_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        Self {
            imager: CcdImager::new(params),
            pipeline,
            bgl,
            sampler,
            rect_buffer,
            image: None,
            texture_format,
            active: false,
            show_traps: false,
        }
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &atomdance_scene::ccd::CcdFrame,
        rgba: Vec<u8>,
        plane_z: f32,
    ) {
        let (width, height) = (frame.window.width, frame.window.height);
        let reuse = self.image.as_ref().is_some_and(|i| i.width == width && i.height == height);
        if !reuse {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("atomdance_ccd_image"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.texture_format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("atomdance_ccd_bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: self.rect_buffer.as_entire_binding() },
                ],
            });
            self.image = Some(CcdImage { texture, bind_group, width, height });
        }
        let Some(image) = &self.image else { return };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &image.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let max = frame.origin + Vec2::new(width as f32, height as f32) * frame.pixel_size;
        queue.write_buffer(
            &self.rect_buffer,
            0,
            bytemuck::bytes_of(&CcdRectUniform {
                bounds: [frame.origin.x, frame.origin.y, max.x, max.y],
                z: [plane_z, 0.0, 0.0, 0.0],
            }),
        );
    }
}

/// Axis-aligned world rectangle that the view sees on the plane `z = plane_z`,
/// or `None` when the plane is not in front of the camera.
fn visible_world_rect(projection: Mat4, plane_z: f32) -> Option<(Vec2, Vec2)> {
    let inv = projection.inverse();
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let near = inv.project_point3(glam::Vec3::new(x, y, 0.0));
        let far = inv.project_point3(glam::Vec3::new(x, y, 1.0));
        let dz = far.z - near.z;
        if dz.abs() < 1e-9 {
            return None;
        }
        let t = (plane_z - near.z) / dz;
        // Plane behind the camera (or NaN from a degenerate projection).
        if t.is_nan() || t < 0.0 {
            return None;
        }
        let hit = (near + (far - near) * t).truncate();
        min = min.min(hit);
        max = max.max(hit);
    }
    (min.is_finite() && max.is_finite()).then_some((min, max))
}

// SceneRenderer

/// A geometry shader's source with `SRGB_TARGET` set for `target_format`.
// shortcut: a text swap rather than a pipeline override, because naga rejects
// overrides in circle.wgsl; switch once naga validates it.
pub(crate) fn shader_source(src: &str, target_format: wgpu::TextureFormat) -> String {
    let flag = if target_format.is_srgb() { "true" } else { "false" };
    src.replace("const SRGB_TARGET: bool = false;", &format!("const SRGB_TARGET: bool = {flag};"))
}

/// An sRGB clear colour as `format` expects it: decoded to linear for sRGB
/// targets, which encode on write.
pub(crate) fn target_clear(format: wgpu::TextureFormat, c: wgpu::Color) -> wgpu::Color {
    if !format.is_srgb() {
        return c;
    }
    let decode = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    wgpu::Color { r: decode(c.r), g: decode(c.g), b: decode(c.b), a: c.a }
}

/// A vertex buffer that grows to fit what is written to it.
pub(crate) struct GrowBuffer {
    label: &'static str,
    buffer: wgpu::Buffer,
}

impl GrowBuffer {
    pub(crate) fn new(device: &wgpu::Device, label: &'static str, size: usize) -> Self {
        Self { label, buffer: Self::allocate(device, label, size) }
    }

    fn allocate(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Write `parts` back to back from offset 0, growing the buffer first if
    /// they do not fit.
    pub(crate) fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, parts: &[&[u8]]) {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        if self.buffer.size() < len as u64 {
            self.buffer = Self::allocate(device, self.label, len.next_power_of_two());
        }
        let mut offset = 0;
        for part in parts.iter().filter(|p| !p.is_empty()) {
            queue.write_buffer(&self.buffer, offset, part);
            offset += part.len() as u64;
        }
    }

    /// The buffer from byte `offset` on.
    pub(crate) fn slice(&self, offset: u64) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(offset..)
    }
}

/// An alpha-blended pipeline drawing from one vertex buffer, as the circle,
/// quad and triangle passes do.
#[allow(clippy::too_many_arguments)]
fn blended_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    label: &str,
    wgsl: &str,
    buffer: wgpu::VertexBufferLayout<'_>,
    topology: wgpu::PrimitiveTopology,
    multisample: wgpu::MultisampleState,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(shader_source(wgsl, format).into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(buffer)],
        },
        primitive: wgpu::PrimitiveState { topology, ..Default::default() },
        depth_stencil: None,
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The format to configure a window surface with: the first non-sRGB format
/// the surface offers, else its preferred one. Rendering into a non-sRGB
/// target blends colours the same way as the PNG, video and SVG exports, so
/// glows and translucent fills look alike on screen and in files. `None` if
/// the surface offers no format (it is not compatible with the adapter).
///
/// ```no_run
/// # fn demo(surface: &wgpu::Surface, adapter: &wgpu::Adapter) {
/// let caps = surface.get_capabilities(adapter);
/// let format = atomdance_render::pick_surface_format(&caps).expect("surface not supported");
/// # }
/// ```
pub fn pick_surface_format(caps: &wgpu::SurfaceCapabilities) -> Option<wgpu::TextureFormat> {
    caps.formats.iter().copied().find(|f| !f.is_srgb()).or(caps.formats.first().copied())
}

/// Bytes per row of a texture-to-buffer copy, padded as wgpu requires.
fn padded_row(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// A mappable buffer that holds one `width × height` RGBA frame for
/// [`read_rgba`]. Keep it around to read many frames of the same size.
pub fn readback_buffer(device: &wgpu::Device, label: &str, width: u32, height: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: u64::from(padded_row(width)) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    })
}

/// Copy `texture` into `readback` (from [`readback_buffer`]) and return its
/// pixels as tightly packed RGBA8 rows, top row first. Leaves `readback`
/// unmapped so it can be reused.
///
/// `texture` must be a 4-byte-per-pixel format created with
/// `TextureUsages::COPY_SRC`. The call blocks until the GPU is done, so it is
/// for native targets; the browser has to map the buffer asynchronously.
///
/// ```no_run
/// # fn demo(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) {
/// use atomdance_render::{read_rgba, readback_buffer};
///
/// let (w, h) = (640, 480);
/// // One buffer serves every frame of this size.
/// let readback = readback_buffer(device, "frames", w, h);
/// let pixels = read_rgba(device, queue, texture, &readback, w, h);
/// assert_eq!(pixels.len(), (w * h * 4) as usize);
/// # }
/// ```
///
/// # Panics
///
/// If the GPU fails to map the buffer (a lost device).
pub fn read_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    readback: &wgpu::Buffer,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let padded = padded_row(width);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("GPU readback channel closed")
        .expect("GPU readback failed");

    let mapped = slice.get_mapped_range().expect("GPU readback range mapping failed");
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for row in mapped.chunks(padded as usize).take(height as usize) {
        out.extend_from_slice(&row[..(width * 4) as usize]);
    }
    drop(mapped);
    readback.unmap();
    out
}

/// Cached offscreen resources for `render_to_rgba`, reused across frames.
struct OffscreenCache {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    readback: wgpu::Buffer,
}

/// GPU resources for rendering atomdance scenes. Stored in egui-wgpu callback resources.
pub struct SceneRenderer {
    target_format: wgpu::TextureFormat,
    circle_pipeline: wgpu::RenderPipeline,
    quad_pipeline: wgpu::RenderPipeline,
    viewport_buffer: wgpu::Buffer,
    viewport_bind_group: wgpu::BindGroup,
    viewport_bgl: wgpu::BindGroupLayout,
    circle_buffer: GrowBuffer,
    quad_buffer: GrowBuffer,
    tri_pipeline: wgpu::RenderPipeline,
    tri_buffer: GrowBuffer,
    text_renderer: Option<text_pipeline::GlyphonTextRenderer>,
    rotated_text: Option<rotated_text_pipeline::RotatedTextPipeline>,
    offscreen: Option<OffscreenCache>,
    ccd: Option<CcdLayer>,
    frame_counter: u32,
    /// MSAA samples for the geometry pipelines (1 = off). Set at construction;
    /// change it by rebuilding the renderer with [`with_sample_count`](Self::with_sample_count).
    sample_count: u32,
    /// Bitmask of MSAA counts this device supports (see `usable_msaa_mask`);
    /// requested counts are clamped to it. Preserved across runtime rebuilds.
    msaa_mask: u32,
    /// Lazily-sized multisampled colour target, resolved to the frame target.
    msaa_color: Option<(wgpu::Texture, wgpu::TextureView, u32, u32)>,
    // Compositing an off-screen (anti-aliased) render into another pass — used
    // by hosts (e.g. the composer) that can't give the scene its own MSAA pass.
    blit_pipeline: wgpu::RenderPipeline,
    blit_bgl: wgpu::BindGroupLayout,
    blit_sampler: wgpu::Sampler,
    /// Lazily-sized single-sample render-to-texture target + its blit bind group.
    resolved: Option<(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup, u32, u32)>,
}

/// Largest MSAA sample count in `mask` that is ≤ `requested` (floor 1). `mask`
/// is a bitmask of supported counts (distinct power-of-two bits); see
/// [`usable_msaa_mask`](crate::usable_msaa_mask). Creating a pipeline at an
/// unsupported count is a fatal validation error, so this always yields a
/// supported one.
fn clamp_msaa(requested: u32, mask: u32) -> u32 {
    [16u32, 8, 4, 2, 1]
        .into_iter()
        .find(|&n| n <= requested.max(1) && (mask & n) != 0)
        .unwrap_or(1)
}

impl SceneRenderer {
    const INITIAL_CAPACITY: usize = 512;

    /// A renderer drawing into textures of `target_format`, without MSAA.
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        Self::with_sample_count(device, target_format, 1)
    }

    /// Like [`new`](Self::new) but with an MSAA `sample_count` for the geometry
    /// pipelines (circles, quads, polygon triangles) — anti-aliasing filled
    /// shapes, rects, and lines. Clamped to the WebGPU-guaranteed `{1, 4}`; use
    /// [`with_caps`](Self::with_caps) to allow a GPU's higher counts.
    pub fn with_sample_count(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        sample_count: u32,
    ) -> Self {
        Self::with_caps(device, target_format, sample_count, 1 | 4)
    }

    /// Like [`with_sample_count`](Self::with_sample_count) but clamps the
    /// requested count to `msaa_mask` — the bitmask of counts this GPU actually
    /// supports (from [`usable_msaa_mask`](crate::usable_msaa_mask)). The mask is
    /// preserved across runtime rebuilds via [`rebuild_with_sample_count`](Self::rebuild_with_sample_count).
    pub fn with_caps(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        sample_count: u32,
        msaa_mask: u32,
    ) -> Self {
        let msaa_mask = msaa_mask | 1; // 1× is always valid
        let sample_count = clamp_msaa(sample_count, msaa_mask);
        let msaa = wgpu::MultisampleState { count: sample_count, ..Default::default() };
        let viewport_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("atomdance_viewport"),
            contents: bytemuck::bytes_of(&ViewportUniform {
                projection: Mat4::IDENTITY.to_cols_array_2d(),
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let viewport_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atomdance_viewport_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let viewport_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atomdance_viewport_bg"),
            layout: &viewport_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: viewport_buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("atomdance_pl"),
            bind_group_layouts: &[Some(&viewport_bgl)],
            immediate_size: 0,
        });

        let circle_pipeline = blended_pipeline(
            device,
            &pipeline_layout,
            "atomdance_circle",
            include_str!("circle.wgsl"),
            wgpu::VertexBufferLayout {
                array_stride: mem::size_of::<CircleInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    wgpu::VertexAttribute { offset: 0,  shader_location: 0, format: wgpu::VertexFormat::Float32x2 },
                    wgpu::VertexAttribute { offset: 8,  shader_location: 1, format: wgpu::VertexFormat::Float32 },
                    wgpu::VertexAttribute { offset: 12, shader_location: 2, format: wgpu::VertexFormat::Float32x4 },
                    wgpu::VertexAttribute { offset: 28, shader_location: 3, format: wgpu::VertexFormat::Float32x4 },
                    wgpu::VertexAttribute { offset: 44, shader_location: 4, format: wgpu::VertexFormat::Float32 },
                    wgpu::VertexAttribute { offset: 48, shader_location: 5, format: wgpu::VertexFormat::Float32 },
                    wgpu::VertexAttribute { offset: 52, shader_location: 6, format: wgpu::VertexFormat::Float32 },
                    // offset 56 (emission) is CPU-only — not bound here.
                    wgpu::VertexAttribute { offset: 60, shader_location: 7, format: wgpu::VertexFormat::Uint32 },
                ],
            },
            wgpu::PrimitiveTopology::TriangleStrip,
            msaa,
            target_format,
        );
        let quad_pipeline = blended_pipeline(
            device,
            &pipeline_layout,
            "atomdance_quad",
            include_str!("quad.wgsl"),
            wgpu::VertexBufferLayout {
                array_stride: mem::size_of::<QuadInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
            },
            wgpu::PrimitiveTopology::TriangleStrip,
            msaa,
            target_format,
        );
        let tri_pipeline = blended_pipeline(
            device,
            &pipeline_layout,
            "atomdance_triangle",
            include_str!("triangle.wgsl"),
            wgpu::VertexBufferLayout {
                array_stride: mem::size_of::<TriVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4],
            },
            wgpu::PrimitiveTopology::TriangleList,
            msaa,
            target_format,
        );

        let initial = Self::INITIAL_CAPACITY;
        let circle_buffer = GrowBuffer::new(device, "atomdance_circles", initial * mem::size_of::<CircleInstance>());
        let quad_buffer = GrowBuffer::new(device, "atomdance_quads", initial * mem::size_of::<QuadInstance>());
        let tri_buffer = GrowBuffer::new(device, "atomdance_tris", initial * mem::size_of::<TriVertex>());

        // Blit pipeline: composite a resolved scene texture into a host pass
        // (always single-sample — the host's pass is not multisampled).
        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atomdance_blit"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
        });
        let blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atomdance_blit_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("atomdance_blit_pl_layout"),
            bind_group_layouts: &[Some(&blit_bgl)],
            immediate_size: 0,
        });
        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("atomdance_blit_pl"),
            layout: Some(&blit_layout),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let blit_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atomdance_blit_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            target_format,
            circle_pipeline,
            quad_pipeline,
            viewport_buffer,
            viewport_bind_group,
            viewport_bgl,
            circle_buffer,
            quad_buffer,
            tri_pipeline,
            tri_buffer,
            text_renderer: None,
            rotated_text: None,
            offscreen: None,
            ccd: None,
            frame_counter: 0,
            sample_count,
            msaa_mask,
            msaa_color: None,
            blit_pipeline,
            blit_bgl,
            blit_sampler,
            resolved: None,
        }
    }

    /// Rebuild the renderer at a new requested MSAA count, clamped to this GPU's
    /// supported set (preserved from construction). Cheap enough for an
    /// interactive AA toggle; a no-op when the effective count is unchanged.
    pub fn rebuild_with_sample_count(&mut self, device: &wgpu::Device, sample_count: u32) {
        if clamp_msaa(sample_count, self.msaa_mask) != self.sample_count {
            let (fmt, mask) = (self.target_format, self.msaa_mask);
            *self = Self::with_caps(device, fmt, sample_count, mask);
        }
    }

    /// Bitmask of MSAA sample counts this renderer's device supports (distinct
    /// power-of-two bits `1|2|4|8|16`); `mask & n != 0` tests count `n`.
    pub fn supported_msaa_mask(&self) -> u32 {
        self.msaa_mask
    }

    /// The clear value to hand wgpu: an sRGB target takes linear values.
    fn target_clear(&self, c: wgpu::Color) -> wgpu::Color {
        target_clear(self.target_format, c)
    }

    /// Render the scene into an owned single-sample texture (anti-aliased when
    /// `sample_count > 1`), for a host that then composites it with
    /// [`blit`](Self::blit). Geometry only — text is left to the host overlay.
    /// `clear_color` is sRGB, like every scene [`Color`].
    pub fn render_to_internal(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData,
        clear_color: wgpu::Color,
    ) {
        let clear_color = self.target_clear(clear_color);
        let w = (data.viewport_width as u32).max(1);
        let h = (data.viewport_height as u32).max(1);
        self.ensure_resolved(device, w, h);
        self.prepare(device, queue, data);
        let resolved_view = self.resolved.as_ref().expect("ensure_resolved populates it").1.clone();

        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("atomdance_internal") });
        if self.sample_count > 1 {
            self.ensure_msaa_color(device, w, h);
            let msaa_view = &self.msaa_color.as_ref().expect("ensure_msaa_color populates it").1;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("atomdance_internal_msaa"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: msaa_view,
                    depth_slice: None,
                    resolve_target: Some(&resolved_view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear_color), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.paint(&mut pass, data);
        } else {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("atomdance_internal_1x"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &resolved_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear_color), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.paint(&mut pass, data);
        }
        queue.submit([encoder.finish()]);
    }

    /// Composite the texture from the last [`render_to_internal`](Self::render_to_internal)
    /// into `render_pass` (a full-viewport blit). No-op if nothing was rendered.
    pub fn blit(&self, render_pass: &mut wgpu::RenderPass<'_>) {
        if let Some((_, _, bg, _, _)) = &self.resolved {
            render_pass.set_pipeline(&self.blit_pipeline);
            render_pass.set_bind_group(0, bg, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }

    // Single-sample render-to-texture target (sampled by the blit), recreated
    // on resize; its bind group is rebuilt alongside.
    fn ensure_resolved(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if let Some((_, _, _, cw, ch)) = self.resolved
            && cw == width && ch == height {
                return;
            }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atomdance_resolved"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atomdance_blit_bg"),
            layout: &self.blit_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.blit_sampler) },
            ],
        });
        self.resolved = Some((tex, view, bg, width, height));
    }

    /// The current MSAA sample count (1 = off).
    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    // Multisampled colour target matching the frame size, recreated on resize.
    fn ensure_msaa_color(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let (w, h) = (width.max(1), height.max(1));
        if let Some((_, _, cw, ch)) = self.msaa_color
            && cw == w && ch == h {
                return;
            }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atomdance_msaa_color"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: self.sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.msaa_color = Some((tex, view, w, h));
    }

    /// Upload per-frame data to GPU buffers.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &RenderData) {
        queue.write_buffer(
            &self.viewport_buffer,
            0,
            bytemuck::bytes_of(&ViewportUniform {
                projection: data.projection.to_cols_array_2d(),
            }),
        );

        // Layouts: [trap | atom | selection] circles, [background | foreground]
        // quads and triangles; `paint` draws each range from its offset.
        self.circle_buffer.write(
            device,
            queue,
            &[
                bytemuck::cast_slice(&data.trap_circles),
                bytemuck::cast_slice(&data.atom_circles),
                bytemuck::cast_slice(&data.selection_circles),
            ],
        );
        self.quad_buffer.write(
            device,
            queue,
            &[bytemuck::cast_slice(&data.background_quads), bytemuck::cast_slice(&data.foreground_quads)],
        );
        self.tri_buffer.write(
            device,
            queue,
            &[bytemuck::cast_slice(&data.background_tris), bytemuck::cast_slice(&data.foreground_tris)],
        );
    }

    /// Issue draw calls into the given render pass (direct / schematic path).
    pub fn paint(&self, render_pass: &mut wgpu::RenderPass<'_>, data: &RenderData) {
        let bg_count = data.background_quads.len() as u32;
        let bg_tri_count = data.background_tris.len() as u32;
        let fg_count = data.foreground_quads.len() as u32;
        let fg_tri_count = data.foreground_tris.len() as u32;
        let trap_count = data.trap_circles.len() as u32;
        let atom_count = data.atom_circles.len() as u32;
        let sel_count = data.selection_circles.len() as u32;
        let entity_circles = trap_count + atom_count;
        let ccd = self.ccd.as_ref().filter(|c| c.active);

        // Camera image under everything else
        if let Some((c, image)) = ccd.and_then(|c| c.image.as_ref().map(|i| (c, i))) {
            render_pass.set_pipeline(&c.pipeline);
            render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
            render_pass.set_bind_group(1, &image.bind_group, &[]);
            render_pass.draw(0..4, 0..1);
        }

        // Background quads
        if bg_count > 0 {
            render_pass.set_pipeline(&self.quad_pipeline);
            render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.quad_buffer.slice(0));
            render_pass.draw(0..4, 0..bg_count);
        }

        // Background polygon triangles (zone hulls)
        if bg_tri_count > 0 {
            render_pass.set_pipeline(&self.tri_pipeline);
            render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.tri_buffer.slice(0));
            render_pass.draw(0..bg_tri_count, 0..1);
        }

        // Entity circles: [traps | atoms]. A camera frame shows the atoms in
        // its image, and the traps only on request.
        let circles = match ccd {
            Some(c) if c.show_traps => trap_count,
            Some(_) => 0,
            None => entity_circles,
        };
        if circles > 0 {
            render_pass.set_pipeline(&self.circle_pipeline);
            render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.circle_buffer.slice(0));
            render_pass.draw(0..4, 0..circles);
        }

        // Selection rings
        if sel_count > 0 {
            render_pass.set_pipeline(&self.circle_pipeline);
            render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
            let offset = (entity_circles as usize * mem::size_of::<CircleInstance>()) as u64;
            render_pass.set_vertex_buffer(0, self.circle_buffer.slice(offset));
            render_pass.draw(0..4, 0..sel_count);
        }

        // Foreground quads
        if fg_count > 0 {
            render_pass.set_pipeline(&self.quad_pipeline);
            render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
            let offset = (data.background_quads.len() * mem::size_of::<QuadInstance>()) as u64;
            render_pass.set_vertex_buffer(0, self.quad_buffer.slice(offset));
            render_pass.draw(0..4, 0..fg_count);
        }

        // Foreground polygon triangles
        if fg_tri_count > 0 {
            render_pass.set_pipeline(&self.tri_pipeline);
            render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
            let offset = (data.background_tris.len() * mem::size_of::<TriVertex>()) as u64;
            render_pass.set_vertex_buffer(0, self.tri_buffer.slice(offset));
            render_pass.draw(0..fg_tri_count, 0..1);
        }
    }

    /// Render a complete frame to the given texture view (standalone, no egui).
    /// `clear_color` is sRGB, like every scene [`Color`].
    ///
    /// In [`DrawMode::Ccd`](atomdance_scene::DrawMode::Ccd) the atoms are
    /// replaced by a simulated camera exposure of the visible area, drawn
    /// under the remaining overlays; `clear_color` is then ignored in favour
    /// of the camera's black level.
    pub fn render_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData,
        draw_mode: &atomdance_scene::DrawMode,
        target: &wgpu::TextureView,
        clear_color: wgpu::Color,
    ) {
        let clear_color = self.target_clear(clear_color);
        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.prepare(device, queue, data);

        match draw_mode {
            atomdance_scene::DrawMode::Default => {
                if let Some(ccd) = self.ccd.as_mut() {
                    ccd.active = false;
                }
                self.render_direct(device, queue, data, target, Some(clear_color));
            }
            atomdance_scene::DrawMode::Ccd(params) => {
                self.prepare_ccd(device, queue, data, params);
                let [r, g, b] = atomdance_scene::ccd::display_color(params, 0.0).map(f64::from);
                self.render_direct(device, queue, data, target, Some(wgpu::Color { r, g, b, a: 1.0 }));
            }
        }
    }

    /// Draw `data` over what `target` already holds instead of clearing it
    /// first: for overlays such as [`RenderData::hud_only`] on a frame drawn
    /// by another renderer. Needs a single-sample renderer
    /// ([`SceneRenderer::new`]); a multisampled one would resolve its own
    /// stale buffer over the frame, so it draws nothing and logs an error.
    pub fn render_over(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData,
        target: &wgpu::TextureView,
    ) {
        if self.sample_count > 1 {
            log::error!("SceneRenderer::render_over needs a single-sample renderer");
            return;
        }
        self.prepare(device, queue, data);
        if let Some(ccd) = self.ccd.as_mut() {
            ccd.active = false;
        }
        self.render_direct(device, queue, data, target, None);
    }

    /// Expose the camera over the visible area and upload the image.
    fn prepare_ccd(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData,
        params: &atomdance_scene::CcdParams,
    ) {
        if self.ccd.is_none() {
            self.ccd = Some(CcdLayer::new(device, &self.viewport_bgl, self.target_format, self.sample_count, params));
        }
        let seed = if params.seed != 0 { u64::from(params.seed) } else { u64::from(self.frame_counter) };
        let Some(layer) = self.ccd.as_mut() else { return };
        layer.imager.set_params(params);
        layer.active = true;
        layer.show_traps = params.show_traps;
        let p = *layer.imager.params();

        let rect = visible_world_rect(data.projection, p.focus_z).or_else(|| {
            // Plane not in view (e.g. a perspective camera looking away):
            // cover the atoms instead.
            let mut it = data.ccd_emitters.iter().map(|e| e.position.truncate());
            let first = it.next()?;
            let (lo, hi) = it.fold((first, first), |(lo, hi), q| (lo.min(q), hi.max(q)));
            Some((lo - Vec2::splat(10.0), hi + Vec2::splat(10.0)))
        });
        let Some((min, max)) = rect else {
            layer.image = None;
            return;
        };
        // Never draw more sensor pixels than screen pixels.
        let screen_pixel = ((max.x - min.x) / data.viewport_width.max(1.0))
            .max((max.y - min.y) / data.viewport_height.max(1.0));
        let window = SensorWindow::covering(&p, min, max, screen_pixel, 1 << 20);
        let frame = layer.imager.expose(&data.ccd_emitters, &window, seed);
        let white = layer.imager.white_level();
        layer.upload(device, queue, &frame, frame.to_rgba8(&p, white), p.focus_z);
    }

    /// Direct rendering path (schematic themes — zero post-processing overhead).
    fn render_direct(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData,
        target: &wgpu::TextureView,
        clear_color: Option<wgpu::Color>,
    ) {
        // `None` draws over what the target already holds.
        let load = clear_color.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear);
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });

        // Project and split text items into horizontal (rotation ~ 0) and
        // rotated. Rotated items go through a separate pipeline that first
        // rasterizes them into a scratch atlas (that render pass must be
        // encoded BEFORE the main pass begins).
        let fmt = self.target_format;
        let vw = data.viewport_width as u32;
        let vh = data.viewport_height as u32;
        let (horiz_items, rotated_items) = if data.text_items.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            let all = text_pipeline::project_text_items(
                &data.text_items,
                &data.projection,
                data.viewport_width,
                data.viewport_height,
                device.limits().max_texture_dimension_2d,
            );
            let mut horiz = Vec::with_capacity(all.len());
            let mut rot = Vec::new();
            for it in all {
                if it.rotation.abs() < 1e-4 {
                    horiz.push(it);
                } else {
                    rot.push(it);
                }
            }
            (horiz, rot)
        };

        if !rotated_items.is_empty() {
            let rt = self.rotated_text.get_or_insert_with(|| {
                rotated_text_pipeline::RotatedTextPipeline::new(device, queue, fmt)
            });
            rt.prepare(
                device,
                queue,
                &mut encoder,
                data.viewport_width,
                data.viewport_height,
                &rotated_items,
            );
        }
        if !horiz_items.is_empty() {
            let tr = self.text_renderer.get_or_insert_with(|| {
                text_pipeline::GlyphonTextRenderer::new(device, queue, fmt)
            });
            tr.prepare(device, queue, vw, vh, &horiz_items);
        }

        if self.sample_count > 1 {
            // Geometry into a multisampled target, resolved to `target`; text then
            // draws on the resolved image in a 1-sample pass (glyphon already
            // anti-aliases glyphs via coverage, so it needs no MSAA pipeline).
            self.ensure_msaa_color(device, vw, vh);
            let msaa_view = &self.msaa_color.as_ref().expect("ensure_msaa_color populates it").1;
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("atomdance_frame_msaa"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: msaa_view,
                        depth_slice: None,
                        resolve_target: Some(target),
                        ops: wgpu::Operations {
                            load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                self.paint(&mut pass, data);
            }
            if !horiz_items.is_empty() || !rotated_items.is_empty() {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("atomdance_text"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                if !horiz_items.is_empty()
                    && let Some(tr) = self.text_renderer.as_ref() {
                        tr.render(&mut pass);
                    }
                if !rotated_items.is_empty()
                    && let Some(rt) = self.rotated_text.as_ref() {
                        rt.render(&mut pass);
                    }
            }
        } else {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("atomdance_frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.paint(&mut pass, data);

            if !horiz_items.is_empty()
                && let Some(tr) = self.text_renderer.as_ref() {
                    tr.render(&mut pass);
                }
            if !rotated_items.is_empty()
                && let Some(rt) = self.rotated_text.as_ref() {
                    rt.render(&mut pass);
                }
        }
        queue.submit([encoder.finish()]);
    }

    /// Ensure the offscreen cache matches the requested dimensions, reallocating
    /// the texture and readback buffer only when the size changes.
    fn ensure_offscreen(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let needs_rebuild = match &self.offscreen {
            Some(c) => c.width != width || c.height != height,
            None => true,
        };
        if !needs_rebuild {
            return;
        }

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atomdance_offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let readback = readback_buffer(device, "atomdance_readback", width, height);

        self.offscreen = Some(OffscreenCache {
            width,
            height,
            texture,
            readback,
        });
    }

    /// Render the scene off-screen and return an RGBA pixel buffer.
    ///
    /// The returned `Vec<u8>` has length `width * height * 4` in row-major RGBA order.
    /// The caller must supply a [`wgpu::Device`] and [`wgpu::Queue`] — use
    /// [`create_headless_device`](crate::create_headless_device) if you don't already have one.
    pub fn render_to_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData,
        draw_mode: &atomdance_scene::DrawMode,
        width: u32,
        height: u32,
        clear_color: wgpu::Color,
    ) -> Vec<u8> {
        self.ensure_offscreen(device, width, height);
        let cache_for_view = self.offscreen
            .as_ref()
            .expect("ensure_offscreen populates self.offscreen");
        let view = cache_for_view.texture.create_view(&Default::default());
        self.render_frame(device, queue, data, draw_mode, &view, clear_color);

        let cache = self.offscreen
            .as_ref()
            .expect("offscreen cache preserved across render_frame");
        read_rgba(device, queue, &cache.texture, &cache.readback, width, height)
    }
}
#[cfg(all(test, feature = "native"))]
mod render_smoke {
    use super::{dash_intervals, stroke_polyline, RenderData, SceneRenderer};
    use atomdance_scene::{Atom, Scene, Theme};
    use glam::{Vec2, Vec3};

    #[test]
    fn surface_format_prefers_non_srgb() {
        use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb};
        let caps = |formats: Vec<wgpu::TextureFormat>| wgpu::SurfaceCapabilities { formats, ..Default::default() };
        assert_eq!(super::pick_surface_format(&caps(vec![Bgra8UnormSrgb, Bgra8Unorm])), Some(Bgra8Unorm));
        assert_eq!(super::pick_surface_format(&caps(vec![Bgra8UnormSrgb])), Some(Bgra8UnormSrgb));
        assert_eq!(super::pick_surface_format(&caps(vec![])), None);
    }

    #[test]
    fn dashed_stroke_does_not_overlap_itself() {
        // A line split into many short collinear pieces, like an arc: each dash
        // must be one strip, or a translucent stroke double-blends into dots.
        let pts: Vec<glam::Vec2> = (0..=100).map(|i| glam::Vec2::new(i as f32 * 0.1, 0.0)).collect();
        let mut tris = Vec::new();
        stroke_polyline(&mut tris, &pts, false, 0.2, Some((0.8, 0.4)), [1.0; 4]);
        let area: f32 = tris
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [t[0].pos, t[1].pos, t[2].pos];
                0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs()
            })
            .sum();
        // 9 dashes covering 6.8 of the line, plus two 6-sided half-disc caps
        // each (3 r² per dash).
        let expected = 6.8 * 0.2 + 9.0 * 3.0 * 0.01;
        assert!((area - expected).abs() < 1e-3, "area {area}, expected {expected}");
    }

    #[test]
    fn dash_intervals_cover_and_carry_phase() {
        // 10-long segment, dash 2 / gap 2 (period 4), starting in phase:
        // on-runs [0,2], [4,6], [8,10] → 6 units on; phase carries 10 mod 4 = 2.
        let (iv, phase) = dash_intervals(10.0, 0.0, 2.0, 2.0);
        let on: f32 = iv.iter().map(|(a, b)| b - a).sum();
        assert!((on - 6.0).abs() < 1e-3, "on length {on}");
        assert!((phase - 2.0).abs() < 1e-3, "phase {phase}");

        // A continuing segment picks up where the last left off: phase 2 starts
        // in a gap, so the first on-run begins at 2 (after the remaining gap).
        let (iv2, _) = dash_intervals(10.0, phase, 2.0, 2.0);
        assert!((iv2[0].0 - 2.0).abs() < 1e-3, "first dash start {}", iv2[0].0);
    }

    // Guards "beautiful by default": the schematic and CCD paths must actually
    // rasterize a non-blank, non-uniform frame with a visible (bright) atom.
    // Catches blank/all-black/flat-fill shader or layout regressions that the
    // SVG-string and CPU tests cannot. Skips when no GPU adapter is present
    // (CI provides a software Vulkan adapter); a real run happens in CI.
    #[test]
    fn renders_nonblank_visible_atom() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping render smoke test");
            return;
        };
        let mut renderer = SceneRenderer::new(&device, crate::OFFSCREEN_FORMAT);
        let (w, h) = (64u32, 64u32);

        for (name, theme) in [("dark", Theme::dark()), ("ccd", Theme::ccd_fluorescence())] {
            let mut scene = Scene::new();
            scene.set_theme(theme);
            scene.add_atom(Atom::new(Vec3::ZERO));
            // A dynamic trap exercises the crosshair (Cross) shader branch.
            scene.add_trap(atomdance_scene::Trap::new(
                Vec3::new(0.5, 0.0, 0.0),
                atomdance_scene::TrapKind::Dynamic,
            ));
            let data = RenderData::extract(&scene, w as f32, h as f32);
            let rgba = renderer.render_to_rgba(
                &device, &queue, &data, scene.draw_mode(), w, h,
                wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
            );
            assert_eq!(rgba.len(), (w * h * 4) as usize, "{name}: wrong buffer size");
            // Not a flat fill.
            assert!(rgba.iter().any(|&b| b != rgba[0]), "{name}: frame is a flat fill");
            // The atom must produce a clearly bright pixel above the dark field.
            let brightest = rgba.iter().copied().max().unwrap_or(0);
            assert!(brightest > 64, "{name}: no bright atom (max channel {brightest})");
        }
    }

    // The HUD drawn over an existing frame: a red frame keeps its red where
    // there is no HUD, and the progress bar shows on top of it at the bottom.
    #[test]
    fn draws_hud_over_an_existing_frame() {
        use atomdance_scene::{Hud, HudProgress};
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping HUD overlay test");
            return;
        };
        let (w, h) = (64u32, 64u32);
        let mut scene = Scene::new();
        scene.set_background(atomdance_scene::Color::rgb(0.0, 0.0, 0.0));
        let progress = HudProgress { thickness: 8.0, color: Some(atomdance_scene::Color::WHITE), ..Default::default() };
        scene.set_hud(Hud { progress: Some(progress), ..Default::default() });

        // A red frame from "another renderer", then the HUD over it.
        let mut base = SceneRenderer::new(&device, crate::OFFSCREEN_FORMAT);
        let empty = RenderData::extract(&Scene::new(), w as f32, h as f32);
        let mut over = SceneRenderer::new(&device, crate::OFFSCREEN_FORMAT);
        let hud = RenderData::hud_only(&scene, w as f32, h as f32, (Vec2::ZERO, Vec2::new(w as f32, h as f32)));
        assert!(hud.trap_circles.is_empty() && hud.atom_circles.is_empty());
        assert!(!hud.foreground_quads.is_empty() || !hud.foreground_tris.is_empty(), "the HUD has geometry");

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let red = wgpu::Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
        base.render_frame(&device, &queue, &empty, &atomdance_scene::DrawMode::Default, &view, red);
        over.render_over(&device, &queue, &hud, &view);

        let bytes = super::read_rgba(&device, &queue, &target, &super::readback_buffer(&device, "test", w, h), w, h);
        let px = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [bytes[i], bytes[i + 1], bytes[i + 2]]
        };
        assert_eq!(px(w / 2, h / 2), [255, 0, 0], "the frame under the HUD is kept");
        let bar = px(w / 2, h - 2);
        assert!(bar[1] > 40, "progress bar should draw over the frame, got {bar:?}");
    }

    // Both text paths (horizontal glyphon and the rotated scratch atlas) share
    // the label shaping; each must put glyph pixels on a black frame.
    #[test]
    fn renders_horizontal_and_rotated_text() {
        use atomdance_scene::{Anchor, Layer, Shape, ShapeKind, ShapeStyle};
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping text render smoke test");
            return;
        };
        let mut renderer = SceneRenderer::new(&device, crate::OFFSCREEN_FORMAT);
        let (w, h) = (128u32, 128u32);
        for rotation in [0.0, 0.7] {
            let mut scene = Scene::new();
            scene.add_shape(Shape {
                kind: ShapeKind::Text {
                    position: Vec3::ZERO,
                    text: "Rb 87".into(),
                    anchor: Anchor::Center,
                    rotation,
                    scale: 3.0,
                    font: None,
                    weight: atomdance_scene::DEFAULT_FONT_WEIGHT,
                },
                style: ShapeStyle {
                    fill: Some(atomdance_scene::Color::rgba(1.0, 1.0, 1.0, 1.0)),
                    stroke: None,
                    opacity: 1.0,
                    layer: Layer::Overlay,
                    label: None,
                },
                visible: true,
            });
            let data = RenderData::extract(&scene, w as f32, h as f32);
            let rgba = renderer.render_to_rgba(
                &device, &queue, &data, scene.draw_mode(), w, h,
                wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
            );
            let brightest = rgba.chunks(4).map(|p| p[0]).max().unwrap_or(0);
            assert!(brightest > 64, "rotation {rotation}: no text drawn (max red {brightest})");
        }
    }

    // Per-atom emission must flow from the style into the render instance so
    // the CCD splat can scale brightness per atom. (Deterministic, no GPU; the
    // smoke test above covers that the CCD path renders, and the splat applies
    // `c.emission` directly.)
    #[test]
    fn extract_carries_per_atom_emission() {
        use atomdance_scene::AtomStyle;
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::ZERO).with_style(AtomStyle {
            emission: Some(0.3),
            ..Default::default()
        }));
        scene.add_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0))); // default emission 1.0
        let data = RenderData::extract(&scene, 64.0, 64.0);
        assert_eq!(data.atom_circles.len(), 2);
        assert!((data.atom_circles[0].emission - 0.3).abs() < 1e-6);
        assert!((data.atom_circles[1].emission - 1.0).abs() < 1e-6);
    }

    // A diagonal move leaves a diagonal trail, not an axis-aligned bar.
    #[test]
    fn extract_draws_diagonal_trail_along_the_path() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(id, Vec3::new(1.0, 1.0, 0.0), 1.0);
        scene.set_record_trajectories(true);
        for _ in 0..20 {
            scene.advance(0.05);
        }
        assert!(scene.trajectories()[&id].len() > 2);
        let data = RenderData::extract(&scene, 64.0, 64.0);
        assert!(data.background_quads.is_empty(), "trail drawn as axis-aligned quads");
        assert!(!data.background_tris.is_empty());
        // Every vertex lies within the trail's half width of the line y = x.
        for v in &data.background_tris {
            let off = (v.pos[0] - v.pos[1]).abs() / std::f32::consts::SQRT_2;
            assert!(off <= 0.03 + 1e-4, "vertex {:?} off the diagonal", v.pos);
        }
    }

    // Entity labels sit where their anchor says (centred by default), and a
    // hidden atom or trap shows no label.
    #[test]
    fn scene_labels_honour_anchor_and_visibility() {
        use atomdance_scene::{AtomStyle, EntityLabel, Trap, TrapKind, TrapStyle};
        let mut scene = Scene::new();
        let atom_style = |t: &str| AtomStyle { label: Some(EntityLabel::new(t)), ..AtomStyle::default() };
        scene.add_atom(Atom::new(Vec3::ZERO).with_style(atom_style("shown")));
        let mut hidden = Atom::new(Vec3::X).with_style(atom_style("hidden atom"));
        hidden.visible = false;
        scene.add_atom(hidden);
        let trap_style = TrapStyle { label: Some(EntityLabel::new("hidden trap")), ..TrapStyle::default() };
        let mut trap = Trap::new(Vec3::Y, TrapKind::Static).with_style(trap_style);
        trap.visible = false;
        scene.add_trap(trap);

        let labels = super::scene_labels(&scene);
        assert_eq!(labels.len(), 1, "only the visible atom's label: {labels:?}");
        assert_eq!(labels[0].0.text, "shown");
        assert_eq!(labels[0].0.anchor, atomdance_scene::Anchor::Center);
    }

    // A fill colour's own alpha must survive into the render instance (times
    // opacity), not be dropped — regression for a translucent atom/trap colour
    // rendering fully opaque while only the `opacity` field worked.
    #[test]
    fn extract_folds_color_alpha_into_fill() {
        use atomdance_scene::{AtomStyle, Color};
        let mut scene = Scene::new();
        // colour alpha 0.5, opacity default (1.0) → fill alpha 0.5
        scene.add_atom(Atom::new(Vec3::ZERO).with_style(AtomStyle {
            color: Some(Color::rgba(0.0, 1.0, 0.0, 0.5)),
            ..Default::default()
        }));
        // opacity 0.5, colour alpha default (1.0) → fill alpha 0.5
        scene.add_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0)).with_style(AtomStyle {
            opacity: Some(0.5),
            ..Default::default()
        }));
        let data = RenderData::extract(&scene, 64.0, 64.0);
        assert!((data.atom_circles[0].fill_color[3] - 0.5).abs() < 1e-6,
            "colour alpha dropped: {}", data.atom_circles[0].fill_color[3]);
        assert!((data.atom_circles[1].fill_color[3] - 0.5).abs() < 1e-6,
            "opacity dropped: {}", data.atom_circles[1].fill_color[3]);
    }

    // A default-layer circle shape (e.g. an AOD spot) must extract to triangles —
    // regression for the layer dispatch dropping `Layer::Default` and for the
    // missing `ShapeKind::Circle` arm.
    #[test]
    fn extract_renders_default_layer_circle() {
        use atomdance_scene::{Color, Layer, Shape, ShapeStyle};
        let mut scene = Scene::new();
        let style = ShapeStyle {
            fill: Some(Color::WHITE),
            stroke: None,
            opacity: 1.0,
            layer: Layer::Default,
            label: None,
        };
        scene.add_shape(Shape::circle(Vec3::ZERO, 0.3, style)); // filled, Default layer (like an AOD spot)
        let data = RenderData::extract(&scene, 64.0, 64.0);
        assert!(!data.background_tris.is_empty(), "default-layer filled circle produced no geometry");
        // A fan around the centre: every vertex is the centre or on the rim.
        for v in &data.background_tris {
            let r = Vec2::from(v.pos).length();
            assert!(r < 1e-6 || (r - 0.3).abs() < 1e-5, "vertex at radius {r}");
        }
    }

    // An Arrow must extract to triangles (shaft + head) rather than being
    // silently dropped — regression for the missing `ShapeKind::Arrow` arm.
    #[test]
    fn extract_renders_arrow() {
        use atomdance_scene::{Color, Layer, Shape, ShapeKind, ShapeStyle, Stroke};
        let mut scene = Scene::new();
        let style = ShapeStyle {
            fill: None,
            stroke: Some(Stroke::new(Color::WHITE, 0.05)),
            opacity: 1.0,
            layer: Layer::Default,
            label: None,
        };
        scene.add_shape(Shape {
            kind: ShapeKind::Arrow { from: Vec3::ZERO, to: Vec3::new(1.0, 0.0, 0.0) },
            style,
            visible: true,
        });
        let data = RenderData::extract(&scene, 64.0, 64.0);
        let tris = &data.background_tris;
        assert!(tris.len() > 3, "arrow needs a shaft and a head");
        // The head has its tip at `to` and its base 6 stroke widths back, as
        // wide as it is long.
        for want in [[1.0, 0.0], [0.7, 0.15], [0.7, -0.15]] {
            assert!(
                tris.iter().any(|v| (Vec2::from(v.pos) - Vec2::from(want)).length() < 1e-5),
                "no head vertex at {want:?}"
            );
        }
        // The shaft starts at `from` and nothing pokes past the tip.
        assert!(tris.iter().any(|v| v.pos[0] <= 0.0));
        assert!(tris.iter().all(|v| v.pos[0] <= 1.0 + 1e-6));
    }
}

#[cfg(test)]
mod rect_tests {
    use super::*;

    #[test]
    fn rounded_rect_outline_stays_in_its_box_and_caps_the_radius() {
        let (lo, hi) = (Vec2::new(0.0, 0.0), Vec2::new(4.0, 2.0));
        let ring = rounded_rect_outline(lo, hi, 5.0);
        assert!(ring.iter().all(|p| p.x >= -1e-5 && p.x <= 4.0 + 1e-5 && p.y >= -1e-5 && p.y <= 2.0 + 1e-5));
        // The radius is capped at 1 (half the height), so the left and right
        // edges are fully round and touch the sides only at mid-height.
        assert!(ring.iter().any(|p| (p.x - 0.0).abs() < 1e-5 && (p.y - 1.0).abs() < 1e-5));
        assert_eq!(rounded_rect_outline(lo, hi, 0.0).len(), 4);
    }
}
