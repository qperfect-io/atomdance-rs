// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

pub use crate::generated_enums::GateAnimation;
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

use glam::Vec3;

use crate::{
    Anchor, Atom, AtomStyle, Color, DashPattern, Layer, MarkerShape, Scene, Shape, ShapeId,
    ShapeKind, ShapeStyle, Stroke, Trap, TrapId, TrapKind, TrapStyle,
};

/// Outline vertices for a filled marker `shape`, centred at `center` with
/// circumradius `radius` (world units) — the polygon behind a waypoint's dot,
/// matching the matplotlib markers atoms/traps draw via the SDF path. Returns
/// `None` for the round glyphs (`Circle`/`Ring`/`Cross`), drawn as a circle
/// instead. The concave markers (`Star`/`Plus`/`X`) are simple polygons; the
/// renderer ear-clips them.
///
/// ```
/// # use atomdance_scene::{helpers::marker_polygon, MarkerShape};
/// # use glam::Vec3;
/// assert!(marker_polygon(MarkerShape::Circle, Vec3::ZERO, 1.0).is_none());
/// assert_eq!(marker_polygon(MarkerShape::TriangleUp, Vec3::ZERO, 1.0).unwrap().len(), 3);
/// assert_eq!(marker_polygon(MarkerShape::Star, Vec3::ZERO, 1.0).unwrap().len(), 10);
/// ```
pub fn marker_polygon(shape: MarkerShape, center: Vec3, radius: f32) -> Option<Vec<Vec3>> {
    let r = radius.max(1e-4);
    let z = center.z;
    let at = |ang: f32, rad: f32| Vec3::new(center.x + rad * ang.cos(), center.y + rad * ang.sin(), z);
    let ngon = |n: usize, a0: f32| (0..n).map(|k| at(a0 + TAU * k as f32 / n as f32, r)).collect::<Vec<_>>();
    let verts = match shape {
        MarkerShape::Circle | MarkerShape::Ring | MarkerShape::Cross => return None,
        MarkerShape::Square => {
            let h = r * FRAC_1_SQRT_2;
            vec![
                Vec3::new(center.x - h, center.y - h, z),
                Vec3::new(center.x + h, center.y - h, z),
                Vec3::new(center.x + h, center.y + h, z),
                Vec3::new(center.x - h, center.y + h, z),
            ]
        }
        MarkerShape::Diamond => ngon(4, 0.0),
        MarkerShape::ThinDiamond => vec![at(0.0, r * 0.58), at(FRAC_PI_2, r), at(PI, r * 0.58), at(-FRAC_PI_2, r)],
        MarkerShape::TriangleUp => ngon(3, FRAC_PI_2),
        MarkerShape::TriangleDown => ngon(3, -FRAC_PI_2),
        MarkerShape::TriangleLeft => ngon(3, PI),
        MarkerShape::TriangleRight => ngon(3, 0.0),
        MarkerShape::Pentagon => ngon(5, FRAC_PI_2),
        MarkerShape::Hexagon => ngon(6, FRAC_PI_2), // pointy top (matplotlib `h`)
        MarkerShape::Octagon => ngon(8, PI / 8.0),  // flat top (matplotlib `8`)
        MarkerShape::Star => (0..5)
            .flat_map(|k| {
                let ao = FRAC_PI_2 + TAU * k as f32 / 5.0;
                [at(ao, r), at(ao + PI / 5.0, r * 0.42)]
            })
            .collect(),
        MarkerShape::Plus => plus_outline(center, r, r * 0.34, 0.0),
        MarkerShape::X => plus_outline(center, r, r * 0.34, FRAC_PI_4),
    };
    Some(verts)
}

// The 12 corners of a "+" (arm length `l`, half-thickness `t`) rotated by `rot`
// about `c` — traced CCW so it stays a simple polygon. `X` is this at 45°.
fn plus_outline(c: Vec3, l: f32, t: f32, rot: f32) -> Vec<Vec3> {
    let local = [
        (t, t), (t, l), (-t, l), (-t, t),
        (-l, t), (-l, -t), (-t, -t), (-t, -l),
        (t, -l), (t, -t), (l, -t), (l, t),
    ];
    let (s, cs) = (rot.sin(), rot.cos());
    local
        .iter()
        .map(|&(x, y)| Vec3::new(c.x + x * cs - y * s, c.y + x * s + y * cs, c.z))
        .collect()
}

/// Create a rectangular `cols × rows` grid of traps on a uniform lattice.
///
/// Traps are placed at `origin + (col, row) * spacing` in row-major order.
/// Returns the [`TrapId`]s in creation order.
pub fn create_trap_grid(
    scene: &mut Scene,
    cols: usize,
    rows: usize,
    spacing: f32,
    origin: Vec3,
    kind: TrapKind,
    style: TrapStyle,
) -> Vec<TrapId> {
    let mut ids = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        for c in 0..cols {
            let pos = Vec3::new(
                origin.x + c as f32 * spacing,
                origin.y + r as f32 * spacing,
                origin.z,
            );
            ids.push(scene.add_trap(Trap::new(pos, kind).with_style(style.clone())));
        }
    }
    ids
}

/// Create a tensor-product trap grid from two coordinate lists.
///
/// The grid has `x_positions.len()` columns and `y_positions.len()` rows. Each
/// crossing gets a trap whose intensity is the product of the matching column
/// and row intensities (each defaulting to `1.0`). Returns the [`TrapId`]s
/// organized as `[col][row]`.
pub fn create_trap_tensor_grid(
    scene: &mut Scene,
    x_positions: &[f32],
    y_positions: &[f32],
    x_intensities: &[f32],
    y_intensities: &[f32],
    kind: TrapKind,
    style: TrapStyle,
) -> Vec<Vec<TrapId>> {
    x_positions
        .iter()
        .enumerate()
        .map(|(ci, &x)| {
            y_positions
                .iter()
                .enumerate()
                .map(|(ri, &y)| {
                    let xi = x_intensities.get(ci).copied().unwrap_or(1.0);
                    let yi = y_intensities.get(ri).copied().unwrap_or(1.0);
                    let mut trap = Trap::new(Vec3::new(x, y, 0.0), kind);
                    trap.intensity = xi * yi;
                    trap.style = style.clone();
                    scene.add_trap(trap)
                })
                .collect()
        })
        .collect()
}

/// Create a free-form trap array (SLM-style).
pub fn create_trap_array(
    scene: &mut Scene,
    positions: &[Vec3],
    kind: TrapKind,
    style: TrapStyle,
) -> Vec<TrapId> {
    positions
        .iter()
        .map(|&pos| {
            let trap = Trap::new(pos, kind).with_style(style.clone());
            scene.add_trap(trap)
        })
        .collect()
}

/// Create a rectangular zone shape with an optional label.
/// (Low-level — prefer [`Zone::new`](crate::Zone::new) for the higher-level API.)
pub fn create_zone_rect(
    scene: &mut Scene,
    label: Option<&str>,
    min: Vec3,
    max: Vec3,
    style: ShapeStyle,
) -> ShapeId {
    let mut s = style;
    s.label = label.map(String::from);
    s.layer = Layer::Background;
    scene.add_shape(Shape::rect(min, max, s))
}

/// Create grid overlay lines covering the given area.
pub fn create_grid_lines(
    scene: &mut Scene,
    origin: Vec3,
    cols: usize,
    rows: usize,
    spacing: f32,
    stroke: Stroke,
) -> Vec<ShapeId> {
    let mut ids = Vec::new();
    let style = ShapeStyle {
        fill: None,
        stroke: Some(stroke),
        opacity: 1.0,
        layer: Layer::Background,
        label: None,
    };

    let max_x = origin.x + cols as f32 * spacing;
    let max_y = origin.y + rows as f32 * spacing;

    for c in 0..=cols {
        let x = origin.x + c as f32 * spacing;
        let shape = Shape::line(
            vec![
                Vec3::new(x, origin.y, origin.z),
                Vec3::new(x, max_y, origin.z),
            ],
            style.clone(),
        );
        ids.push(scene.add_shape(shape));
    }

    for r in 0..=rows {
        let y = origin.y + r as f32 * spacing;
        let shape = Shape::line(
            vec![
                Vec3::new(origin.x, y, origin.z),
                Vec3::new(max_x, y, origin.z),
            ],
            style.clone(),
        );
        ids.push(scene.add_shape(shape));
    }

    ids
}

/// Visual style for gate overlays — dashed outlines drawn on [`Layer::Overlay`].
///
/// Lengths are in world units, matching the lattice scale. The defaults read
/// well around a unit-ish trap spacing; scale `width`/`dash` with the lattice.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GateStyle {
    /// Outline colour (the zone glow uses it too).
    pub color: Color,
    /// Outline width in world units.
    pub width: f32,
    /// Outline dash pattern.
    pub dash: DashPattern,
    /// Margin between the targets and the enclosing outline — the circle radius
    /// for a 1-target gate, the stadium half-width for a pair, the extra radius
    /// beyond the bounding circle for larger groups.
    pub pad: f32,
    /// Polyline segments per arc; higher is smoother.
    pub segments: usize,
    /// How the outline moves while the gate fires. `None` follows the theme's
    /// [`gate_animation`](crate::Theme::gate_animation).
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4"))]
    pub animation: Option<GateAnimation>,
    /// Animation strength as a fraction of the outline's size. `None` follows
    /// the theme's [`gate_animation_amplitude`](crate::Theme::gate_animation_amplitude).
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4"))]
    pub animation_amplitude: Option<f32>,
}

impl Default for GateStyle {
    fn default() -> Self {
        Self {
            color: Color::rgb(0.55, 0.85, 1.0),
            width: 0.05,
            dash: DashPattern::new(0.14, 0.10),
            pad: 0.5,
            segments: 32,
            animation: None,
            animation_amplitude: None,
        }
    }
}

/// Size factor of a firing gate's outline at `phase` ∈ [0, 1] of the fire.
///
/// `1.0` is the outline's resting size; `amplitude` is how far it departs from
/// it (0.25 → up to 25 % smaller for `Grow`, larger for `Bounce` and `Pulse`).
/// Every kind ends at `1.0`, so a fire that is held on screen settles at its
/// true size.
///
/// ```
/// use atomdance_scene::GateAnimation;
/// use atomdance_scene::helpers::gate_animation_scale;
///
/// assert_eq!(gate_animation_scale(GateAnimation::None, 0.25, 0.1), 1.0);
/// // Grow starts small and ends at full size.
/// assert!((gate_animation_scale(GateAnimation::Grow, 0.25, 0.0) - 0.75).abs() < 1e-6);
/// assert!((gate_animation_scale(GateAnimation::Grow, 0.25, 1.0) - 1.0).abs() < 1e-6);
/// // Bounce starts at full size, hops up by the amplitude and lands back.
/// assert!((gate_animation_scale(GateAnimation::Bounce, 0.25, 0.0) - 1.0).abs() < 1e-6);
/// assert!((gate_animation_scale(GateAnimation::Bounce, 0.25, 1.0 / 6.0) - 1.25).abs() < 1e-6);
/// assert!((gate_animation_scale(GateAnimation::Bounce, 0.25, 1.0) - 1.0).abs() < 1e-6);
/// ```
pub fn gate_animation_scale(kind: GateAnimation, amplitude: f32, phase: f32) -> f32 {
    let p = phase.clamp(0.0, 1.0);
    match kind {
        GateAnimation::None => 1.0,
        // Ease-out cubic from (1 - a) to 1.
        GateAnimation::Grow => 1.0 - amplitude * (1.0 - p).powi(3),
        // Three hops above full size, each 45 % as high as the one before,
        // like a ball bouncing on the outline's resting size.
        GateAnimation::Bounce => {
            let hop = 3.0 * p;
            let k = hop.floor().min(2.0);
            1.0 + amplitude * 0.45f32.powi(k as i32) * (PI * (hop - k)).sin().max(0.0)
        }
        // Two swells: 1 → 1 + a → 1, twice.
        GateAnimation::Pulse => 1.0 + amplitude * (2.0 * PI * p).sin().powi(2),
        // Ripple draws per-target rings instead (see `gate_ripple_shapes`).
        GateAnimation::Ripple => 1.0,
    }
}

/// The rings a [`GateAnimation::Ripple`] fire draws at `phase` ∈ [0, 1]: one
/// solid ring per target, growing from `style.pad` to `style.pad · (1 + 4 ·
/// amplitude)` while it fades out.
///
/// ```
/// use atomdance_scene::helpers::{gate_ripple_shapes, GateStyle};
/// use glam::Vec3;
///
/// let targets = [Vec3::ZERO, Vec3::X * 3.0];
/// // One ring per target.
/// assert_eq!(gate_ripple_shapes(&targets, &GateStyle::default(), 0.25, 0.5).len(), 2);
/// // Fully faded at the end of the fire.
/// assert!(gate_ripple_shapes(&targets, &GateStyle::default(), 0.25, 1.0).is_empty());
/// ```
pub fn gate_ripple_shapes(positions: &[Vec3], style: &GateStyle, amplitude: f32, phase: f32) -> Vec<Shape> {
    let p = phase.clamp(0.0, 1.0);
    let fade = 1.0 - p;
    if fade <= 0.0 {
        return Vec::new();
    }
    let radius = style.pad * (1.0 + 4.0 * amplitude * p);
    positions
        .iter()
        .map(|&c| Shape {
            kind: ShapeKind::Line { points: gate_circle_outline(c, radius, style.segments * 2), closed: true },
            style: ShapeStyle {
                fill: None,
                stroke: Some(Stroke::new(style.color.with_alpha(style.color.a * fade), style.width)),
                opacity: 1.0,
                layer: Layer::Overlay,
                label: None,
            },
            visible: true,
        })
        .collect()
}

/// Strength of a firing gate's light pulse at `phase` ∈ [0, 1] of the fire:
/// `sin(π·phase)`, 0 at both ends and 1 at the middle.
///
/// ```
/// use atomdance_scene::helpers::gate_pulse;
///
/// assert!(gate_pulse(0.0).abs() < 1e-6);
/// assert!((gate_pulse(0.5) - 1.0).abs() < 1e-6);
/// assert!(gate_pulse(1.0).abs() < 1e-6);
/// ```
pub fn gate_pulse(phase: f32) -> f32 {
    (PI * phase.clamp(0.0, 1.0)).sin().max(0.0)
}

/// The light pulse under a firing gate group: six nested fills in the gate
/// colour that swell past the outline and fade, so their overlap reads as a
/// soft spot. `pulse` is [`gate_pulse`]; at 0 nothing is drawn.
pub fn gate_pulse_shapes(positions: &[Vec3], style: &GateStyle, pulse: f32) -> Vec<Shape> {
    if pulse <= 0.0 {
        return Vec::new();
    }
    (1..=6)
        .map(|k| {
            let reach = 0.15 * k as f32;
            let spot = GateStyle { pad: style.pad * (1.0 + reach * pulse), ..style.clone() };
            Shape {
                kind: ShapeKind::Polygon { vertices: gate_group_outline(positions, &spot) },
                style: ShapeStyle {
                    fill: Some(style.color.with_alpha(style.color.a * 0.07 * pulse)),
                    stroke: None,
                    opacity: 1.0,
                    layer: Layer::Background,
                    label: None,
                },
                visible: true,
            }
        })
        .collect()
}

/// A closed circle outline as a polyline — the 1-qubit gate overlay shape.
pub fn gate_circle_outline(center: Vec3, radius: f32, segments: usize) -> Vec<Vec3> {
    let n = segments.max(8);
    (0..n)
        .map(|i| {
            let a = TAU * i as f32 / n as f32;
            Vec3::new(center.x + radius * a.cos(), center.y + radius * a.sin(), center.z)
        })
        .collect()
}

/// A closed stadium (capsule) outline joining `a`→`b` with half-width `radius`,
/// its rounded ends hugging each endpoint — the 2-qubit gate overlay shape.
/// Degenerates to a circle when the endpoints coincide.
pub fn gate_stadium_outline(a: Vec3, b: Vec3, radius: f32, segments: usize) -> Vec<Vec3> {
    let d = b - a;
    if d.truncate().length() < 1e-6 {
        return gate_circle_outline(a, radius, segments * 2);
    }
    // Each cap is a half-turn (−π) about its endpoint; the straight sides fall
    // out as the edges between the caps when the outline is drawn closed.
    let base = d.y.atan2(d.x);
    let mut pts = Vec::with_capacity(2 * (segments + 1));
    arc_into(&mut pts, b, radius, base + FRAC_PI_2, base - FRAC_PI_2, segments);
    arc_into(&mut pts, a, radius, base - FRAC_PI_2, base - 3.0 * FRAC_PI_2, segments);
    pts
}

fn arc_into(out: &mut Vec<Vec3>, c: Vec3, r: f32, a0: f32, a1: f32, segments: usize) {
    let segs = segments.max(2);
    for i in 0..=segs {
        let a = a0 + (a1 - a0) * (i as f32 / segs as f32);
        out.push(Vec3::new(c.x + r * a.cos(), c.y + r * a.sin(), c.z));
    }
}

/// Build a dashed closed-outline [`Shape`] (no fill) from `points` and a
/// [`GateStyle`] — the primitive behind every gate overlay.
pub fn gate_outline_shape(points: Vec<Vec3>, style: &GateStyle) -> Shape {
    Shape {
        kind: ShapeKind::Line { points, closed: true },
        style: ShapeStyle {
            fill: None,
            stroke: Some(Stroke::dashed(style.color, style.width, style.dash)),
            opacity: 1.0,
            layer: Layer::Overlay,
            label: None,
        },
        visible: true,
    }
}

/// The dashed outline enclosing a group of target positions: a circle for one
/// target, a stadium for a pair, a bounding circle for three or more.
/// `style.pad` sets the margin. Returns an empty outline for an empty group.
pub fn gate_group_outline(positions: &[Vec3], style: &GateStyle) -> Vec<Vec3> {
    match positions {
        [] => Vec::new(),
        [p] => gate_circle_outline(*p, style.pad, style.segments),
        [a, b] => gate_stadium_outline(*a, *b, style.pad, style.segments),
        many => {
            let c = many.iter().copied().fold(Vec3::ZERO, |a, p| a + p) / many.len() as f32;
            let r = many.iter().map(|p| p.distance(c)).fold(0.0_f32, f32::max) + style.pad;
            gate_circle_outline(c, r, style.segments)
        }
    }
}

/// Add a 1-qubit gate overlay: a dashed circle centred on `center`.
pub fn create_gate_1q(scene: &mut Scene, center: Vec3, radius: f32, style: &GateStyle) -> ShapeId {
    scene.add_shape(gate_outline_shape(gate_circle_outline(center, radius, style.segments), style))
}

/// Add a 2-qubit gate overlay: a dashed stadium hugging `a` and `b`.
pub fn create_gate_2q(scene: &mut Scene, a: Vec3, b: Vec3, radius: f32, style: &GateStyle) -> ShapeId {
    scene.add_shape(gate_outline_shape(gate_stadium_outline(a, b, radius, style.segments), style))
}

/// Move all traps and co-located atoms in an AOD column to a new x position
/// over `duration` (a physical constant-jerk move).
pub fn shift_column(
    scene: &mut Scene,
    trap_ids: &[TrapId],
    atom_ids: &[crate::AtomId],
    new_x: f32,
    duration: f32,
) {
    for &tid in trap_ids {
        if let Some(trap) = scene.trap(tid) {
            let to = Vec3::new(new_x, trap.position.y, trap.position.z);
            scene.move_trap_in(tid, to, duration);
        }
    }
    for &aid in atom_ids {
        if let Some(atom) = scene.atom(aid) {
            let to = Vec3::new(new_x, atom.position.y, atom.position.z);
            scene.move_atom_in(aid, to, duration);
        }
    }
}

/// Place atoms on a subset of traps randomly with the given occupation probability.
pub fn populate_random(
    scene: &mut Scene,
    trap_ids: &[TrapId],
    probability: f64,
    style: AtomStyle,
    rng: &mut impl FnMut() -> f64,
) -> Vec<(TrapId, crate::AtomId)> {
    trap_ids
        .iter()
        .filter_map(|&tid| {
            let trap = scene.trap(tid)?;
            if rng() < probability {
                let atom = Atom::new(trap.position).with_style(style.clone());
                let aid = scene.add_atom(atom);
                Some((tid, aid))
            } else {
                None
            }
        })
        .collect()
}

// Axes and scale bars

/// Visual styling for [`create_axis`].
///
/// All dimensions are in world units. `tick_side` determines which side of
/// the axis line the ticks and labels sit on: `+1.0` draws them to the right
/// of `direction` (rotated +90°), `-1.0` to the left. For a standard
/// horizontal X-axis, `-1.0` puts ticks and labels below the line.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AxisStyle {
    /// Colour of the axis line and ticks.
    pub color: Color,
    /// Width of the axis line and ticks.
    pub stroke_width: f32,
    /// Length of each tick mark.
    pub tick_length: f32,
    /// `+1.0` or `-1.0` — which side of the axis line to draw ticks on.
    pub tick_side: f32,
    /// Tick label text colour.
    pub label_color: Color,
    /// Number of decimal places in labels. `None` auto-picks from the spacing.
    pub label_decimals: Option<u8>,
    /// Draw layer of the axis shapes.
    pub layer: Layer,
}

impl Default for AxisStyle {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            stroke_width: 0.04,
            tick_length: 0.2,
            tick_side: -1.0,
            label_color: Color::WHITE,
            label_decimals: None,
            layer: Layer::Foreground,
        }
    }
}

/// Visual styling for [`create_scale_bar`].
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScaleBarStyle {
    /// Colour of the bar and its caps.
    pub color: Color,
    /// Width of the bar and its caps.
    pub stroke_width: f32,
    /// Length of the serif caps at each end.
    pub cap_length: f32,
    /// Label text colour.
    pub label_color: Color,
    /// Offset of the numeric label from the bar centre along -Y. Positive
    /// values place the label below a horizontal bar.
    pub label_offset: f32,
    /// Draw layer of the scale-bar shapes.
    pub layer: Layer,
}

impl Default for ScaleBarStyle {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            stroke_width: 0.05,
            cap_length: 0.25,
            label_color: Color::WHITE,
            label_offset: 0.45,
            layer: Layer::Overlay,
        }
    }
}

/// Visual styling for a [`Waypoint`](crate::Waypoint): the dot and its label.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WaypointStyle {
    /// Dot fill colour.
    pub color: Color,
    /// Marker shape — any filled [`MarkerShape`]; defaults to a circle.
    pub shape: MarkerShape,
    /// Dot radius in world units — small by default (a marker, not a trap).
    pub radius: f32,
    /// Label text colour.
    pub label_color: Color,
    /// Label text height in world units.
    pub label_scale: f32,
    /// Label offset from the dot along -Y (positive places it below the dot).
    pub label_offset: f32,
    /// Draw layer of the dot and label.
    pub layer: Layer,
}

impl Default for WaypointStyle {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            shape: MarkerShape::Circle,
            radius: 0.08,
            label_color: Color::WHITE,
            label_scale: crate::DEFAULT_TEXT_SCALE,
            label_offset: 0.3,
            layer: Layer::Overlay,
        }
    }
}

/// Choose a human-friendly length unit for a magnitude given in micrometres,
/// returning `(micrometres_per_unit, label)`. Steps in factors of 1000
/// (nm → µm → mm → m), picking the largest unit that keeps the number ≥ 1 (so
/// `10_000 µm` reads as `10 mm`, not `10000 µm`). Defaults to µm at zero.
pub(crate) fn nice_length_unit(magnitude_um: f32) -> (f32, &'static str) {
    const LADDER: [(f32, &str); 4] = [(1e-3, "nm"), (1.0, "µm"), (1e3, "mm"), (1e6, "m")];
    let v = magnitude_um.abs();
    let mut chosen = LADDER[1]; // µm
    for &(per_unit_um, label) in &LADDER {
        if v >= per_unit_um {
            chosen = (per_unit_um, label);
        }
    }
    chosen
}

/// Pick a default decimal precision for a given tick spacing.
fn auto_decimals(spacing: f32) -> u8 {
    let s = spacing.abs();
    if s >= 1.0 {
        0
    } else if s >= 0.1 {
        1
    } else if s >= 0.01 {
        2
    } else if s >= 1e-3 {
        3
    } else {
        4
    }
}

/// Format a number with `decimals` digits after the point. Strips a `-0` sign
/// on values that round to zero so `-0.0` renders as `0`.
fn format_value(value: f32, decimals: u8) -> String {
    let s = format!("{value:.*}", decimals as usize);
    // -0, -0.0, -0.00 etc. → drop the sign.
    if s.chars().all(|c| c == '-' || c == '0' || c == '.') && s.contains('-') {
        s.trim_start_matches('-').to_string()
    } else {
        s
    }
}

/// Format a label using the scene's length unit, if set.
fn label_with_unit(value: f32, decimals: u8, unit: Option<&str>) -> String {
    match unit {
        Some(u) => format!("{} {}", format_value(value, decimals), u),
        None => format_value(value, decimals),
    }
}

/// Create a world-space axis with tick marks and numeric labels.
///
/// The axis is drawn as a line segment from `origin` along `direction` (any
/// vector — it will be normalised internally) of total length `length`. A
/// tick is placed every `major_spacing` world units starting at `origin`.
/// `label_base` is the value (in scene coordinates) reported at `origin`: pass
/// `0.0` for axis-local labels (origin reads `0`), or the origin's world
/// coordinate along the axis for absolute world-unit labels. Labels use the
/// scene's current length unit (`Scene::set_length_unit`) if one is set.
///
/// Returns the [`ShapeId`]s of every primitive created (axis line first, then
/// tick marks, then labels), so callers can restyle or remove them later.
///
/// # Panics
/// Never — invalid inputs (zero-length direction, non-positive spacing) return
/// an empty vector.
pub fn create_axis(
    scene: &mut Scene,
    origin: Vec3,
    direction: Vec3,
    length: f32,
    major_spacing: f32,
    label_base: f32,
    style: &AxisStyle,
) -> Vec<ShapeId> {
    let dir_len = direction.length();
    if dir_len < 1e-6 || length <= 0.0 || major_spacing <= 0.0 {
        return Vec::new();
    }
    let dir = direction / dir_len;
    // Perpendicular in the XY plane for tick placement. tick_side flips it.
    let perp = Vec3::new(-dir.y, dir.x, 0.0) * style.tick_side.signum();

    let mut ids = Vec::new();

    // Axis line.
    let line_style = ShapeStyle {
        fill: None,
        stroke: Some(Stroke::new(style.color, style.stroke_width)),
        opacity: 1.0,
        layer: style.layer,
        label: None,
    };
    let end = origin + dir * length;
    ids.push(scene.add_shape(Shape {
        kind: ShapeKind::Line { points: vec![origin, end], closed: false },
        style: line_style,
        visible: true,
    }));

    // With a length scale set, labels read in a human-friendly unit (nm/µm/mm/m)
    // chosen from the axis length; otherwise they show raw scene-coordinate
    // values with no unit. `to_display` converts a scene-coordinate value to the
    // chosen unit's number.
    let (to_display, unit, decimals) = match scene.length_scale_um() {
        Some(k) => {
            let (per_unit_um, label) = nice_length_unit(length * k);
            let to_display = k / per_unit_um;
            let dec = style.label_decimals.unwrap_or_else(|| auto_decimals(major_spacing * to_display));
            (to_display, Some(label), dec)
        }
        None => (1.0, None, style.label_decimals.unwrap_or_else(|| auto_decimals(major_spacing))),
    };
    let tick_style = ShapeStyle {
        fill: None,
        stroke: Some(Stroke::new(style.color, style.stroke_width)),
        opacity: 1.0,
        layer: style.layer,
        label: None,
    };
    let label_fill_style = ShapeStyle {
        fill: Some(style.label_color),
        stroke: None,
        opacity: 1.0,
        layer: style.layer,
        label: None,
    };

    // Ticks and labels. Step in major_spacing world units; stop once past
    // `length` (inclusive with a small epsilon for the endpoint).
    let mut s = 0.0_f32;
    let eps = major_spacing * 1e-4;
    while s <= length + eps {
        let base = origin + dir * s;
        let tip = base + perp * style.tick_length;
        ids.push(scene.add_shape(Shape {
            kind: ShapeKind::Line { points: vec![base, tip], closed: false },
            style: tick_style.clone(),
            visible: true,
        }));

        // Label sits one tick-length beyond the tick along `perp`.
        let label_pos = base + perp * (style.tick_length * 2.2);
        let text = label_with_unit((label_base + s) * to_display, decimals, unit);
        ids.push(scene.add_shape(Shape {
            kind: ShapeKind::Text { position: label_pos, text, anchor: Anchor::Center, rotation: 0.0, scale: crate::DEFAULT_TEXT_SCALE, font: None, weight: crate::DEFAULT_FONT_WEIGHT },
            style: label_fill_style.clone(),
            visible: true,
        }));

        s += major_spacing;
    }

    ids
}

/// Create a world-space scale bar at `center` with total length `length`.
///
/// The bar is horizontal (along +X), with serif caps at each end and a
/// numeric label (e.g. `"10 µm"`) placed below the bar. Returns the
/// [`ShapeId`]s of every primitive created.
pub fn create_scale_bar(
    scene: &mut Scene,
    center: Vec3,
    length: f32,
    style: &ScaleBarStyle,
) -> Vec<ShapeId> {
    if length <= 0.0 {
        return Vec::new();
    }
    let half = length * 0.5;
    let left = center - Vec3::new(half, 0.0, 0.0);
    let right = center + Vec3::new(half, 0.0, 0.0);
    let cap = Vec3::new(0.0, style.cap_length * 0.5, 0.0);

    let stroke = ShapeStyle {
        fill: None,
        stroke: Some(Stroke::new(style.color, style.stroke_width)),
        opacity: 1.0,
        layer: style.layer,
        label: None,
    };

    let mut ids = Vec::with_capacity(4);
    // Main bar.
    ids.push(scene.add_shape(Shape {
        kind: ShapeKind::Line { points: vec![left, right], closed: false },
        style: stroke.clone(),
        visible: true,
    }));
    // Left cap.
    ids.push(scene.add_shape(Shape {
        kind: ShapeKind::Line { points: vec![left - cap, left + cap], closed: false },
        style: stroke.clone(),
        visible: true,
    }));
    // Right cap.
    ids.push(scene.add_shape(Shape {
        kind: ShapeKind::Line { points: vec![right - cap, right + cap], closed: false },
        style: stroke,
        visible: true,
    }));

    // Label reads in a human-friendly unit (nm/µm/mm/m) when the scene has a
    // length scale, chosen from the bar's physical length.
    let (value, unit) = match scene.length_scale_um() {
        Some(k) => {
            let (per_unit_um, label) = nice_length_unit(length * k);
            (length * k / per_unit_um, Some(label))
        }
        None => (length, None),
    };
    let decimals = auto_decimals(value);
    let text = label_with_unit(value, decimals, unit);
    let label_pos = center - Vec3::new(0.0, style.label_offset, 0.0);
    ids.push(scene.add_shape(Shape {
        kind: ShapeKind::Text { position: label_pos, text, anchor: Anchor::Center, rotation: 0.0, scale: crate::DEFAULT_TEXT_SCALE, font: None, weight: crate::DEFAULT_FONT_WEIGHT },
        style: ShapeStyle {
            fill: Some(style.label_color),
            stroke: None,
            opacity: 1.0,
            layer: style.layer,
            label: None,
        },
        visible: true,
    }));

    ids
}

#[cfg(test)]
mod tests {
    #[test]
    fn gate_animations_end_at_rest_and_stay_within_amplitude() {
        use super::{gate_animation_scale, GateAnimation};
        for kind in [GateAnimation::None, GateAnimation::Grow, GateAnimation::Bounce, GateAnimation::Pulse] {
            assert!((gate_animation_scale(kind, 0.3, 1.0) - 1.0).abs() < 1e-5, "{kind:?}");
            for i in 0..=100 {
                let s = gate_animation_scale(kind, 0.3, i as f32 / 100.0);
                assert!((0.7 - 1e-5..=1.3 + 1e-5).contains(&s), "{kind:?} {s}");
            }
        }
    }

    use super::*;
    use crate::{AtomStyle, Color, Layer, Scene, Stroke, TrapKind, TrapStyle};
    use glam::Vec3;

    #[test]
    fn gate_outlines_have_expected_extent() {
        // Circle: `segments` points, all at the radius.
        let circle = gate_circle_outline(Vec3::ZERO, 1.0, 16);
        assert_eq!(circle.len(), 16);
        for p in &circle {
            assert!((p.truncate().length() - 1.0).abs() < 1e-4);
        }

        // Stadium (0,0)→(4,0), radius 1: x spans [-1, 5], y spans [-1, 1].
        let st = gate_stadium_outline(Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), 1.0, 24);
        let (mut minx, mut maxx, mut miny, mut maxy) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in &st {
            minx = minx.min(p.x);
            maxx = maxx.max(p.x);
            miny = miny.min(p.y);
            maxy = maxy.max(p.y);
        }
        assert!((minx + 1.0).abs() < 1e-3 && (maxx - 5.0).abs() < 1e-3, "x [{minx}, {maxx}]");
        assert!((miny + 1.0).abs() < 1e-3 && (maxy - 1.0).abs() < 1e-3, "y [{miny}, {maxy}]");
    }

    #[test]
    fn create_gate_shapes_are_dashed_overlays() {
        let mut scene = Scene::new();
        let style = GateStyle::default();
        let g1 = create_gate_1q(&mut scene, Vec3::ZERO, 0.5, &style);
        let g2 = create_gate_2q(&mut scene, Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), 0.4, &style);
        for id in [g1, g2] {
            let s = scene.shape(id).expect("gate shape");
            assert_eq!(s.style.layer, Layer::Overlay);
            assert!(s.style.stroke.is_some_and(|st| st.dash.is_some()));
            assert!(matches!(s.kind, ShapeKind::Line { closed: true, .. }));
        }
    }

    #[test]
    fn create_trap_grid_lays_out_lattice() {
        let mut scene = Scene::new();
        let ids = create_trap_grid(
            &mut scene, 4, 3, 2.0, Vec3::new(1.0, 1.0, 0.0),
            TrapKind::Static, TrapStyle::default(),
        );
        assert_eq!(ids.len(), 12);
        assert_eq!(scene.trap_count(), 12);
        // Row-major: first trap at origin, second one spacing along +x.
        assert_eq!(scene.trap(ids[0]).unwrap().position, Vec3::new(1.0, 1.0, 0.0));
        assert_eq!(scene.trap(ids[1]).unwrap().position, Vec3::new(3.0, 1.0, 0.0));
    }

    #[test]
    fn create_trap_tensor_grid_multiplies_intensities() {
        let mut scene = Scene::new();
        let grid = create_trap_tensor_grid(
            &mut scene, &[0.0, 1.0], &[0.0, 1.0, 2.0], &[2.0, 3.0], &[0.5, 1.0, 2.0],
            TrapKind::Static, TrapStyle::default(),
        );
        assert_eq!(grid.len(), 2); // columns
        assert_eq!(grid[0].len(), 3); // rows
        assert_eq!(scene.trap_count(), 6);
        // Column 1 (xi=3.0), row 2 (yi=2.0) → intensity 6.0.
        assert_eq!(scene.trap(grid[1][2]).unwrap().intensity, 6.0);
        assert_eq!(scene.trap(grid[0][0]).unwrap().kind, TrapKind::Static);
    }

    #[test]
    fn create_trap_array_correct_count() {
        let mut scene = Scene::new();
        let positions = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
        ];
        let ids = create_trap_array(&mut scene, &positions, TrapKind::Static, TrapStyle::default());
        assert_eq!(ids.len(), 5);
        assert_eq!(scene.trap_count(), 5);
    }

    #[test]
    fn create_zone_rect_background_layer() {
        let mut scene = Scene::new();
        let style = ShapeStyle {
            fill: Some(Color::BLUE.with_alpha(0.1)),
            stroke: None,
            opacity: 1.0,
            layer: Layer::Default, // overwritten to Background by create_zone
            label: None,
        };
        let id = create_zone_rect(
            &mut scene,
            Some("test zone"),
            Vec3::ZERO,
            Vec3::new(5.0, 5.0, 0.0),
            style,
        );
        let shape = scene.shape(id).unwrap();
        assert_eq!(shape.style.layer, Layer::Background);
        assert_eq!(shape.style.label.as_deref(), Some("test zone"));
    }

    #[test]
    fn create_grid_lines_correct_count() {
        let mut scene = Scene::new();
        let stroke = Stroke::new(Color::GRAY, 0.02);
        let ids = create_grid_lines(
            &mut scene,
            Vec3::ZERO,
            3,  // cols
            2,  // rows
            1.0,
            stroke,
        );
        // (cols+1) vertical + (rows+1) horizontal = 4 + 3 = 7
        assert_eq!(ids.len(), 7);
    }

    #[test]
    fn populate_random_all() {
        let mut scene = Scene::new();
        let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y];
        let traps = create_trap_array(&mut scene, &positions, TrapKind::Static, TrapStyle::default());

        let mut rng = || 0.0f64;
        let result = populate_random(&mut scene, &traps, 0.5, AtomStyle::default(), &mut rng);
        assert_eq!(result.len(), 3, "all traps should get atoms");
        assert_eq!(scene.atom_count(), 3);
    }

    #[test]
    fn populate_random_none() {
        let mut scene = Scene::new();
        let positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y];
        let traps = create_trap_array(&mut scene, &positions, TrapKind::Static, TrapStyle::default());

        let mut rng = || 1.0f64;
        let result = populate_random(&mut scene, &traps, 0.5, AtomStyle::default(), &mut rng);
        assert_eq!(result.len(), 0, "no traps should get atoms");
        assert_eq!(scene.atom_count(), 0);
    }

    #[test]
    fn auto_decimals_picks_spacing_dependent_precision() {
        assert_eq!(auto_decimals(5.0), 0);
        assert_eq!(auto_decimals(1.0), 0);
        assert_eq!(auto_decimals(0.5), 1);
        assert_eq!(auto_decimals(0.05), 2);
        assert_eq!(auto_decimals(0.005), 3);
    }

    #[test]
    fn format_value_strips_negative_zero() {
        assert_eq!(format_value(-0.0, 1), "0.0");
        assert_eq!(format_value(-0.0001, 2), "0.00");
        assert_eq!(format_value(1.234, 2), "1.23");
    }

    #[test]
    fn label_with_unit_respects_unit_option() {
        assert_eq!(label_with_unit(5.0, 0, None), "5");
        assert_eq!(label_with_unit(5.0, 0, Some("µm")), "5 µm");
        assert_eq!(label_with_unit(0.5, 1, Some("nm")), "0.5 nm");
    }

    #[test]
    fn create_axis_emits_line_plus_ticks_and_labels() {
        let mut scene = Scene::new();
        // 10-unit axis with ticks every 2 units: ticks at 0, 2, 4, 6, 8, 10.
        let ids = create_axis(
            &mut scene,
            Vec3::ZERO,
            Vec3::X,
            10.0,
            2.0,
            0.0,
            &AxisStyle::default(),
        );
        // 1 axis line + 6 ticks + 6 labels = 13.
        assert_eq!(ids.len(), 13);
        assert_eq!(scene.shape_count(), 13);
    }

    #[test]
    fn create_axis_invalid_input_returns_empty() {
        let mut scene = Scene::new();
        assert!(create_axis(&mut scene, Vec3::ZERO, Vec3::ZERO, 5.0, 1.0, 0.0, &AxisStyle::default()).is_empty());
        assert!(create_axis(&mut scene, Vec3::ZERO, Vec3::X, -1.0, 1.0, 0.0, &AxisStyle::default()).is_empty());
        assert!(create_axis(&mut scene, Vec3::ZERO, Vec3::X, 5.0, 0.0, 0.0, &AxisStyle::default()).is_empty());
        assert_eq!(scene.shape_count(), 0);
    }

    #[test]
    fn create_axis_uses_scene_length_scale() {
        let mut scene = Scene::new();
        scene.set_length_scale(1.0); // 1 µm per unit → labels read in µm
        let ids = create_axis(
            &mut scene,
            Vec3::ZERO,
            Vec3::X,
            2.0,
            1.0,
            0.0,
            &AxisStyle::default(),
        );
        // Find a text shape and check its content.
        let mut saw_unit_in_label = false;
        for id in &ids {
            if let Some(shape) = scene.shape(*id)
                && let ShapeKind::Text { text, .. } = &shape.kind
                    && text.contains("µm") {
                        saw_unit_in_label = true;
                        break;
                    }
        }
        assert!(saw_unit_in_label, "at least one label should carry the unit");
    }

    #[test]
    fn create_scale_bar_four_shapes_and_labelled() {
        let mut scene = Scene::new();
        scene.set_length_scale(1.0);
        let ids = create_scale_bar(&mut scene, Vec3::ZERO, 10.0, &ScaleBarStyle::default());
        // Bar + 2 caps + label = 4.
        assert_eq!(ids.len(), 4);
        let last = ids.last().copied().expect("label exists");
        if let Some(shape) = scene.shape(last)
            && let ShapeKind::Text { text, .. } = &shape.kind {
                assert!(text.contains("µm"));
                assert!(text.contains("10"));
                return;
            }
        panic!("last shape is not a Text label");
    }

    #[test]
    fn create_scale_bar_rejects_non_positive_length() {
        let mut scene = Scene::new();
        assert!(create_scale_bar(&mut scene, Vec3::ZERO, 0.0, &ScaleBarStyle::default()).is_empty());
        assert!(create_scale_bar(&mut scene, Vec3::ZERO, -1.0, &ScaleBarStyle::default()).is_empty());
        assert_eq!(scene.shape_count(), 0);
    }

    #[test]
    fn axis_labels_use_a_human_friendly_unit() {
        // 1 unit = 1 mm (1000 µm); a 10-unit axis with 1-unit ticks should read
        // in mm, e.g. "1 mm" — not "1000 µm".
        let mut scene = Scene::new();
        scene.set_length_scale(1000.0);
        let ids = create_axis(&mut scene, Vec3::ZERO, Vec3::X, 10.0, 1.0, 0.0, &AxisStyle::default());
        let labels: Vec<String> = ids
            .iter()
            .filter_map(|id| scene.shape(*id))
            .filter_map(|s| match &s.kind {
                ShapeKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(labels.iter().any(|l| l == "1 mm"), "expected a '1 mm' tick, got {labels:?}");
        assert!(labels.iter().all(|l| !l.contains("µm")), "should not fall back to µm: {labels:?}");
    }

    #[test]
    fn nice_length_unit_steps_by_thousands() {
        assert_eq!(nice_length_unit(0.5).1, "nm"); // 0.5 µm → 500 nm
        assert_eq!(nice_length_unit(10.0).1, "µm");
        assert_eq!(nice_length_unit(10_000.0).1, "mm"); // → 10 mm
        assert_eq!(nice_length_unit(2.0e6).1, "m"); // → 2 m
    }
}