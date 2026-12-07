// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use glam::{Vec2, Vec3};
use slotmap::new_key_type;

use crate::{Anchor, Border, Color, EntityLabel, Layer, MarkerShape, Stroke};

new_key_type! {
    /// Handle to a trap entity in the scene.
    pub struct TrapId;
    /// Handle to an atom entity in the scene.
    pub struct AtomId;
    /// Handle to a shape entity in the scene.
    pub struct ShapeId;
    /// Symbolic handle to an atom that a [`Sequence`](crate::Sequence) will
    /// spawn at play time. Stable across seeks; resolved to a real
    /// [`AtomId`] by the timeline playback layer.
    pub struct SeqAtomId;
    /// Symbolic handle to a trap spawned by a sequence.
    pub struct SeqTrapId;
    /// Symbolic handle to a shape spawned by a sequence.
    pub struct SeqShapeId;
    /// Handle to a [`Zone`](crate::Zone) stored in the scene.
    pub struct ZoneId;
    /// Handle to an [`Axis`](crate::Axis) object stored in the scene.
    pub struct AxisId;
    /// Handle to a [`ScaleBar`](crate::ScaleBar) object stored in the scene.
    pub struct ScaleBarId;
    /// Handle to a [`Grid`](crate::Grid) object stored in the scene.
    pub struct GridId;
    /// Handle to an [`Aod`](crate::Aod) array object stored in the scene.
    pub struct AodId;
    /// Handle to a [`Gate`](crate::Gate) type stored in the scene.
    pub struct GateId;
    /// Handle to a [`Group`](crate::Group) stored in the scene.
    pub struct GroupId;
    /// Handle to a [`Waypoint`](crate::Waypoint) stored in the scene.
    pub struct WaypointId;
    /// Handle to a [`Role`](crate::Role) — a named atom style — stored in the scene.
    pub struct RoleId;
}

/// Reference to an atom — either one the scene owns (created via
/// [`Scene::add_atom`](crate::Scene::add_atom)) or one a sequence will spawn.
///
/// Instruction and timeline entries accept either variant; the playback layer
/// resolves [`AtomRef::Seq`] to a live [`AtomId`] through the scene's
/// `live_seq_atoms` map while the entity is spawned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AtomRef {
    /// A atom the scene owns, added with `Scene::add_atom`.
    Scene(AtomId),
    /// A atom a sequence spawns at play time.
    Seq(SeqAtomId),
}

impl From<AtomId> for AtomRef {
    fn from(id: AtomId) -> Self { AtomRef::Scene(id) }
}
impl From<SeqAtomId> for AtomRef {
    fn from(id: SeqAtomId) -> Self { AtomRef::Seq(id) }
}

/// Reference to a trap — scene-owned or sequence-spawned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TrapRef {
    /// A trap the scene owns, added with `Scene::add_trap`.
    Scene(TrapId),
    /// A trap a sequence spawns at play time.
    Seq(SeqTrapId),
}

impl From<TrapId> for TrapRef {
    fn from(id: TrapId) -> Self { TrapRef::Scene(id) }
}
impl From<SeqTrapId> for TrapRef {
    fn from(id: SeqTrapId) -> Self { TrapRef::Seq(id) }
}

/// Reference to a shape — scene-owned or sequence-spawned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ShapeRef {
    /// A shape the scene owns, added with `Scene::add_shape`.
    Scene(ShapeId),
    /// A shape a sequence spawns at play time.
    Seq(SeqShapeId),
}

impl From<ShapeId> for ShapeRef {
    fn from(id: ShapeId) -> Self { ShapeRef::Scene(id) }
}
impl From<SeqShapeId> for ShapeRef {
    fn from(id: SeqShapeId) -> Self { ShapeRef::Seq(id) }
}

/// Cross-type entity reference used by [`Instruction`](crate::sequence::Instruction)
/// variants that operate on any entity kind (e.g. `Despawn`, visibility events).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AnyRef {
    /// An atom.
    Atom(AtomRef),
    /// A trap.
    Trap(TrapRef),
    /// A shape.
    Shape(ShapeRef),
}

impl From<AtomRef> for AnyRef {
    fn from(r: AtomRef) -> Self { AnyRef::Atom(r) }
}
impl From<TrapRef> for AnyRef {
    fn from(r: TrapRef) -> Self { AnyRef::Trap(r) }
}
impl From<ShapeRef> for AnyRef {
    fn from(r: ShapeRef) -> Self { AnyRef::Shape(r) }
}
impl From<AtomId> for AnyRef {
    fn from(id: AtomId) -> Self { AnyRef::Atom(AtomRef::Scene(id)) }
}
impl From<TrapId> for AnyRef {
    fn from(id: TrapId) -> Self { AnyRef::Trap(TrapRef::Scene(id)) }
}
impl From<ShapeId> for AnyRef {
    fn from(id: ShapeId) -> Self { AnyRef::Shape(ShapeRef::Scene(id)) }
}
impl From<SeqAtomId> for AnyRef {
    fn from(id: SeqAtomId) -> Self { AnyRef::Atom(AtomRef::Seq(id)) }
}
impl From<SeqTrapId> for AnyRef {
    fn from(id: SeqTrapId) -> Self { AnyRef::Trap(TrapRef::Seq(id)) }
}
impl From<SeqShapeId> for AnyRef {
    fn from(id: SeqShapeId) -> Self { AnyRef::Shape(ShapeRef::Seq(id)) }
}

// Trap

/// A trap site — an optical potential where an atom can be held.
///
/// A [`TrapKind::Static`] trap is a fixed lattice site; a
/// [`TrapKind::Dynamic`] trap is a movable tweezer. The scene does not link
/// atoms to traps: to move an atom with a tweezer, bind it (see
/// [`Carrier`](crate::Carrier)).
///
/// ```
/// use atomdance_scene::{Color, Scene, Trap, TrapKind, TrapStyle};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// // A lattice site drawn in the theme's trap style.
/// let site = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
/// // A tweezer with an explicit colour; the other style fields follow the theme.
/// let tweezer = scene.add_trap(Trap::new(Vec3::new(2.0, 0.0, 0.0), TrapKind::Dynamic)
///     .with_style(TrapStyle { color: Some(Color::ORANGE), ..TrapStyle::default() }));
/// assert_eq!(scene.trap(tweezer).unwrap().kind, TrapKind::Dynamic);
/// # let _ = site;
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Trap {
    /// Position in world units.
    pub position: Vec3,
    /// Brightness factor multiplied into the drawn opacity (1 = full).
    pub intensity: f32,
    /// Static lattice site or movable tweezer.
    pub kind: TrapKind,
    /// Appearance; unset fields come from the theme.
    pub style: TrapStyle,
    /// Whether the trap is drawn.
    pub visible: bool,
}

// `TrapKind` is generated from `atomdance-rs/enums.toml`. Regenerate with
// `cargo xtask gen-enums` after editing the manifest.
pub use crate::generated_enums::TrapKind;

/// Visual appearance of a trap.
///
/// Every theme-derivable field is `Option<T>`: `None` means "resolve from the
/// scene's active theme", `Some(x)` means "this value is explicitly overridden
/// and won't follow the theme". Use [`TrapStyle::resolve`] (or
/// [`Scene::resolve_trap_style`](crate::Scene::resolve_trap_style)) to obtain
/// concrete values for rendering.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TrapStyle {
    /// Marker colour.
    pub color: Option<Color>,
    /// Marker radius in world units.
    pub radius: Option<f32>,
    /// Marker glyph.
    pub shape: Option<MarkerShape>,
    /// Marker opacity.
    pub opacity: Option<f32>,
    /// Text label. Not theme-derived: `None` means no label.
    pub label: Option<EntityLabel>,
    /// Ring width as a fraction of the marker radius (0 draws a filled
    /// disc, 1 a solid marker in the ring colour).
    pub stroke_width: Option<f32>,
    /// Gaussian glow sigma (0 = flat circle/ring, >0 = gaussian spot).
    pub glow: Option<f32>,
    /// Bounding-quad expansion factor when glow is active.
    pub glow_radius: Option<f32>,
    /// Core brightness shift in glow mode (0 = flat diffuse, ~0.4 = bright ball-like).
    pub glow_core: Option<f32>,
}

/// Concrete, fully-resolved [`TrapStyle`] produced by
/// [`TrapStyle::resolve`] against a [`Theme`](crate::Theme). Every field holds
/// the effective value used by the renderer — theme default for any override
/// left as `None`, the override itself otherwise.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ResolvedTrapStyle {
    /// Marker colour.
    pub color: Color,
    /// Marker radius in world units.
    pub radius: f32,
    /// Marker glyph.
    pub shape: MarkerShape,
    /// Marker opacity.
    pub opacity: f32,
    /// Text label, if any.
    pub label: Option<EntityLabel>,
    /// Ring width as a fraction of the marker radius (0 draws a filled
    /// disc, 1 a solid marker in the ring colour).
    pub stroke_width: f32,
    /// Gaussian glow sigma (0 = flat marker).
    pub glow: f32,
    /// Bounding-quad expansion factor when glow is active.
    pub glow_radius: f32,
    /// Core brightness shift in glow mode.
    pub glow_core: f32,
}

impl TrapStyle {
    /// Resolve all theme-derivable fields against `theme` for the given
    /// `kind`, yielding a [`ResolvedTrapStyle`] with no `None`s. Static traps
    /// fall back to [`Theme::trap_style`](crate::Theme::trap_style); dynamic
    /// tweezers to [`Theme::tweezer_style`](crate::Theme::tweezer_style).
    pub fn resolve(&self, theme: &crate::Theme, kind: TrapKind) -> ResolvedTrapStyle {
        let base = match kind {
            TrapKind::Static => theme.trap_style(),
            TrapKind::Dynamic => theme.tweezer_style(),
        };
        ResolvedTrapStyle {
            color: self.color.unwrap_or(base.color),
            radius: self.radius.unwrap_or(base.radius),
            shape: self.shape.unwrap_or(base.shape),
            opacity: self.opacity.unwrap_or(base.opacity),
            label: self.label.clone(),
            stroke_width: self.stroke_width.unwrap_or(base.stroke_width),
            glow: self.glow.unwrap_or(base.glow),
            glow_radius: self.glow_radius.unwrap_or(base.glow_radius),
            glow_core: self.glow_core.unwrap_or(base.glow_core),
        }
    }
}

impl Trap {
    /// A visible trap at `position` with full intensity and theme style.
    pub fn new(position: Vec3, kind: TrapKind) -> Self {
        Self {
            position,
            intensity: 1.0,
            kind,
            style: TrapStyle::default(),
            visible: true,
        }
    }

    /// Set the style.
    pub fn with_style(mut self, style: TrapStyle) -> Self {
        self.style = style;
        self
    }
}

// Atom

/// A particle that occupies a trap or is in transit.
///
/// An atom has no link to a trap; it is drawn where its position says.
///
/// ```
/// use atomdance_scene::{Atom, AtomStyle, Color, Scene};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// // Theme-styled atom at the origin.
/// let a = scene.add_atom(Atom::new(Vec3::ZERO));
/// // A larger orange atom: only the fields set here override the theme.
/// let b = scene.add_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)).with_style(AtomStyle {
///     color: Some(Color::ORANGE),
///     radius: Some(0.25),
///     ..AtomStyle::default()
/// }));
/// assert_eq!(scene.atom(b).unwrap().style.radius, Some(0.25));
/// # let _ = a;
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Atom {
    /// Position in world units.
    pub position: Vec3,
    /// Appearance; unset fields come from the role, then the theme.
    pub style: AtomStyle,
    /// Whether the atom is drawn.
    pub visible: bool,
    /// Named style the atom takes its look from, under its own overrides. See
    /// [`Role`](crate::Role).
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4"))]
    pub role: Option<RoleId>,
}

/// Visual appearance of an atom.
///
/// Every theme-derivable field is `Option<T>`: `None` means "resolve from the
/// scene's active theme", `Some(x)` means "this value is explicitly overridden
/// and won't follow the theme". Use [`AtomStyle::resolve`] (or
/// [`Scene::resolve_atom_style`](crate::Scene::resolve_atom_style)) to obtain
/// concrete values for rendering.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AtomStyle {
    /// Fill colour.
    pub color: Option<Color>,
    /// Radius in world units.
    pub radius: Option<f32>,
    /// Marker glyph.
    pub shape: Option<MarkerShape>,
    /// Opacity.
    pub opacity: Option<f32>,
    /// Text label. Not theme-derived: `None` falls back to the atom's
    /// [`Role`](crate::Role), and means no label if the role sets none.
    pub label: Option<EntityLabel>,
    /// Outline. Not theme-derived: `None` falls back to the atom's
    /// [`Role`](crate::Role), and means no border if the role sets none.
    pub border: Option<Border>,
    /// Gaussian glow sigma (0 = flat filled circle, >0 = gaussian spot).
    pub glow: Option<f32>,
    /// Bounding-quad expansion factor when glow is active.
    pub glow_radius: Option<f32>,
    /// Core brightness shift in glow mode (0 = flat diffuse, ~0.4 = bright ball-like).
    pub glow_core: Option<f32>,
    /// Relative fluorescence brightness in CCD draw mode (1.0 = full theme
    /// brightness). Lets a dim/lost/partially-pumped atom render fainter in a
    /// CCD image. `None` = theme default (1.0). Ignored in schematic mode.
    pub emission: Option<f32>,
}

/// Concrete, fully-resolved [`AtomStyle`] produced by
/// [`AtomStyle::resolve`] against a [`Theme`](crate::Theme). Every field holds
/// the effective value used by the renderer — theme default for any override
/// left as `None`, the override itself otherwise.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ResolvedAtomStyle {
    /// Fill colour.
    pub color: Color,
    /// Radius in world units.
    pub radius: f32,
    /// Marker glyph.
    pub shape: MarkerShape,
    /// Opacity.
    pub opacity: f32,
    /// Text label, if any.
    pub label: Option<EntityLabel>,
    /// Outline, if any.
    pub border: Option<Border>,
    /// Gaussian glow sigma (0 = flat disc).
    pub glow: f32,
    /// Bounding-quad expansion factor when glow is active.
    pub glow_radius: f32,
    /// Core brightness shift in glow mode.
    pub glow_core: f32,
    /// Relative fluorescence brightness in CCD draw mode.
    pub emission: f32,
}

impl AtomStyle {
    /// Fill every unset field of `self` from `fallback`: the fields `self`
    /// sets win, the rest come from `fallback`.
    pub fn or(&self, fallback: &AtomStyle) -> AtomStyle {
        AtomStyle {
            color: self.color.or(fallback.color),
            radius: self.radius.or(fallback.radius),
            shape: self.shape.or(fallback.shape),
            opacity: self.opacity.or(fallback.opacity),
            label: self.label.clone().or_else(|| fallback.label.clone()),
            border: self.border.or(fallback.border),
            glow: self.glow.or(fallback.glow),
            glow_radius: self.glow_radius.or(fallback.glow_radius),
            glow_core: self.glow_core.or(fallback.glow_core),
            emission: self.emission.or(fallback.emission),
        }
    }

    /// Resolve all theme-derivable fields against `theme`, yielding a
    /// [`ResolvedAtomStyle`] with no `None`s.
    pub fn resolve(&self, theme: &crate::Theme) -> ResolvedAtomStyle {
        let base = theme.atom_style();
        ResolvedAtomStyle {
            color: self.color.unwrap_or(base.color),
            radius: self.radius.unwrap_or(base.radius),
            shape: self.shape.unwrap_or(base.shape),
            opacity: self.opacity.unwrap_or(base.opacity),
            label: self.label.clone(),
            border: self.border,
            glow: self.glow.unwrap_or(base.glow),
            glow_radius: self.glow_radius.unwrap_or(base.glow_radius),
            glow_core: self.glow_core.unwrap_or(base.glow_core),
            emission: self.emission.unwrap_or(base.emission),
        }
    }
}

impl Atom {
    /// A visible atom at `position` with theme style and no role.
    pub fn new(position: Vec3) -> Self {
        Self {
            position,
            style: AtomStyle::default(),
            visible: true,
            role: None,
        }
    }

    /// Set the style.
    pub fn with_style(mut self, style: AtomStyle) -> Self {
        self.style = style;
        self
    }
}

// Shape

/// Geometric overlay for annotation — zones, interaction radii, labels, arrows.
///
/// ```
/// use atomdance_scene::{Color, Layer, Scene, Shape, ShapeStyle, Stroke};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// // A translucent box behind the atoms.
/// scene.add_shape(Shape::rect(
///     Vec3::new(-1.0, -1.0, 0.0),
///     Vec3::new(4.0, 1.0, 0.0),
///     ShapeStyle::filled(Color::BLUE.with_alpha(0.2)).with_layer(Layer::Background),
/// ));
/// // A white circle outline on top of them.
/// scene.add_shape(Shape::circle(
///     Vec3::ZERO,
///     0.8,
///     ShapeStyle::stroked(Stroke::new(Color::WHITE, 0.05)).with_layer(Layer::Foreground),
/// ));
/// assert_eq!(scene.shape_count(), 2);
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Shape {
    /// Geometry.
    pub kind: ShapeKind,
    /// Fill, stroke, opacity and layer.
    pub style: ShapeStyle,
    /// Whether the shape is drawn.
    pub visible: bool,
}

/// Default text height in world units, used when a [`ShapeKind::Text`]
/// scale is unspecified (e.g. deserialised from a pre-`scale` snapshot).
pub const DEFAULT_TEXT_SCALE: f32 = 0.4;

// Only referenced by the serde `default` attribute below.
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
fn default_text_scale() -> f32 {
    DEFAULT_TEXT_SCALE
}

/// Regular text weight, the default for [`ShapeKind::Text`].
pub const DEFAULT_FONT_WEIGHT: u16 = 400;

#[cfg_attr(not(feature = "serde"), allow(dead_code))]
fn default_font_weight() -> u16 {
    DEFAULT_FONT_WEIGHT
}

/// Geometry variant for a shape entity.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ShapeKind {
    /// Axis-aligned rectangle. `corner_radius` rounds the corners, in world
    /// units; 0 gives square corners. It is capped at half the shorter side.
    Rect {
        /// Lower-left corner.
        min: Vec3,
        /// Upper-right corner.
        max: Vec3,
        /// Corner rounding radius in world units.
        #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::since::<9, _, _>"))]
        corner_radius: f32,
    },
    /// Circle.
    Circle {
        /// Centre.
        center: Vec3,
        /// Radius in world units.
        radius: f32,
    },
    /// Closed polygon through `vertices`.
    Polygon {
        /// Corner points, in order.
        vertices: Vec<Vec3>,
    },
    /// Polyline through `points`.
    Line {
        /// Points, in order.
        points: Vec<Vec3>,
        /// Join the last point back to the first.
        closed: bool,
    },
    /// Text label. `rotation` is counter-clockwise in radians around `position`;
    /// 0 = horizontal. `scale` is the text height in world units. Note: the
    /// wgpu backend currently only renders axis-aligned rotations cleanly;
    /// arbitrary angles rasterize via an offscreen pass (see
    /// `rotated_text_pipeline`). SVG export handles any angle.
    Text {
        /// Anchor position in world units.
        position: Vec3,
        /// The text.
        text: String,
        /// Which point of the text sits on `position`.
        anchor: Anchor,
        /// Counter-clockwise rotation in radians.
        rotation: f32,
        /// Text height in world units. Older snapshots without this field
        /// fall back to [`DEFAULT_TEXT_SCALE`].
        #[cfg_attr(feature = "serde", serde(default = "default_text_scale"))]
        scale: f32,
        /// Font family name. `None` uses the bundled Inter. Any other family
        /// must be installed on the system or registered with
        /// `atomdance_render::register_font`; a missing family falls back to
        /// Inter.
        #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::since::<9, _, _>"))]
        font: Option<String>,
        /// Font weight, CSS-style: 100 (thin) to 900 (black); 400 is regular,
        /// 700 bold. The closest weight the family has is used.
        #[cfg_attr(feature = "serde", serde(default = "default_font_weight", deserialize_with = "crate::document::decoding::weight_since_v9"))]
        weight: u16,
    },
    /// Arrow with its head at `to`.
    Arrow {
        /// Tail.
        from: Vec3,
        /// Head.
        to: Vec3,
    },
}

/// Visual appearance of a shape.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ShapeStyle {
    /// Fill colour; `None` leaves the inside empty.
    pub fill: Option<Color>,
    /// Outline; `None` draws no outline.
    pub stroke: Option<Stroke>,
    /// Opacity multiplied into fill and stroke.
    pub opacity: f32,
    /// Draw-order layer.
    pub layer: Layer,
    /// Name shown for the shape in timelines and inspectors; not drawn.
    pub label: Option<String>,
}

impl Default for ShapeStyle {
    fn default() -> Self {
        Self {
            fill: None,
            stroke: Some(Stroke::new(Color::WHITE, 0.03)),
            opacity: 1.0,
            layer: Layer::Default,
            label: None,
        }
    }
}

impl ShapeStyle {
    /// Filled with `color`, no outline, on the default layer.
    pub fn filled(color: Color) -> Self {
        Self {
            fill: Some(color),
            stroke: None,
            opacity: 1.0,
            layer: Layer::Default,
            label: None,
        }
    }

    /// Outline only, on the default layer.
    pub fn stroked(stroke: Stroke) -> Self {
        Self {
            fill: None,
            stroke: Some(stroke),
            opacity: 1.0,
            layer: Layer::Default,
            label: None,
        }
    }

    /// Set the draw-order layer.
    pub fn with_layer(mut self, layer: Layer) -> Self {
        self.layer = layer;
        self
    }
}

impl Shape {
    /// A rectangle with square corners.
    pub fn rect(min: Vec3, max: Vec3, style: ShapeStyle) -> Self {
        Self {
            kind: ShapeKind::Rect { min, max, corner_radius: 0.0 },
            style,
            visible: true,
        }
    }

    /// A circle.
    pub fn circle(center: Vec3, radius: f32, style: ShapeStyle) -> Self {
        Self {
            kind: ShapeKind::Circle { center, radius },
            style,
            visible: true,
        }
    }

    /// An open polyline.
    pub fn line(points: Vec<Vec3>, style: ShapeStyle) -> Self {
        Self {
            kind: ShapeKind::Line { points, closed: false },
            style,
            visible: true,
        }
    }

    /// Axis-aligned `(min, max)` bounds of the shape in world XY, or `None`
    /// for an empty point set.
    ///
    /// Text is approximated from its anchor, height (`scale`), and a rough
    /// glyph aspect — exact enough for [`Scene::fit_to_content`](crate::Scene::fit_to_content)
    /// to keep a label on-screen without measuring the font.
    pub fn world_bounds(&self) -> Option<(Vec2, Vec2)> {
        let from_points = |pts: &[Vec3]| -> Option<(Vec2, Vec2)> {
            let mut min = Vec2::splat(f32::INFINITY);
            let mut max = Vec2::splat(f32::NEG_INFINITY);
            for p in pts {
                min = min.min(p.truncate());
                max = max.max(p.truncate());
            }
            min.x.is_finite().then_some((min, max))
        };
        match &self.kind {
            ShapeKind::Rect { min, max, .. } => Some((min.truncate().min(max.truncate()), min.truncate().max(max.truncate()))),
            ShapeKind::Circle { center, radius } => {
                let c = center.truncate();
                Some((c - Vec2::splat(*radius), c + Vec2::splat(*radius)))
            }
            ShapeKind::Polygon { vertices } => from_points(vertices),
            ShapeKind::Line { points, .. } => from_points(points),
            ShapeKind::Arrow { from, to } => from_points(&[*from, *to]),
            ShapeKind::Text { position, text, anchor, scale, .. } => {
                let h = *scale;
                let w = text.chars().count() as f32 * h * 0.6;
                let p = position.truncate();
                // Extent grows away from the anchored corner.
                let (left, right) = match anchor {
                    Anchor::TopLeft | Anchor::BottomLeft => (0.0, w),
                    Anchor::TopRight | Anchor::BottomRight => (w, 0.0),
                    Anchor::Center => (w / 2.0, w / 2.0),
                };
                let (down, up) = match anchor {
                    Anchor::TopLeft | Anchor::TopRight => (h, 0.0),
                    Anchor::BottomLeft | Anchor::BottomRight => (0.0, h),
                    Anchor::Center => (h / 2.0, h / 2.0),
                };
                Some((Vec2::new(p.x - left, p.y - down), Vec2::new(p.x + right, p.y + up)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn trap_new_defaults() {
        let trap = Trap::new(Vec3::ZERO, TrapKind::Static);
        assert!(trap.visible);
        assert!((trap.intensity - 1.0).abs() < 0.01);
        assert_eq!(trap.kind, TrapKind::Static);
        assert!((trap.position - Vec3::ZERO).length() < 0.01);
        // Default style is all-None overrides; resolving against dark theme
        // gives the theme's trap radius.
        let resolved = trap.style.resolve(&crate::Theme::dark(), TrapKind::Static);
        assert!((resolved.radius - 0.3).abs() < 0.01);
    }

    #[test]
    fn trap_with_style() {
        let style = TrapStyle {
            color: Some(Color::RED),
            radius: Some(0.5),
            ..TrapStyle::default()
        };
        let trap = Trap::new(Vec3::ZERO, TrapKind::Dynamic).with_style(style);
        assert_eq!(trap.style.color, Some(Color::RED));
        assert_eq!(trap.style.radius, Some(0.5));
    }

    #[test]
    fn atom_new_defaults() {
        let atom = Atom::new(Vec3::ZERO);
        assert!(atom.visible);
        assert!((atom.position - Vec3::ZERO).length() < 0.01);
        let resolved = atom.style.resolve(&crate::Theme::dark());
        assert!((resolved.radius - 0.15).abs() < 0.01);
        assert_eq!(resolved.shape, MarkerShape::Circle);
    }

    #[test]
    fn atom_with_style() {
        let style = AtomStyle {
            color: Some(Color::BLUE),
            radius: Some(0.4),
            ..AtomStyle::default()
        };
        let atom = Atom::new(Vec3::Y).with_style(style);
        assert_eq!(atom.style.color, Some(Color::BLUE));
        assert_eq!(atom.style.radius, Some(0.4));
    }

    #[test]
    fn shape_rect() {
        let shape = Shape::rect(
            Vec3::ZERO,
            Vec3::new(1.0, 1.0, 0.0),
            ShapeStyle::default(),
        );
        assert!(matches!(shape.kind, ShapeKind::Rect { .. }));
        assert!(shape.visible);
    }

    #[test]
    fn shape_circle() {
        let shape = Shape::circle(Vec3::ZERO, 2.0, ShapeStyle::default());
        match &shape.kind {
            ShapeKind::Circle { radius, .. } => {
                assert!((*radius - 2.0).abs() < 0.01);
            }
            _ => panic!("expected ShapeKind::Circle"),
        }
    }

    #[test]
    fn shape_line() {
        let pts = vec![Vec3::ZERO, Vec3::X, Vec3::Y];
        let shape = Shape::line(pts, ShapeStyle::default());
        match &shape.kind {
            ShapeKind::Line { points, closed } => {
                assert_eq!(points.len(), 3);
                assert!(!closed);
            }
            _ => panic!("expected ShapeKind::Line"),
        }
    }

    #[test]
    fn default_trap_style_resolves_against_theme() {
        let theme = crate::Theme::default();
        let s = TrapStyle::default();
        // All overrides are None; resolution pulls every value from the theme.
        let r = s.resolve(&theme, TrapKind::Static);
        assert!((r.radius - theme.trap_radius).abs() < 0.01);
        assert_eq!(r.shape, MarkerShape::Ring);
        assert!((r.opacity - theme.trap_opacity).abs() < 0.01);
        assert!(r.label.is_none());
        assert!((r.stroke_width - theme.trap_stroke_width).abs() < 0.01);
        assert!((r.glow - theme.trap_glow).abs() < 0.01);
    }

    #[test]
    fn default_atom_style_resolves_against_theme() {
        let theme = crate::Theme::default();
        let s = AtomStyle::default();
        let r = s.resolve(&theme);
        assert!((r.radius - theme.atom_radius).abs() < 0.01);
        assert_eq!(r.shape, MarkerShape::Circle);
        assert!((r.opacity - 1.0).abs() < 0.01);
        assert!(r.label.is_none());
        assert!(r.border.is_none());
        assert!((r.glow - theme.atom_glow).abs() < 0.01);
    }

    #[test]
    fn default_shape_style() {
        let s = ShapeStyle::default();
        assert!(s.stroke.is_some());
        assert!(s.fill.is_none());
        assert!((s.opacity - 1.0).abs() < 0.01);
        assert_eq!(s.layer, Layer::Default);
        assert!(s.label.is_none());
    }
}