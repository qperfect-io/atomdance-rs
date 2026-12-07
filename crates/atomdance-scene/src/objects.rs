// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! First-class standard scene elements — [`Axis`], [`ScaleBar`], [`Grid`] —
//! promoted from one-shot shape helpers to stored, editable, persisted objects.
//!
//! Each holds its **definition** (the parameters you'd pass the matching
//! `create_*` helper) plus the [`ShapeId`]s of the derived shapes it owns.
//! Editing the definition and calling [`SceneObject::regenerate`] rebuilds those
//! shapes. The shapes live in the scene's `shapes` map and round-trip with
//! stable keys, so no regeneration is needed on load — only after an edit.
//!
//! Store one with `scene.add_axis(...)` / `add_scale_bar` / `add_grid`, edit via
//! `scene.edit_axis(id, |a| …)` (rebuilds shapes), and drop with
//! `scene.remove_axis(id)` (removes the object and its backing shapes).

use glam::{Vec2, Vec3};

use crate::helpers::{
    create_axis, create_grid_lines, create_scale_bar, AxisStyle, GateStyle, ScaleBarStyle,
    WaypointStyle,
};
use crate::{Anchor, Color, Layer, Scene, Shape, ShapeId, ShapeKind, ShapeStyle, Stroke};

/// Shared behaviour for stored standard objects that own derived shapes.
pub trait SceneObject {
    /// The shapes this object owns; hidden from the free-form shape list and
    /// regenerated on edit.
    fn backing_shapes(&self) -> &[ShapeId];
    /// Rebuild the backing shapes from the current definition (call after
    /// changing any field). Removes the old shapes and re-adds fresh ones.
    fn regenerate(&mut self, scene: &mut Scene);
    /// A short label for the Outliner.
    fn label(&self) -> String;
}

pub use crate::generated_enums::AxisKind;

/// A measured axis (line + ticks + numeric labels), stored and editable.
///
/// Drawn from the bottom-left `origin` as a horizontal line, a vertical line,
/// or an L of both (see [`AxisKind`]). Labels report scaled world coordinates
/// by default; set `relative` to make `origin` read `0` instead.
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Axis {
    /// Bottom-left corner where the arms start.
    pub origin: Vec3,
    /// Which arms to draw.
    pub kind: AxisKind,
    /// +X extent (used by [`AxisKind::Horizontal`] and [`AxisKind::Corner`]).
    pub width: f32,
    /// +Y extent (used by [`AxisKind::Vertical`] and [`AxisKind::Corner`]).
    pub height: f32,
    /// Distance between labelled ticks, in world units.
    pub major_spacing: f32,
    /// `false` (default): labels read absolute scaled world coordinates.
    /// `true`: the origin reads `0` and labels count from there.
    pub relative: bool,
    /// Line, tick and label appearance.
    pub style: AxisStyle,
    shapes: Vec<ShapeId>,
}

impl Axis {
    /// Create and render an axis, returning the object (store it with
    /// [`Scene::add_axis`]).
    pub fn new(
        scene: &mut Scene,
        origin: Vec3,
        kind: AxisKind,
        width: f32,
        height: f32,
        major_spacing: f32,
        relative: bool,
        style: AxisStyle,
    ) -> Self {
        let mut axis = Self {
            origin,
            kind,
            width,
            height,
            major_spacing,
            relative,
            style,
            shapes: Vec::new(),
        };
        axis.regenerate(scene);
        axis
    }
}

impl SceneObject for Axis {
    fn backing_shapes(&self) -> &[ShapeId] {
        &self.shapes
    }
    fn regenerate(&mut self, scene: &mut Scene) {
        for &id in &self.shapes {
            scene.remove_shape(id);
        }
        let mut shapes = Vec::new();
        // Horizontal arm: +X, ticks below (style.tick_side); absolute labels read
        // the origin's world x.
        if matches!(self.kind, AxisKind::Horizontal | AxisKind::Corner) {
            let base = if self.relative { 0.0 } else { self.origin.x };
            shapes.extend(create_axis(
                scene, self.origin, Vec3::X, self.width, self.major_spacing, base, &self.style,
            ));
        }
        // Vertical arm: +Y, ticks to the left (flip tick_side so the L's arms
        // point outward); absolute labels read the origin's world y.
        if matches!(self.kind, AxisKind::Vertical | AxisKind::Corner) {
            let base = if self.relative { 0.0 } else { self.origin.y };
            let mut vstyle = self.style.clone();
            vstyle.tick_side = -self.style.tick_side;
            shapes.extend(create_axis(
                scene, self.origin, Vec3::Y, self.height, self.major_spacing, base, &vstyle,
            ));
        }
        self.shapes = shapes;
    }
    fn label(&self) -> String {
        match self.kind {
            AxisKind::Horizontal => "Axis (horizontal)".into(),
            AxisKind::Vertical => "Axis (vertical)".into(),
            AxisKind::Corner => "Axis (L)".into(),
        }
    }
}

/// A world-space scale bar (bar + caps + numeric label), stored and editable.
///
/// ```
/// use atomdance_scene::{ScaleBar, ScaleBarStyle, Scene};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// // A 5 µm bar centred below the array.
/// let bar = ScaleBar::new(&mut scene, Vec3::new(0.0, -3.0, 0.0), 5.0, ScaleBarStyle::default());
/// let id = scene.add_scale_bar(bar);
/// // Edit the definition; the backing shapes are rebuilt.
/// scene.edit_scale_bar(id, |b| b.length = 10.0);
/// assert_eq!(scene.scale_bar(id).unwrap().length, 10.0);
/// ```
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScaleBar {
    /// Centre of the bar.
    pub center: Vec3,
    /// Bar length in world units; the label shows this length.
    pub length: f32,
    /// Bar, cap and label appearance.
    pub style: ScaleBarStyle,
    shapes: Vec<ShapeId>,
}

impl ScaleBar {
    /// Create and render a scale bar, returning the object (store it with
    /// [`Scene::add_scale_bar`]).
    pub fn new(scene: &mut Scene, center: Vec3, length: f32, style: ScaleBarStyle) -> Self {
        let shapes = create_scale_bar(scene, center, length, &style);
        Self { center, length, style, shapes }
    }
}

impl SceneObject for ScaleBar {
    fn backing_shapes(&self) -> &[ShapeId] {
        &self.shapes
    }
    fn regenerate(&mut self, scene: &mut Scene) {
        for &id in &self.shapes {
            scene.remove_shape(id);
        }
        self.shapes = create_scale_bar(scene, self.center, self.length, &self.style);
    }
    fn label(&self) -> String {
        "Scale bar".into()
    }
}

/// A grid of overlay lines, stored and editable.
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Grid {
    /// Bottom-left corner of the grid.
    pub origin: Vec3,
    /// Number of cells along x.
    pub cols: usize,
    /// Number of cells along y.
    pub rows: usize,
    /// Cell size in world units.
    pub spacing: f32,
    /// Line appearance.
    pub stroke: Stroke,
    shapes: Vec<ShapeId>,
}

impl Grid {
    /// Create and render a grid of lines, returning the object (store it with
    /// [`Scene::add_grid`]).
    pub fn new(
        scene: &mut Scene,
        origin: Vec3,
        cols: usize,
        rows: usize,
        spacing: f32,
        stroke: Stroke,
    ) -> Self {
        let shapes = create_grid_lines(scene, origin, cols, rows, spacing, stroke);
        Self { origin, cols, rows, spacing, stroke, shapes }
    }
}

impl SceneObject for Grid {
    fn backing_shapes(&self) -> &[ShapeId] {
        &self.shapes
    }
    fn regenerate(&mut self, scene: &mut Scene) {
        for &id in &self.shapes {
            scene.remove_shape(id);
        }
        self.shapes = create_grid_lines(scene, self.origin, self.cols, self.rows, self.spacing, self.stroke);
    }
    fn label(&self) -> String {
        format!("Grid {}×{}", self.cols, self.rows)
    }
}

/// A **first-class AOD array** — a tensor product of x- and y-tones drawn as
/// derived spots, never decomposed into real [`Trap`](crate::Trap) entities.
///
/// The tones (`x_tones`, `y_tones`) are offsets from `anchor` along world x
/// and y. The array owns **no shapes**: the renderer draws one spot per crossing using the
/// same path as a dynamic tweezer (`style` is a [`TrapStyle`](crate::TrapStyle)), so spots look
/// identical to tweezer traps. `enabled` off → the array is dark.
///
/// `x_tones`/`y_tones`/`enabled` are the **base state**; AOD timeline ops
/// ([`SegmentKind::AodTurnOn`](crate::SegmentKind) etc.) evolve them over time,
/// so the live values reflect the playback cursor. Arrays are axis-aligned (the
/// tones run along world x/y).
///
/// ```
/// use atomdance_scene::{Aod, Scene, Sequence, TrapStyle};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// // Three x tones 1 µm apart and one y tone: three spots in a row.
/// let aod = scene.add_aod(Aod::grid(Vec3::ZERO, 3, 1, 1.0, TrapStyle::default()));
/// assert_eq!(scene.aod(aod).unwrap().spot_positions().len(), 3);
///
/// // Sweep every x tone 2 µm to the right over 0.5 time units.
/// let mut seq = Sequence::new(10.0);
/// seq.aod_sweep_x(aod, vec![2.0, 2.0, 2.0], 0.5);
/// scene.append(&seq).unwrap();
///
/// // Seeking evaluates the tones at that time.
/// scene.seek(0.5);
/// assert!((scene.aod(aod).unwrap().x_tones[0] - 2.0).abs() < 1e-4);
/// ```
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Aod {
    /// World position the tone offsets are measured from.
    pub anchor: Vec3,
    /// x-tone offsets from `anchor`, low to high.
    pub x_tones: Vec<f32>,
    /// y-tone offsets from `anchor`, low to high.
    pub y_tones: Vec<f32>,
    /// Whether the array is on (instantiated) or off (dark). Driven by the
    /// AOD channel's turn-on/turn-off ops over the timeline.
    pub enabled: bool,
    /// Whether the spots are drawn (independent of `enabled`, like a trap's
    /// `visible`). Driven by the Visibility channel.
    #[cfg_attr(feature = "serde", serde(default = "aod_default_visible"))]
    pub visible: bool,
    /// Spot appearance — resolved through the theme exactly like a tweezer trap.
    pub style: crate::TrapStyle,
    /// Draw a faint line across the view along each tone while the array is
    /// on, in the spot colour. Off by default.
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::since::<9, _, _>"))]
    pub tone_lines: bool,
}

#[cfg(feature = "serde")]
fn aod_default_visible() -> bool {
    true
}

impl Aod {
    /// Create an AOD with the given tone offsets. Spots are drawn as dynamic
    /// tweezers styled by `style`. Store it with
    /// [`Scene::add_aod`](crate::Scene::add_aod).
    pub fn new(anchor: Vec3, x_tones: Vec<f32>, y_tones: Vec<f32>, style: crate::TrapStyle) -> Self {
        Self { anchor, x_tones, y_tones, enabled: true, visible: true, style, tone_lines: false }
    }

    /// The tone lines clipped to the box `lo..hi`: a vertical line per x tone
    /// and a horizontal line per y tone, on the background layer. Renderers
    /// call this with their view extent when [`tone_lines`](Self::tone_lines)
    /// is set.
    ///
    /// ```
    /// use atomdance_scene::{Aod, Color, TrapStyle};
    /// use glam::{Vec2, Vec3};
    ///
    /// let aod = Aod::grid(Vec3::ZERO, 3, 2, 1.0, TrapStyle::default());
    /// let lines = aod.tone_line_shapes(Vec2::splat(-10.0), Vec2::splat(10.0), Color::WHITE, 0.05);
    /// assert_eq!(lines.len(), 3 + 2);
    /// ```
    pub fn tone_line_shapes(&self, lo: Vec2, hi: Vec2, color: Color, width: f32) -> Vec<Shape> {
        let a = self.anchor;
        let vertical = self.x_tones.iter().map(|x| [Vec3::new(a.x + x, lo.y, a.z), Vec3::new(a.x + x, hi.y, a.z)]);
        let horizontal = self.y_tones.iter().map(|y| [Vec3::new(lo.x, a.y + y, a.z), Vec3::new(hi.x, a.y + y, a.z)]);
        let style = ShapeStyle {
            fill: None,
            stroke: Some(Stroke::new(color, width)),
            opacity: 1.0,
            layer: Layer::Background,
            label: None,
        };
        vertical
            .chain(horizontal)
            .map(|[p, q]| Shape::line(vec![p, q], style.clone()))
            .collect()
    }

    /// Create an AOD as a regular `cols × rows` grid with `spacing`.
    pub fn grid(anchor: Vec3, cols: usize, rows: usize, spacing: f32, style: crate::TrapStyle) -> Self {
        let x_tones = (0..cols.max(1)).map(|c| c as f32 * spacing).collect();
        let y_tones = (0..rows.max(1)).map(|r| r as f32 * spacing).collect();
        Self::new(anchor, x_tones, y_tones, style)
    }

    /// World positions of every tone crossing (column-major: `for x { for y }`).
    pub fn spot_positions(&self) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(self.x_tones.len() * self.y_tones.len());
        for &xi in &self.x_tones {
            for &yj in &self.y_tones {
                out.push(Vec3::new(self.anchor.x + xi, self.anchor.y + yj, self.anchor.z));
            }
        }
        out
    }
}

impl SceneObject for Aod {
    // The AOD owns no shapes — its spots are drawn directly by the renderer from
    // the (timeline-evaluated) tone state, so there is nothing to back or rebuild.
    fn backing_shapes(&self) -> &[ShapeId] {
        &[]
    }
    fn regenerate(&mut self, _scene: &mut Scene) {}
    fn label(&self) -> String {
        format!("AOD {}×{}", self.x_tones.len(), self.y_tones.len())
    }
}

/// A **gate type** in the machine's gate set (e.g. `CZ`, `RY`, `RZ`).
///
/// A `Gate` is static configuration — a name and an overlay [`GateStyle`]. It
/// owns **no shapes**: gate *applications* are timeline events
/// ([`SegmentKind::GateFire`](crate::SegmentKind)) on the gate's own track
/// ([`TrackId::Gate`](crate::TrackId)), each carrying the groups of traps (or
/// atoms) lit simultaneously. While a fire is active, playback derives a dashed
/// overlay enclosing each group's live positions (circle for a singleton, stadium
/// for a pair, bounding circle for larger groups) plus an optional zone
/// illumination — so one track per gate type covers any number of targets.
///
/// ```
/// use atomdance_scene::{Gate, Scene, Sequence, Trap, TrapKind};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let a = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
/// let b = scene.add_trap(Trap::new(Vec3::X, TrapKind::Static));
/// let cz = scene.add_gate(Gate::new("CZ"));
///
/// // Fire CZ on the pair (a, b) for 0.2 time units.
/// let mut seq = Sequence::new(10.0);
/// seq.gate(cz, vec![vec![a, b]], 0.2);
/// scene.append(&seq).unwrap();
///
/// // While the fire is active, playback derives its overlay.
/// scene.seek(0.1);
/// assert!(!scene.gate_overlays().is_empty());
/// ```
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Gate {
    /// Short gate name, shown on overlays and in the outliner (`"CZ"`, `"RY"`).
    pub name: String,
    /// Overlay appearance (color, dash, width). Distinguishes same-shape gates
    /// such as RY vs RZ by colour.
    pub style: GateStyle,
}

impl Gate {
    /// Define a gate type with the default overlay style.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), style: GateStyle::default() }
    }

    /// Define a gate type with an explicit overlay style.
    pub fn styled(name: impl Into<String>, style: GateStyle) -> Self {
        Self { name: name.into(), style }
    }
}

impl SceneObject for Gate {
    // No backing shapes: overlays are derived per-frame from active fires.
    fn backing_shapes(&self) -> &[ShapeId] {
        &[]
    }
    fn regenerate(&mut self, _scene: &mut Scene) {}
    fn label(&self) -> String {
        format!("Gate {}", self.name)
    }
}

/// A named atom style — a role such as "data", "ancilla" or "reservoir".
///
/// Give atoms a role with [`Scene::set_atom_role`](crate::Scene::set_atom_role);
/// they then take every style field the role sets, unless the atom overrides
/// that field itself. Fields neither sets come from the theme. Editing the role
/// restyles all its atoms at once.
///
/// ```
/// use atomdance_scene::{Atom, AtomStyle, Color, Role, Scene};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let ancilla = scene.add_role(Role::new(
///     "ancilla",
///     AtomStyle { color: Some(Color::rgb(1.0, 0.6, 0.2)), radius: Some(0.2), ..Default::default() },
/// ));
/// let a = scene.add_atom(Atom::new(Vec3::ZERO));
/// scene.set_atom_role(a, Some(ancilla));
/// assert_eq!(scene.resolve_atom_style(scene.atom(a).unwrap()).radius, 0.2);
///
/// // Restyle every ancilla at once.
/// scene.edit_role(ancilla, |r| r.style.radius = Some(0.3));
/// assert_eq!(scene.resolve_atom_style(scene.atom(a).unwrap()).radius, 0.3);
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Role {
    /// Role name, shown in the outliner.
    pub name: String,
    /// Style fields the role sets; `None` fields fall through to the theme.
    pub style: crate::AtomStyle,
}

impl Role {
    /// A role called `name` with `style`. Store it with
    /// [`Scene::add_role`](crate::Scene::add_role).
    pub fn new(name: impl Into<String>, style: crate::AtomStyle) -> Self {
        Self { name: name.into(), style }
    }
}

impl SceneObject for Role {
    // A style, not a drawn object.
    fn backing_shapes(&self) -> &[ShapeId] {
        &[]
    }
    fn regenerate(&mut self, _scene: &mut Scene) {}
    fn label(&self) -> String {
        format!("Role {}", self.name)
    }
}

/// One member of a [`Group`] — an atom, a trap/tweezer, or a nested group.
///
/// Nesting is just a member that happens to be a group: there is no separate
/// sub-group API. Moving the parent carries the child (and the child's own
/// members) through the same recursive carry as a tweezer carries its atom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GroupMember {
    /// An atom.
    Atom(crate::AtomId),
    /// A trap or tweezer.
    Trap(crate::TrapId),
    /// A nested group.
    Group(crate::GroupId),
}

/// A **group**: an explicit set of entities that move together and forward
/// commands to their members.
///
/// A group is the complement of an [`Aod`]: where an AOD draws identity-less
/// spots, a group's members are first-class entities that keep their own ids,
/// their own motion, and can themselves be carried by other carriers. Moving a
/// group is a single op on its own track ([`TrackId::Group`](crate::TrackId));
/// every member rides it via the same bind/carry mechanism a tweezer uses to
/// carry an atom (see [`Carrier::Group`](crate::Carrier)), so editing the
/// group's move updates all members with no baked parallel moves.
///
/// The group owns no shapes and has no position of its own — it is anchored to
/// one member (an editor draws a small × there). `members` is the structural
/// membership shown in the outliner; the binding markers that realise carry are
/// stamped lazily on the first group move.
///
/// An entity belongs to at most one group at a time (the bind channel is
/// single-valued); reassigning it to another group is just removing it from one
/// and adding it to the other. Cycles (a group containing itself, directly or
/// transitively) are rejected when adding a member.
///
/// ```
/// use atomdance_scene::{Atom, GroupMember, Scene};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let a = scene.add_atom(Atom::new(Vec3::ZERO));
/// let b = scene.add_atom(Atom::new(Vec3::X));
/// let pair = scene.create_group(vec![GroupMember::Atom(a), GroupMember::Atom(b)]).unwrap();
///
/// // One move on the group carries both atoms 3 µm up.
/// scene.move_group_in(pair, Vec3::new(0.0, 3.0, 0.0), 1.0);
/// scene.seek(1.0);
/// assert!((scene.atom(b).unwrap().position - Vec3::new(1.0, 3.0, 0.0)).length() < 1e-3);
/// ```
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Group {
    /// Structural membership. The `anchor` must be one of these.
    pub members: Vec<GroupMember>,
    /// The member the group is anchored to (where an editor draws the ×).
    pub anchor: GroupMember,
    /// Optional outliner name; falls back to a generated label.
    pub label: Option<String>,
    /// Whether the group node is shown in the outliner (does not hide members).
    pub visible: bool,
}

impl Group {
    /// Create a group over `members`, anchored to the first. `members` must be
    /// non-empty; store it with [`Scene::add_group`](crate::Scene::add_group)
    /// (or build and validate in one step with
    /// [`Scene::create_group`](crate::Scene::create_group)).
    pub fn new(members: Vec<GroupMember>) -> Self {
        debug_assert!(!members.is_empty(), "a group needs at least one member to anchor to");
        let anchor = members.first().copied().unwrap_or(GroupMember::Group(crate::GroupId::default()));
        Self { members, anchor, label: None, visible: true }
    }
}

impl SceneObject for Group {
    // A group owns no shapes: members are real entities drawn on their own, and
    // the anchor marker is an editor affordance, not part of the rendered scene.
    fn backing_shapes(&self) -> &[ShapeId] {
        &[]
    }
    fn regenerate(&mut self, _scene: &mut Scene) {}
    fn label(&self) -> String {
        self.label.clone().unwrap_or_else(|| format!("Group ({} members)", self.members.len()))
    }
}

/// A **waypoint**: a labelled point of interest, drawn as a small dot with an
/// optional text label beside it.
///
/// Unlike a [`Trap`](crate::Trap) it is pure annotation — it marks a location
/// (a legal move stop, a named site) without instantiating a tweezer. The marker
/// is drawn by the renderer directly from `style` (anti-aliased, via the same
/// SDF path as atom/trap markers); only the optional label is a backing shape.
/// Editors also surface the `label` on demand (e.g. hold Alt to name elements).
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Waypoint {
    /// Position of the dot.
    pub position: Vec3,
    /// Optional name, shown in the outliner and beside the dot when drawn.
    pub label: Option<String>,
    /// Draw the label text next to the dot. Independent of an editor's
    /// hold-to-reveal overlay, which always shows the name.
    pub show_label: bool,
    /// Dot and label appearance.
    pub style: WaypointStyle,
    shapes: Vec<ShapeId>,
}

impl Waypoint {
    /// Create a waypoint at `position` with an optional `label`. The label is
    /// drawn beside the dot; pass `None` for a bare dot. Store it with
    /// [`Scene::add_waypoint`](crate::Scene::add_waypoint).
    ///
    /// ```
    /// # use atomdance_scene::{Scene, Waypoint};
    /// # use glam::Vec3;
    /// let mut scene = Scene::new();
    /// let wp = Waypoint::new(&mut scene, Vec3::new(2.0, 1.0, 0.0), Some("A"));
    /// scene.add_waypoint(wp);
    /// ```
    pub fn new(scene: &mut Scene, position: Vec3, label: Option<impl Into<String>>) -> Self {
        let label = label.map(Into::into);
        let show_label = label.is_some();
        let mut wp = Self { position, label, show_label, style: WaypointStyle::default(), shapes: Vec::new() };
        wp.regenerate(scene);
        wp
    }
}

impl SceneObject for Waypoint {
    fn backing_shapes(&self) -> &[ShapeId] {
        &self.shapes
    }
    fn regenerate(&mut self, scene: &mut Scene) {
        for &id in &self.shapes {
            scene.remove_shape(id);
        }
        // The marker dot is drawn by the renderer via the anti-aliased SDF
        // circle pipeline (see `RenderData::extract`) / as a vector polygon in
        // SVG — not as a backing shape. Only the label lives as a shape here.
        let mut shapes = Vec::with_capacity(1);
        // The label, when requested and non-empty.
        if self.show_label
            && let Some(text) = self.label.as_ref().filter(|t| !t.trim().is_empty()) {
                let pos = self.position - Vec3::new(0.0, self.style.label_offset, 0.0);
                shapes.push(scene.add_shape(Shape {
                    kind: ShapeKind::Text {
                        position: pos,
                        text: text.clone(),
                        anchor: Anchor::Center,
                        rotation: 0.0,
                        scale: self.style.label_scale,
                        font: None,
                        weight: crate::DEFAULT_FONT_WEIGHT,
                    },
                    style: ShapeStyle {
                        fill: Some(self.style.label_color),
                        stroke: None,
                        opacity: 1.0,
                        layer: self.style.layer,
                        label: None,
                    },
                    visible: true,
                }));
            }
        self.shapes = shapes;
    }
    fn label(&self) -> String {
        match self.label.as_ref().filter(|t| !t.trim().is_empty()) {
            Some(t) => format!("Waypoint {t}"),
            None => "Waypoint".into(),
        }
    }
}
