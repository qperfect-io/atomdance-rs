// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Named rectangular region with a grid of traps.
//!
//! The public surface is the [`Zone`] struct and its helpers. Pure geometry
//! utilities live in the private [`geometry`] submodule (re-exported at the
//! crate root as `convex_hull`, `grid_outline`, and `expand_polygon`); the
//! label-placement algorithm lives in [`label_placement`].

use glam::{Vec2, Vec3};

use crate::{
    Anchor, AtomId, Color, Layer, Scene, Shape, ShapeId, ShapeKind, ShapeStyle, Stroke, Trap,
    TrapId, TrapKind, TrapStyle,
};

pub use crate::generated_enums::ZoneRole;

mod geometry;
mod label_placement;

pub use geometry::{convex_hull, expand_polygon, grid_outline};
use geometry::aabb;
use label_placement::{build_label_shape, label_position};

// Zone styling

/// Visual style for a zone.
///
/// The `color` field is the primary zone color. It drives the area fill
/// (semi-transparent), the area stroke, and the trap tint colour.
#[derive(Debug, Clone)]
pub struct ZoneStyle {
    /// Primary zone color.
    pub color: Color,
    /// Margin between the traps and the outline. The outline runs around each
    /// trap's cell (half the trap spacing on every side), plus this margin.
    /// `None` = auto: a fifth of the trap spacing, at least the trap radius.
    pub padding: Option<f32>,
    /// Alpha multiplier for the area fill. Default 0.08.
    pub fill_alpha: f32,
    /// Border stroke override. `None` = auto-derived from `color`.
    pub stroke: Option<Stroke>,
    /// Overall opacity multiplier.
    pub opacity: f32,
    /// Force convex hull instead of grid-cell outline. Default false.
    pub convex: bool,
}

impl Default for ZoneStyle {
    fn default() -> Self {
        Self {
            color: Color::rgba(0.3, 0.5, 1.0, 1.0),
            padding: None,
            fill_alpha: 0.08,
            stroke: None,
            opacity: 1.0,
            convex: false,
        }
    }
}

impl ZoneStyle {
    /// Derive the shape fill color from the zone color.
    fn fill_color(&self) -> Color {
        self.color.with_alpha(self.fill_alpha)
    }

    /// Derive the shape stroke from the zone color (or use the override).
    fn stroke_or_default(&self) -> Option<Stroke> {
        if self.stroke.is_some() {
            return self.stroke;
        }
        Some(Stroke::new(self.color.with_alpha(0.25), 0.03))
    }

    /// The zone's border colour at full opacity — used to tint the label so it
    /// reads as part of the zone. The stroke override's colour if set, else the
    /// zone colour.
    pub fn border_color(&self) -> Color {
        self.stroke.map(|s| s.color).unwrap_or(self.color).with_alpha(1.0)
    }

    fn shape_style(&self) -> ShapeStyle {
        ShapeStyle {
            fill: Some(self.fill_color()),
            stroke: self.stroke_or_default(),
            opacity: self.opacity,
            layer: Layer::Background,
            label: None,
        }
    }
}

/// Configuration for grid labels around a zone.
#[derive(Debug, Clone)]
pub struct LabelStyle {
    /// Label text colour.
    pub color: Color,
    /// Text height in world units. `None` = the default fixed text size.
    pub size: Option<f32>,
    /// Which sides of the zone to label.
    pub sides: LabelSides,
}

impl Default for LabelStyle {
    fn default() -> Self {
        Self {
            color: Color::WHITE.with_alpha(0.6),
            size: None,
            sides: LabelSides::default(),
        }
    }
}

/// Which sides of a zone receive labels.
#[derive(Debug, Clone, Copy)]
pub struct LabelSides {
    /// Label the top edge.
    pub top: bool,
    /// Label the bottom edge.
    pub bottom: bool,
    /// Label the left edge.
    pub left: bool,
    /// Label the right edge.
    pub right: bool,
}

impl Default for LabelSides {
    fn default() -> Self {
        Self {
            top: true,
            bottom: false,
            left: true,
            right: false,
        }
    }
}

/// Convert a zero-based column index to an Excel-style letter label
/// (`A..Z`, `AA..AZ`, `BA..` …).
pub fn column_label(index: usize) -> String {
    let mut s = String::new();
    let mut n = index;
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s
}

// Zone

/// A named region containing references to traps.
///
/// A zone holds a visual polygon (padded convex hull or grid outline of the
/// trap positions), an optional label, and a list of [`TrapId`]s. Traps can
/// belong to several zones at once. The constructors add the zone's shapes to
/// the scene; the `Zone` value itself is yours until you store it.
///
/// The zone's [`ZoneStyle::color`] drives both the area fill and the trap
/// tint. Traps are coloured at creation time; afterward you can override
/// individual trap colours. Call [`Zone::set_color`] to re-apply.
///
/// Store a zone in the scene with [`Scene::add_zone`] to make it a first-class,
/// re-editable, persisted object; edit it through [`Scene::edit_zone`].
///
/// # Examples
///
/// ```
/// use atomdance_scene::{Color, Scene, TrapStyle, Zone, ZoneRole, ZoneStyle};
/// use glam::Vec2;
///
/// let mut scene = Scene::new();
///
/// // A 5 x 2 grid of static traps with centres spanning (0, 0)..(10, 4).
/// let mut storage = Zone::with_grid(&mut scene, Some("Storage"),
///     Vec2::ZERO, Vec2::new(10.0, 4.0),
///     ZoneStyle::default(), 5, 2, TrapStyle::default());
/// assert_eq!(storage.trap_count(), 10);
/// storage.set_role(Some(ZoneRole::Storage));
///
/// // A zone drawn around traps that already exist, tinted red.
/// let ids = storage.traps()[..2].to_vec();
/// let readout = Zone::from_traps(&mut scene, Some("Readout"), &ids,
///     ZoneStyle { color: Color::rgb(1.0, 0.3, 0.3), ..Default::default() });
///
/// // Hand both to the scene so they are saved and editable.
/// let storage_id = scene.add_zone(storage);
/// scene.add_zone(readout);
/// assert_eq!(scene.zone(storage_id).unwrap().name(), Some("Storage"));
/// ```
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Zone {
    /// Display name (also the text of the label shape, if any). Shown in the
    /// Outliner / inspector.
    name: Option<String>,
    /// Shape ID for the visual area (Background layer).
    pub shape_id: ShapeId,
    /// Optional text shape ID for the label.
    pub label_id: Option<ShapeId>,
    /// Trap IDs belonging to this zone.
    trap_ids: Vec<TrapId>,
    /// Resolved padding in world units.
    padding: f32,
    /// Zone primary colour.
    color: Color,
    /// Use convex hull instead of grid outline.
    convex: bool,
    /// Trap-centre bounding box (for label positioning, grid spacing).
    trap_min: Vec2,
    trap_max: Vec2,
    /// Grid dimensions (0 if not created with a grid).
    grid_cols: usize,
    grid_rows: usize,
    /// Optional semantic role tag (Storage / Entangling / …).
    role: Option<ZoneRole>,
}

// Zone padding scales with trap spacing so a dense lattice gets tight chrome
// and a sparse one gets airy chrome. Label text, by contrast, is a fixed
// world-unit size (DEFAULT_TEXT_SCALE) — spacing-proportional labels looked
// erratic across zones of different densities.

/// Auto zone padding as a fraction of trap spacing.
const PADDING_SPACING_FRACTION: f32 = 0.2;

/// Median nearest-neighbour distance among trap centres — a density estimate
/// robust to a few outliers. Returns 0 for fewer than two traps.
fn median_spacing(positions: &[Vec2]) -> f32 {
    if positions.len() < 2 {
        return 0.0;
    }
    let mut nn: Vec<f32> = positions
        .iter()
        .map(|&p| {
            positions
                .iter()
                .filter(|&&q| q != p)
                .map(|&q| p.distance(q))
                .fold(f32::INFINITY, f32::min)
        })
        .collect();
    nn.sort_by(f32::total_cmp);
    nn[nn.len() / 2]
}

/// Padding from spacing, never below the trap radius so trap discs stay inside
/// the area. Falls back to `0.5` when spacing is unknown (no/one trap).
fn auto_padding(spacing: f32, trap_radius: f32) -> f32 {
    if spacing > 0.0 {
        (spacing * PADDING_SPACING_FRACTION).max(trap_radius)
    } else {
        (trap_radius * 1.5).max(0.5)
    }
}

/// The outline around trap centres `positions`, `padding` outside each trap's
/// cell. A grid outline already runs around the cells; a hull runs through the
/// centres, so it is widened by the half-cell too and both kinds look alike.
fn zone_outline(positions: &[Vec2], convex: bool, padding: f32) -> Vec<Vec2> {
    let grid = if convex { None } else { grid_outline(positions) };
    match grid {
        Some(outline) => expand_polygon(&outline, padding),
        None => expand_polygon(&convex_hull(positions), padding + 0.5 * median_spacing(positions)),
    }
}

/// Bounding box of a zone's drawn outline; the origin if the shape is gone.
fn outline_bounds(scene: &Scene, shape_id: ShapeId) -> (Vec2, Vec2) {
    scene.shape(shape_id).and_then(|s| s.world_bounds()).unwrap_or((Vec2::ZERO, Vec2::ZERO))
}

/// Collect trap positions from the scene, returning (positions, max_radius).
fn collect_trap_info(scene: &Scene, trap_ids: &[TrapId]) -> (Vec<Vec2>, f32) {
    let mut positions = Vec::with_capacity(trap_ids.len());
    let mut max_radius: f32 = 0.0;
    for &id in trap_ids {
        if let Some(trap) = scene.trap(id) {
            positions.push(Vec2::new(trap.position.x, trap.position.y));
            max_radius = max_radius.max(scene.resolve_trap_style(trap).radius);
        }
    }
    (positions, max_radius)
}

impl Zone {
    /// Create an empty zone with explicit bounds (rectangle, no traps).
    ///
    /// Use this when you want to define a zone area before adding traps.
    /// Call [`Zone::recompute_area`] after adding traps to switch to a
    /// convex-hull polygon.
    pub fn new(
        scene: &mut Scene,
        label: Option<&str>,
        min: Vec2,
        max: Vec2,
        style: ZoneStyle,
    ) -> Self {
        let padding = style.padding.unwrap_or(0.5);
        let padded_min = min - Vec2::splat(padding);
        let padded_max = max + Vec2::splat(padding);

        let shape_id = scene.add_shape(Shape::rect(
            Vec3::new(padded_min.x, padded_min.y, -0.5),
            Vec3::new(padded_max.x, padded_max.y, -0.5),
            style.shape_style(),
        ));

        let label_id = label.map(|text| {
            scene.add_shape(build_label_shape(
                text, padded_min, padded_max, crate::DEFAULT_TEXT_SCALE, style.border_color(),
            ))
        });

        Self {
            name: label.map(String::from),
            shape_id,
            label_id,
            trap_ids: Vec::new(),
            padding,
            color: style.color,
            convex: style.convex,
            trap_min: min,
            trap_max: max,
            grid_cols: 0,
            grid_rows: 0,
            role: None,
        }
    }

    /// Create a zone pre-filled with a grid of static traps.
    ///
    /// `min` and `max` define the trap grid extent (where centres land).
    /// The visual area is a padded convex hull that fully contains all traps.
    /// Traps are tinted with [`ZoneStyle::color`].
    pub fn with_grid(
        scene: &mut Scene,
        label: Option<&str>,
        min: Vec2,
        max: Vec2,
        style: ZoneStyle,
        cols: usize,
        rows: usize,
        mut trap_style: TrapStyle,
    ) -> Self {
        // Tint traps with zone color. Resolve the incoming style against the
        // scene's theme so unset fields pick up real values before we overwrite
        // the colour, then bake the result back as explicit Some(_) overrides.
        let resolved = trap_style.resolve(scene.theme(), TrapKind::Static);
        trap_style.color = Some(style.color.with_alpha(resolved.color.a));
        trap_style.radius = Some(resolved.radius);

        // Create traps first, then build hull.
        let mut trap_ids = Vec::with_capacity(cols * rows);
        if cols > 0 && rows > 0 {
            let spacing_x =
                if cols > 1 { (max.x - min.x) / (cols - 1) as f32 } else { 0.0 };
            let spacing_y =
                if rows > 1 { (max.y - min.y) / (rows - 1) as f32 } else { 0.0 };

            for r in 0..rows {
                for c in 0..cols {
                    let x = if cols > 1 {
                        min.x + c as f32 * spacing_x
                    } else {
                        (min.x + max.x) * 0.5
                    };
                    let y = if rows > 1 {
                        min.y + r as f32 * spacing_y
                    } else {
                        (min.y + max.y) * 0.5
                    };
                    let trap = Trap::new(Vec3::new(x, y, 0.0), TrapKind::Static)
                        .with_style(trap_style.clone());
                    trap_ids.push(scene.add_trap(trap));
                }
            }
        }

        let (positions, _) = collect_trap_info(scene, &trap_ids);
        let spacing = median_spacing(&positions);
        let padding = style.padding.unwrap_or_else(|| auto_padding(spacing, resolved.radius));
        let label_size = crate::DEFAULT_TEXT_SCALE;
        let expanded_poly = if !positions.is_empty() {
            zone_outline(&positions, style.convex, padding)
        } else {
            vec![]
        };
        let shape = if positions.is_empty() {
            let pmin = min - Vec2::splat(padding);
            let pmax = max + Vec2::splat(padding);
            Shape::rect(
                Vec3::new(pmin.x, pmin.y, -0.5),
                Vec3::new(pmax.x, pmax.y, -0.5),
                style.shape_style(),
            )
        } else {
            let vertices = expanded_poly.iter().map(|v| Vec3::new(v.x, v.y, -0.5)).collect();
            Shape {
                kind: ShapeKind::Polygon { vertices },
                style: style.shape_style(),
                visible: true,
            }
        };
        let shape_id = scene.add_shape(shape);

        let label_id = label.map(|text| {
            let (lo, hi) = outline_bounds(scene, shape_id);
            scene.add_shape(build_label_shape(text, lo, hi, label_size, style.border_color()))
        });

        Self {
            name: label.map(String::from),
            shape_id,
            label_id,
            trap_ids,
            padding,
            color: style.color,
            convex: style.convex,
            trap_min: min,
            trap_max: max,
            grid_cols: cols,
            grid_rows: rows,
            role: None,
        }
    }

    /// Create a zone from existing traps.
    ///
    /// Reads trap positions from the scene, computes a padded convex hull,
    /// and tints all traps with [`ZoneStyle::color`].
    pub fn from_traps(
        scene: &mut Scene,
        label: Option<&str>,
        trap_ids: &[TrapId],
        style: ZoneStyle,
    ) -> Self {
        let (positions, max_radius) = collect_trap_info(scene, trap_ids);
        let spacing = median_spacing(&positions);
        let padding = style.padding.unwrap_or_else(|| auto_padding(spacing, max_radius));
        let label_size = crate::DEFAULT_TEXT_SCALE;

        let (trap_min, trap_max) = if positions.is_empty() {
            (Vec2::ZERO, Vec2::ZERO)
        } else {
            aabb(&positions)
        };

        let expanded_poly = if !positions.is_empty() {
            zone_outline(&positions, style.convex, padding)
        } else {
            vec![]
        };
        let shape = if positions.is_empty() {
            Shape::rect(
                Vec3::ZERO,
                Vec3::ZERO,
                style.shape_style(),
            )
        } else {
            let vertices = expanded_poly.iter().map(|v| Vec3::new(v.x, v.y, -0.5)).collect();
            Shape {
                kind: ShapeKind::Polygon { vertices },
                style: style.shape_style(),
                visible: true,
            }
        };
        let shape_id = scene.add_shape(shape);
        let (outline_min, outline_max) = outline_bounds(scene, shape_id);

        // Tint traps with zone color. Preserve each trap's current alpha —
        // if the colour is None (theme-driven), resolve to pick up theme alpha.
        let theme = scene.theme().clone();
        for &id in trap_ids {
            if let Some(trap) = scene.trap_mut(id) {
                let existing_alpha = trap
                    .style
                    .color
                    .map(|c| c.a)
                    .unwrap_or_else(|| trap.style.resolve(&theme, trap.kind).color.a);
                trap.style.color = Some(style.color.with_alpha(existing_alpha));
            }
        }

        let label_id = label.map(|text| {
            scene.add_shape(build_label_shape(
                text, outline_min, outline_max, label_size, style.border_color(),
            ))
        });

        Self {
            name: label.map(String::from),
            shape_id,
            label_id,
            trap_ids: trap_ids.to_vec(),
            padding,
            color: style.color,
            convex: style.convex,
            trap_min,
            trap_max,
            grid_cols: 0,
            grid_rows: 0,
            role: None,
        }
    }

    // Mutators

    /// Add an existing trap to this zone.
    pub fn add_trap(&mut self, id: TrapId) {
        self.trap_ids.push(id);
    }

    /// Add multiple existing traps to this zone.
    pub fn add_traps(&mut self, ids: &[TrapId]) {
        self.trap_ids.extend_from_slice(ids);
    }

    /// Update zone colour: area fill, stroke, and all trap colours.
    ///
    /// Trap alpha is preserved; only the RGB components change.
    pub fn set_color(&mut self, scene: &mut Scene, color: Color) {
        self.color = color;

        if let Some(shape) = scene.shape_mut(self.shape_id) {
            shape.style.fill = Some(color.with_alpha(
                shape.style.fill.map(|f| f.a).unwrap_or(0.08),
            ));
            if let Some(ref mut stroke) = shape.style.stroke {
                stroke.color = color.with_alpha(stroke.color.a);
            }
        }

        self.tint_traps(scene, color);
    }

    /// Set the colour of all traps in this zone (without changing the area).
    pub fn tint_traps(&self, scene: &mut Scene, color: Color) {
        let theme = scene.theme().clone();
        for &id in &self.trap_ids {
            if let Some(trap) = scene.trap_mut(id) {
                let existing_alpha = trap
                    .style
                    .color
                    .map(|c| c.a)
                    .unwrap_or_else(|| trap.style.resolve(&theme, trap.kind).color.a);
                trap.style.color = Some(color.with_alpha(existing_alpha));
            }
        }
    }

    /// Recompute the zone area from current trap positions.
    ///
    /// Call this after adding traps via [`Zone::add_trap`] to update the
    /// visual hull. Replaces the shape with a new convex-hull polygon.
    pub fn recompute_area(&mut self, scene: &mut Scene) {
        let (positions, max_radius) = collect_trap_info(scene, &self.trap_ids);
        if positions.is_empty() {
            return;
        }

        self.padding = self.padding.max(max_radius);
        let (tmin, tmax) = aabb(&positions);
        self.trap_min = tmin;
        self.trap_max = tmax;

        if let Some(shape) = scene.shape_mut(self.shape_id) {
            let expanded = zone_outline(&positions, self.convex, self.padding);
            shape.kind = ShapeKind::Polygon {
                vertices: expanded.iter().map(|v| Vec3::new(v.x, v.y, -0.5)).collect(),
            };
        }
        self.place_label(scene);
    }

    // Keep the label just above the outline's top-left corner.
    fn place_label(&self, scene: &mut Scene) {
        let Some(id) = self.label_id else { return };
        let (lo, hi) = outline_bounds(scene, self.shape_id);
        if let Some(crate::Shape { kind: ShapeKind::Text { position, .. }, .. }) = scene.shape_mut(id) {
            let p = label_position(lo, hi);
            position.x = p.x;
            position.y = p.y;
        }
    }

    /// Set the zone's padding — the margin between the traps and the drawn
    /// outline. Rebuilds the area and moves the label to match. Padding is
    /// clamped so the traps stay enclosed (never below the largest trap radius).
    /// Use through [`Scene::edit_zone`] when the zone is stored.
    ///
    /// ```
    /// # use atomdance_scene::{Scene, Zone, ZoneStyle};
    /// # use glam::Vec2;
    /// # let mut scene = Scene::new();
    /// let zone = Zone::new(&mut scene, Some("storage"), Vec2::ZERO, Vec2::splat(4.0), ZoneStyle::default());
    /// let id = scene.add_zone(zone);
    /// scene.edit_zone(id, |z, s| z.set_padding(s, 1.2));
    /// ```
    pub fn set_padding(&mut self, scene: &mut Scene, padding: f32) {
        self.padding = padding.max(0.0);
        // Re-clamps padding to the trap radius, rebuilds the outline, moves the label.
        self.recompute_area(scene);
    }

    /// Rename the zone, updating its rendered label shape. An empty name clears
    /// both the stored name and the label. A zone created without a name gains a
    /// label here.
    ///
    /// The zone's traps are independent scene objects — they are never created,
    /// moved, or removed by editing a zone. Only the zone's own name, colour,
    /// and role/visuals change. Use through [`Scene::edit_zone`] when stored.
    pub fn set_name(&mut self, scene: &mut Scene, name: &str) {
        let trimmed = name.trim();
        self.name = (!trimmed.is_empty()).then(|| trimmed.to_string());
        match (self.label_id, &self.name) {
            (Some(id), Some(n)) => {
                if let Some(crate::Shape { kind: ShapeKind::Text { text, .. }, .. }) =
                    scene.shape_mut(id)
                {
                    *text = n.clone();
                }
            }
            (Some(id), None) => {
                scene.remove_shape(id);
                self.label_id = None;
            }
            (None, Some(n)) => {
                let (lo, hi) = outline_bounds(scene, self.shape_id);
                let shape = build_label_shape(n, lo, hi, crate::DEFAULT_TEXT_SCALE, self.color.with_alpha(1.0));
                self.label_id = Some(scene.add_shape(shape));
            }
            (None, None) => {}
        }
    }

    // Accessors

    /// The zone's display name, if any.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// All trap IDs in this zone.
    pub fn traps(&self) -> &[TrapId] {
        &self.trap_ids
    }

    /// The zone's `(min, max)` bounds in world units (the trap extent, before
    /// area padding).
    pub fn bounds(&self) -> (Vec2, Vec2) {
        (self.trap_min, self.trap_max)
    }

    /// Number of traps in this zone.
    pub fn trap_count(&self) -> usize {
        self.trap_ids.len()
    }

    /// Grid columns (0 if not created with a grid).
    pub fn cols(&self) -> usize {
        self.grid_cols
    }

    /// Grid rows (0 if not created with a grid).
    pub fn rows(&self) -> usize {
        self.grid_rows
    }

    /// Zone primary colour.
    pub fn color(&self) -> Color {
        self.color
    }

    /// Padding in world units.
    pub fn padding(&self) -> f32 {
        self.padding
    }

    /// Bounding box `(min, max)` of the zone's drawn outline.
    pub fn visual_bounds(&self, scene: &Scene) -> (Vec2, Vec2) {
        outline_bounds(scene, self.shape_id)
    }

    /// Width of the trap extent in world units.
    pub fn width(&self) -> f32 {
        self.trap_max.x - self.trap_min.x
    }

    /// Height of the trap extent in world units.
    pub fn height(&self) -> f32 {
        self.trap_max.y - self.trap_min.y
    }

    /// Check if a world-space point is inside the outline's bounding box.
    pub fn contains(&self, scene: &Scene, x: f32, y: f32) -> bool {
        let (vmin, vmax) = self.visual_bounds(scene);
        x >= vmin.x && x <= vmax.x && y >= vmin.y && y <= vmax.y
    }

    /// This zone's semantic [`ZoneRole`], if tagged.
    pub fn role(&self) -> Option<ZoneRole> {
        self.role
    }

    /// Tag (or clear) this zone's semantic role. Purely informational — for
    /// host theming and queries; the renderer ignores it.
    pub fn set_role(&mut self, role: Option<ZoneRole>) {
        self.role = role;
    }

    /// IDs of the scene's visible atoms whose centre lies within this zone's
    /// area (the outline's bounding box, as used by [`contains`](Self::contains)).
    ///
    /// Independent of the zone's trap membership — it reports whatever atoms
    /// physically sit in the region right now, the hook for "how many atoms are
    /// in the readout zone?" style introspection.
    pub fn atoms_inside(&self, scene: &Scene) -> Vec<AtomId> {
        let (lo, hi) = self.visual_bounds(scene);
        scene.atoms_inside_rect(lo, hi)
    }

    /// Get the trap at grid position (col, row). Returns None if out of bounds
    /// or if the zone was not created with a grid.
    pub fn trap_at(&self, col: usize, row: usize) -> Option<TrapId> {
        if self.grid_cols == 0 || col >= self.grid_cols || row >= self.grid_rows {
            return None;
        }
        self.trap_ids.get(row * self.grid_cols + col).copied()
    }

    /// Add column (A, B, C, ...) and row (1, 2, 3, ...) text labels around the grid.
    ///
    /// Returns the [`ShapeId`]s of all created label shapes. Requires the zone
    /// to have been created with a grid (`cols > 0` and `rows > 0`).
    pub fn add_labels(&self, scene: &mut Scene, style: LabelStyle) -> Vec<ShapeId> {
        if self.grid_cols == 0 || self.grid_rows == 0 {
            return Vec::new();
        }

        let mut ids = Vec::new();

        let spacing_x = if self.grid_cols > 1 {
            (self.trap_max.x - self.trap_min.x) / (self.grid_cols - 1) as f32
        } else {
            0.0
        };
        let spacing_y = if self.grid_rows > 1 {
            (self.trap_max.y - self.trap_min.y) / (self.grid_rows - 1) as f32
        } else {
            0.0
        };

        // Fixed world-unit text size unless the caller overrides it; spacing
        // here only positions the labels, it no longer scales them.
        let text_size = style.size.unwrap_or(crate::DEFAULT_TEXT_SCALE);
        let margin = text_size * 1.2;

        let text_style = ShapeStyle {
            fill: Some(style.color),
            stroke: None,
            opacity: 1.0,
            layer: Layer::Overlay,
            label: None,
        };

        // Column labels
        for c in 0..self.grid_cols {
            let x = if self.grid_cols > 1 {
                self.trap_min.x + c as f32 * spacing_x
            } else {
                (self.trap_min.x + self.trap_max.x) * 0.5
            };
            let text = column_label(c);

            if style.sides.top {
                ids.push(scene.add_shape(Shape {
                    kind: ShapeKind::Text {
                        position: Vec3::new(x, self.trap_max.y + margin, 0.0),
                        text: text.clone(),
                        anchor: Anchor::Center,
                        rotation: 0.0,
                        scale: text_size,
                        font: None,
                        weight: crate::DEFAULT_FONT_WEIGHT,
                    },
                    style: text_style.clone(),
                    visible: true,
                }));
            }
            if style.sides.bottom {
                ids.push(scene.add_shape(Shape {
                    kind: ShapeKind::Text {
                        position: Vec3::new(x, self.trap_min.y - margin, 0.0),
                        text,
                        anchor: Anchor::Center,
                        rotation: 0.0,
                        scale: text_size,
                        font: None,
                        weight: crate::DEFAULT_FONT_WEIGHT,
                    },
                    style: text_style.clone(),
                    visible: true,
                }));
            }
        }

        // Row labels
        for r in 0..self.grid_rows {
            let y = if self.grid_rows > 1 {
                self.trap_min.y + r as f32 * spacing_y
            } else {
                (self.trap_min.y + self.trap_max.y) * 0.5
            };
            let text = (r + 1).to_string();

            if style.sides.left {
                ids.push(scene.add_shape(Shape {
                    kind: ShapeKind::Text {
                        position: Vec3::new(self.trap_min.x - margin, y, 0.0),
                        text: text.clone(),
                        anchor: Anchor::Center,
                        rotation: 0.0,
                        scale: text_size,
                        font: None,
                        weight: crate::DEFAULT_FONT_WEIGHT,
                    },
                    style: text_style.clone(),
                    visible: true,
                }));
            }
            if style.sides.right {
                ids.push(scene.add_shape(Shape {
                    kind: ShapeKind::Text {
                        position: Vec3::new(self.trap_max.x + margin, y, 0.0),
                        text,
                        anchor: Anchor::Center,
                        rotation: 0.0,
                        scale: text_size,
                        font: None,
                        weight: crate::DEFAULT_FONT_WEIGHT,
                    },
                    style: text_style.clone(),
                    visible: true,
                }));
            }
        }

        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Convex hull tests

    #[test]
    fn convex_hull_square() {
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        let hull = convex_hull(&pts);
        assert_eq!(hull.len(), 4);
    }

    #[test]
    fn convex_hull_with_interior() {
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 2.0),
            Vec2::new(0.0, 2.0),
            Vec2::new(1.0, 1.0), // interior point
        ];
        let hull = convex_hull(&pts);
        assert_eq!(hull.len(), 4);
    }

    #[test]
    fn convex_hull_collinear() {
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(2.0, 0.0),
        ];
        let hull = convex_hull(&pts);
        assert_eq!(hull.len(), 2);
    }

    #[test]
    fn convex_hull_single() {
        let hull = convex_hull(&[Vec2::new(3.0, 4.0)]);
        assert_eq!(hull.len(), 1);
    }

    #[test]
    fn convex_hull_empty() {
        let hull = convex_hull(&[]);
        assert!(hull.is_empty());
    }

    #[test]
    fn expand_polygon_single_point() {
        let expanded = expand_polygon(&[Vec2::ZERO], 1.0);
        assert_eq!(expanded.len(), 4);
        for v in &expanded {
            assert!(v.x.abs() <= 1.01 && v.y.abs() <= 1.01);
        }
    }

    #[test]
    fn expand_polygon_square() {
        let hull = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        let expanded = expand_polygon(&hull, 0.5);
        assert_eq!(expanded.len(), 4);
        // Each corner should move outward by ~0.5 along the diagonal bisector.
        for v in &expanded {
            assert!(v.x < -0.01 || v.x > 1.01 || v.y < -0.01 || v.y > 1.01,
                "vertex {v:?} should be outside the original square");
        }
    }

    // Zone tests

    #[test]
    fn zone_new_empty() {
        let mut scene = Scene::new();
        let zone = Zone::new(
            &mut scene, Some("test"),
            Vec2::ZERO, Vec2::new(4.0, 4.0),
            ZoneStyle::default(),
        );
        assert_eq!(zone.trap_count(), 0);
        assert!(zone.label_id.is_some());
        assert!(zone.contains(&scene, 2.0, 2.0));
        assert!(!zone.contains(&scene, 10.0, 10.0));
    }

    #[test]
    fn zone_with_grid() {
        let mut scene = Scene::new();
        let zone = Zone::with_grid(
            &mut scene, None,
            Vec2::ZERO, Vec2::new(4.0, 2.0),
            ZoneStyle::default(), 3, 2, TrapStyle::default(),
        );
        assert_eq!(zone.trap_count(), 6);
        assert_eq!(zone.cols(), 3);
        assert_eq!(zone.rows(), 2);
        assert!(zone.trap_at(0, 0).is_some());
        assert!(zone.trap_at(2, 1).is_some());
        assert!(zone.trap_at(3, 0).is_none());
    }

    #[test]
    fn zone_with_grid_traps_inside_visual_rect() {
        let mut scene = Scene::new();
        let zone = Zone::with_grid(
            &mut scene, None,
            Vec2::ZERO, Vec2::new(4.0, 2.0),
            ZoneStyle::default(), 3, 2, TrapStyle::default(),
        );
        let (vmin, vmax) = zone.visual_bounds(&scene);
        for &id in zone.traps() {
            let trap = scene.trap(id).unwrap();
            let r = scene.resolve_trap_style(trap).radius;
            assert!(trap.position.x - r >= vmin.x - 0.01,
                "trap left edge {} outside vmin.x {}", trap.position.x - r, vmin.x);
            assert!(trap.position.x + r <= vmax.x + 0.01);
            assert!(trap.position.y - r >= vmin.y - 0.01);
            assert!(trap.position.y + r <= vmax.y + 0.01);
        }
    }

    #[test]
    fn zone_with_grid_positions_unchanged() {
        let mut scene = Scene::new();
        let zone = Zone::with_grid(
            &mut scene, None,
            Vec2::ZERO, Vec2::new(4.0, 2.0),
            ZoneStyle::default(), 3, 2, TrapStyle::default(),
        );
        let t = scene.trap(zone.trap_at(0, 0).unwrap()).unwrap();
        assert!((t.position.x).abs() < 0.001);
        assert!((t.position.y).abs() < 0.001);
        let t = scene.trap(zone.trap_at(2, 1).unwrap()).unwrap();
        assert!((t.position.x - 4.0).abs() < 0.001);
        assert!((t.position.y - 2.0).abs() < 0.001);
    }

    #[test]
    fn zone_padding_scales_with_spacing() {
        let mut scene = Scene::new();
        let dense = Zone::with_grid(
            &mut scene, None, Vec2::ZERO, Vec2::new(4.0, 4.0),
            ZoneStyle::default(), 3, 3, TrapStyle::default(),
        );
        let sparse = Zone::with_grid(
            &mut scene, None, Vec2::ZERO, Vec2::new(12.0, 12.0),
            ZoneStyle::default(), 3, 3, TrapStyle::default(),
        );
        // Wider trap spacing → proportionally airier padding.
        assert!(sparse.padding() > dense.padding());
    }

    #[test]
    fn zone_label_size_is_fixed_regardless_of_spacing() {
        let mut scene = Scene::new();
        // Two zones with very different trap spacing must get the same label size.
        let dense = Zone::with_grid(
            &mut scene, Some("D"), Vec2::ZERO, Vec2::new(4.0, 4.0),
            ZoneStyle::default(), 3, 3, TrapStyle::default(),
        );
        let sparse = Zone::with_grid(
            &mut scene, Some("S"), Vec2::ZERO, Vec2::new(12.0, 12.0),
            ZoneStyle::default(), 3, 3, TrapStyle::default(),
        );
        let label_scale = |z: &Zone| match scene.shape(z.label_id.unwrap()).unwrap().kind {
            ShapeKind::Text { scale, .. } => scale,
            _ => panic!("expected a text shape"),
        };
        assert!((label_scale(&dense) - crate::DEFAULT_TEXT_SCALE).abs() < 1e-6);
        assert!((label_scale(&sparse) - crate::DEFAULT_TEXT_SCALE).abs() < 1e-6);
    }

    #[test]
    fn zone_from_traps_computes_hull() {
        let mut scene = Scene::new();
        let t1 = scene.add_trap(Trap::new(Vec3::new(0.0, 0.0, 0.0), TrapKind::Static));
        let t2 = scene.add_trap(Trap::new(Vec3::new(3.0, 0.0, 0.0), TrapKind::Static));
        let t3 = scene.add_trap(Trap::new(Vec3::new(1.5, 2.0, 0.0), TrapKind::Static));
        let zone = Zone::from_traps(
            &mut scene, None, &[t1, t2, t3],
            ZoneStyle::default(),
        );
        assert_eq!(zone.trap_count(), 3);
        // Visual bounds should be larger than trap extent.
        let (vmin, vmax) = zone.visual_bounds(&scene);
        assert!(vmin.x < 0.0);
        assert!(vmax.x > 3.0);
        assert!(vmin.y < 0.0);
        assert!(vmax.y > 2.0);
    }

    #[test]
    fn zone_label_sits_above_the_outline() {
        // A column (grid outline) and an irregular one (hull outline).
        let mut scene = Scene::new();
        let column: Vec<_> = (0..4)
            .map(|i| scene.add_trap(Trap::new(Vec3::new(0.0, i as f32 * 2.0, 0.0), TrapKind::Static)))
            .collect();
        let irregular: Vec<_> = [0.0, 1.0, 3.0, 4.0]
            .iter()
            .map(|&y| scene.add_trap(Trap::new(Vec3::new(10.0, y, 0.0), TrapKind::Static)))
            .collect();
        for ids in [&column, &irregular] {
            let mut zone = Zone::from_traps(&mut scene, Some("z"), ids, ZoneStyle::default());
            let check = |zone: &Zone, scene: &Scene| {
                let (lo, hi) = zone.visual_bounds(scene);
                let ShapeKind::Text { position, .. } = scene.shape(zone.label_id.unwrap()).unwrap().kind else {
                    panic!("label is text")
                };
                assert!((position.truncate() - Vec2::new(lo.x, hi.y)).length() < 1e-4, "{position:?} vs {lo:?}..{hi:?}");
            };
            check(&zone, &scene);
            zone.set_padding(&mut scene, 1.0);
            check(&zone, &scene);
        }
    }

    #[test]
    fn hull_and_grid_zones_get_the_same_margin() {
        // Both columns have a 1-unit median spacing; one is a regular grid, the
        // other is not, so it falls back to a hull. Their outlines should clear
        // the traps by the same amount.
        let mut scene = Scene::new();
        let grid: Vec<_> = (0..4)
            .map(|i| scene.add_trap(Trap::new(Vec3::new(0.0, i as f32, 0.0), TrapKind::Static)))
            .collect();
        let hull: Vec<_> = [0.0, 1.0, 2.6, 3.6]
            .iter()
            .map(|&y| scene.add_trap(Trap::new(Vec3::new(10.0, y, 0.0), TrapKind::Static)))
            .collect();
        let width = |ids: &[TrapId], scene: &mut Scene| {
            let zone = Zone::from_traps(scene, None, ids, ZoneStyle::default());
            let (lo, hi) = zone.visual_bounds(scene);
            hi.x - lo.x
        };
        let (g, h) = (width(&grid, &mut scene), width(&hull, &mut scene));
        assert!((g - h).abs() < 0.05, "grid {g} vs hull {h}");
    }

    #[test]
    fn zone_set_color_propagates() {
        let mut scene = Scene::new();
        let zone_style = ZoneStyle {
            color: Color::rgb(0.0, 0.0, 1.0),
            ..Default::default()
        };
        let mut zone = Zone::with_grid(
            &mut scene, None,
            Vec2::ZERO, Vec2::new(2.0, 2.0),
            zone_style, 2, 2, TrapStyle::default(),
        );
        // Change to red.
        zone.set_color(&mut scene, Color::rgb(1.0, 0.0, 0.0));
        for &id in zone.traps() {
            let trap = scene.trap(id).unwrap();
            let c = trap.style.color.unwrap();
            assert!((c.r - 1.0).abs() < 0.01);
            assert!((c.g).abs() < 0.01);
        }
    }

    #[test]
    fn zone_recompute_area_after_add() {
        let mut scene = Scene::new();
        let t1 = scene.add_trap(Trap::new(Vec3::new(0.0, 0.0, 0.0), TrapKind::Static));
        let mut zone = Zone::from_traps(
            &mut scene, None, &[t1],
            ZoneStyle::default(),
        );
        let old_max = zone.visual_bounds(&scene).1;

        let t2 = scene.add_trap(Trap::new(Vec3::new(10.0, 10.0, 0.0), TrapKind::Static));
        zone.add_trap(t2);
        zone.recompute_area(&mut scene);

        let new_max = zone.visual_bounds(&scene).1;
        assert!(new_max.x > old_max.x);
        assert!(new_max.y > old_max.y);
    }

    // Column label tests

    #[test]
    fn column_label_a_to_z() {
        assert_eq!(column_label(0), "A");
        assert_eq!(column_label(1), "B");
        assert_eq!(column_label(25), "Z");
    }

    #[test]
    fn column_label_beyond_z() {
        assert_eq!(column_label(26), "AA");
        assert_eq!(column_label(27), "AB");
        assert_eq!(column_label(51), "AZ");
        assert_eq!(column_label(52), "BA");
        assert_eq!(column_label(701), "ZZ");
        assert_eq!(column_label(702), "AAA");
    }

    #[test]
    fn add_labels_creates_correct_count() {
        let mut scene = Scene::new();
        let zone = Zone::with_grid(
            &mut scene, None,
            Vec2::ZERO, Vec2::new(4.0, 2.0),
            ZoneStyle::default(), 3, 2, TrapStyle::default(),
        );
        let labels = zone.add_labels(&mut scene, LabelStyle::default());
        assert_eq!(labels.len(), 5);
    }

    #[test]
    fn add_labels_all_sides() {
        let mut scene = Scene::new();
        let zone = Zone::with_grid(
            &mut scene, None,
            Vec2::ZERO, Vec2::new(4.0, 2.0),
            ZoneStyle::default(), 3, 2, TrapStyle::default(),
        );
        let style = LabelStyle {
            sides: LabelSides { top: true, bottom: true, left: true, right: true },
            ..LabelStyle::default()
        };
        let labels = zone.add_labels(&mut scene, style);
        assert_eq!(labels.len(), 10);
    }

    #[test]
    fn add_labels_no_grid_returns_empty() {
        let mut scene = Scene::new();
        let zone = Zone::new(
            &mut scene, None, Vec2::ZERO, Vec2::new(4.0, 2.0),
            ZoneStyle::default(),
        );
        let labels = zone.add_labels(&mut scene, LabelStyle::default());
        assert!(labels.is_empty());
    }

    // Grid outline tests

    #[test]
    fn grid_outline_rectangle() {
        // 3×2 grid → should produce a 4-vertex rectangle
        let pts: Vec<Vec2> = vec![
            Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 2.0), Vec2::new(2.0, 2.0), Vec2::new(4.0, 2.0),
        ];
        let outline = grid_outline(&pts);
        assert!(outline.is_some(), "grid detection should succeed for rectangle");
        let poly = outline.unwrap();
        assert_eq!(poly.len(), 4, "rectangle outline should have 4 corners");
    }

    #[test]
    fn grid_outline_l_shape() {
        // L-shaped: bottom row 4 wide, left 2 columns 3 tall
        let mut pts = Vec::new();
        // Bottom row: (0,0) to (6,0)
        for c in 0..4 { pts.push(Vec2::new(c as f32 * 2.0, 0.0)); }
        // Left column extra rows
        for r in 1..3 {
            for c in 0..2 { pts.push(Vec2::new(c as f32 * 2.0, r as f32 * 2.0)); }
        }
        let outline = grid_outline(&pts);
        assert!(outline.is_some(), "grid detection should succeed for L-shape");
        let poly = outline.unwrap();
        // L-shape outline: 6 corners (convex hull would give fewer, or 4-5)
        assert!(poly.len() >= 6, "L-shape should have at least 6 corners, got {}", poly.len());
    }

    #[test]
    fn grid_outline_single_point() {
        let outline = grid_outline(&[Vec2::new(1.0, 1.0)]);
        assert!(outline.is_none());
    }

    #[test]
    fn grid_outline_irregular() {
        // Non-grid positions
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.5, 0.87), // equilateral triangle — not axis-aligned grid
        ];
        let outline = grid_outline(&pts);
        assert!(outline.is_none(), "non-grid arrangement should return None");
    }

    #[test]
    fn expand_polygon_concave() {
        // L-shaped polygon (6 vertices, one reflex corner)
        let poly = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 1.0),
            Vec2::new(2.0, 1.0), // reflex corner
            Vec2::new(2.0, 3.0),
            Vec2::new(0.0, 3.0),
        ];
        let expanded = expand_polygon(&poly, 0.5);
        // Same vertex count: reflex corner gets single corner point (1 in, 1 out).
        assert_eq!(expanded.len(), poly.len(),
            "concave expansion should keep vertex count, got {}", expanded.len());
        // The reflex corner should still be concave (the L-shape is preserved).
        // Vertex 3 (reflex) should have been moved to (2.5, 1.5).
        let v3 = expanded[3];
        assert!((v3.x - 2.5).abs() < 0.01 && (v3.y - 1.5).abs() < 0.01,
            "reflex corner should be at (2.5, 1.5), got ({}, {})", v3.x, v3.y);
    }

    #[test]
    fn zone_role_round_trips() {
        let mut scene = Scene::new();
        let mut zone = Zone::new(&mut scene, Some("R"), Vec2::ZERO, Vec2::new(4.0, 4.0),
            ZoneStyle::default());
        assert_eq!(zone.role(), None);
        zone.set_role(Some(ZoneRole::Readout));
        assert_eq!(zone.role(), Some(ZoneRole::Readout));
        zone.set_role(None);
        assert_eq!(zone.role(), None);
    }

    #[test]
    fn atoms_inside_counts_only_atoms_in_the_area() {
        use crate::Atom;
        use glam::Vec3;
        let mut scene = Scene::new();
        let inside = scene.add_atom(Atom::new(Vec3::new(2.0, 2.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(20.0, 20.0, 0.0))); // far outside
        let zone = Zone::new(&mut scene, None, Vec2::ZERO, Vec2::new(4.0, 4.0),
            ZoneStyle::default());
        let found = zone.atoms_inside(&scene);
        assert_eq!(found, vec![inside]);
    }

    // First-class (stored) zone objects.

    fn stored_grid_zone(scene: &mut Scene, cols: usize, rows: usize) -> crate::ZoneId {
        let zone = Zone::with_grid(
            scene, Some("Z"), Vec2::ZERO, Vec2::new(4.0, 2.0),
            ZoneStyle::default(), cols, rows, TrapStyle::default(),
        );
        scene.add_zone(zone)
    }

    #[test]
    fn stored_zone_round_trips_through_snapshot() {
        let mut scene = Scene::new();
        let id = stored_grid_zone(&mut scene, 3, 2);
        assert_eq!(scene.zone_count(), 1);
        assert_eq!(scene.zone(id).unwrap().trap_count(), 6);

        // The backing shape survives a snapshot/restore with the same key.
        let area = scene.zone(id).unwrap().shape_id;
        let snap = scene.snapshot();
        let mut scene2 = Scene::new();
        scene2.restore(&snap);
        assert_eq!(scene2.zone_count(), 1);
        let z = scene2.zone(id).expect("zone id stable across restore");
        assert_eq!(z.trap_count(), 6);
        assert!(scene2.shape(area).is_some(), "backing shape round-trips");
    }

    #[test]
    fn edit_zone_set_name_keeps_traps_and_updates_label() {
        let mut scene = Scene::new();
        let id = stored_grid_zone(&mut scene, 3, 2); // 6 traps, named "Z"
        scene.edit_zone(id, |z, s| z.set_name(s, "Readout"));
        assert_eq!(scene.zone(id).unwrap().name(), Some("Readout"));
        // Editing a zone never touches its (now independent) traps.
        assert_eq!(scene.zone(id).unwrap().trap_count(), 6);
        assert_eq!(scene.trap_count(), 6);
        // The rendered label shape carries the new text.
        let label = scene.zone(id).unwrap().label_id.unwrap();
        assert!(matches!(
            &scene.shape(label).unwrap().kind,
            ShapeKind::Text { text, .. } if text == "Readout"
        ));
    }

    #[test]
    fn remove_zone_drops_its_backing_shapes() {
        let mut scene = Scene::new();
        let id = stored_grid_zone(&mut scene, 2, 2);
        let (area, label) = {
            let z = scene.zone(id).unwrap();
            (z.shape_id, z.label_id)
        };
        let shapes_before = scene.shape_count();
        scene.remove_zone(id);
        assert_eq!(scene.zone_count(), 0);
        assert!(scene.shape(area).is_none());
        assert!(label.is_none_or(|l| scene.shape(l).is_none()));
        assert!(scene.shape_count() < shapes_before);
        // Member traps are scene entities and remain.
        assert_eq!(scene.trap_count(), 4);
    }
}
