// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! The [`Scene`] container and its tightly-coupled core methods.
//!
//! The remaining functionality is distributed across cohesive submodules,
//! each contributing its own `impl Scene` block:
//!
//! | Submodule | Responsibility |
//! |-----------|----------------|
//! | [`entities`] | `add_*`, `remove_*`, getters, iterators, counts. |
//! | [`mutations`] | Instant `set_*` property writes. |
//! | [`animations`] | `animate_*` tweens — appended to the session timeline. |
//! | [`camera`] | Camera accessors, `fit_to_content`, `animate_camera_*`. |
//! | [`playback`] | Append to the schedule, `seek`/`advance` the cursor, `apply_timeline`. |
//! | [`selection`] | Selection add / remove / toggle / query / style. |

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};
use slotmap::SlotMap;

use crate::playback::Playhead;
use crate::selection::{SelectableEntity, SelectionStyle};
use crate::frame::Frame;
use crate::{
    Atom, AtomId, Color, DrawMode, ResolvedAtomStyle, ResolvedTrapStyle,
    SeqAtomId, SeqShapeId, SeqTrapId, ShapeId, Theme, Trap, TrapId,
};

mod animations;
mod base;
mod camera;
mod edit;
mod entities;
mod group;
mod mutations;
mod objects;
mod playback;
mod selection;

/// The central scene container.
///
/// A `Scene` holds traps, atoms, shapes, and a camera, and plays a single
/// session timeline: both `animate_*` tweens and compiled sequences append to
/// it, and the displayed state is derived from a base [`Frame`] plus the
/// timeline at the cursor. The scene is a pure function of its cursor —
/// [`seek`](Self::seek) sets it; a driver (the viewer) advances it over time.
///
/// # Ownership
///
/// For interactive viewing the scene is typically wrapped in
/// `Arc<Mutex<Scene>>` so both the caller and the viewer thread can access it.
/// All mutation methods take `&mut self`.
pub struct Scene {
    /// The **evaluated** frame — the live entities, first-class objects, camera,
    /// background, theme, and units derived at the current cursor
    /// (`base ⊕ timeline @ cursor`), recomputed on every [`seek`](Self::seek).
    /// This is a render cache, not authored state — [`base`](Self::base) is the
    /// source of truth. While no timeline is active it *is* the authored state
    /// (edits land here directly). The [`Scene`] reaches fields through
    /// `self.evaluated.<field>`; `base` is the same `Frame` type, so they share
    /// one field set.
    pub(crate) evaluated: Frame,
    /// Transient overlay shapes for gates active at the current cursor, rebuilt
    /// on every seek from the timeline + live trap positions. Not persisted, not
    /// picked — the renderers draw it on top of the scene's own shapes.
    pub(crate) gate_overlays: Vec<crate::Shape>,
    /// Transient dashed move paths for the current cursor (see
    /// [`PathPreview`](crate::PathPreview)), rebuilt with the gate overlays.
    pub(crate) path_overlays: Vec<crate::Shape>,
    /// Binding conflicts at the current cursor (an atom grabbed while already
    /// held), recomputed on every seek alongside the displayed frame. Not
    /// persisted; an editor reads it to warn. See [`Scene::binding_conflicts`].
    pub(crate) binding_conflicts: Vec<crate::BindingConflict>,
    /// The active schedule and cursor. `None` while the scene is being authored
    /// (the live entity maps *are* the base then). Transport (speed, play/pause)
    /// is not here — it belongs to a driver ([`Transport`](crate::Transport)).
    pub(crate) playhead: Option<Playhead>,
    /// The authored `t = 0` entity state the timeline derives from, keyed by
    /// live entity id (see [`BaseState`](base::BaseState)). Captured when a
    /// timeline first starts; `None` while the scene is being authored (the
    /// live entity maps *are* the base then). Seek and reset restore the live
    /// maps from it, then replay the timeline up to the cursor, so the
    /// displayed state is always a pure function of time.
    pub(crate) base: Option<base::BaseState>,
    /// Document-scoped mint for sequence-spawned entity handles. Each appended
    /// sequence's local ids are remapped into this namespace so spawn handles
    /// stay unique across the whole session timeline.
    pub(crate) seq_atom_ids: SlotMap<SeqAtomId, ()>,
    pub(crate) seq_trap_ids: SlotMap<SeqTrapId, ()>,
    pub(crate) seq_shape_ids: SlotMap<SeqShapeId, ()>,
    /// Live symbolic → real key map for sequence-spawned atoms currently
    /// materialized in `atoms`. Rebuilt from the timeline on seek/reset.
    pub(crate) live_seq_atoms: HashMap<SeqAtomId, AtomId>,
    pub(crate) live_seq_traps: HashMap<SeqTrapId, TrapId>,
    pub(crate) live_seq_shapes: HashMap<SeqShapeId, ShapeId>,
    pub(crate) trajectories: HashMap<AtomId, Vec<Vec3>>,
    pub(crate) record_trajectories: bool,
    /// Currently selected entities.
    pub(crate) selection: HashSet<SelectableEntity>,
    /// Visual style for selection highlights.
    pub(crate) selection_style: SelectionStyle,
    /// Cached draw mode, kept in sync with `frame.theme` via
    /// [`Scene::set_theme`] / [`Scene::apply_theme`]. Derived state, not
    /// persisted — recomputed from the theme on restore.
    pub(crate) draw_mode: DrawMode,
    /// Events the active timeline crossed since the last
    /// [`Scene::drain_timeline_events`], in crossing order.
    pub(crate) pending_events: Vec<crate::FiredEvent>,
}

impl Scene {
    /// Create an empty scene with a default orthographic camera and
    /// [`Theme::dark`] as the active theme.
    pub fn new() -> Self {
        let theme = Theme::dark();
        let draw_mode = theme.draw_mode();
        Self {
            evaluated: Frame::empty(theme),
            gate_overlays: Vec::new(),
            path_overlays: Vec::new(),
            binding_conflicts: Vec::new(),
            playhead: None,
            base: None,
            seq_atom_ids: SlotMap::with_key(),
            seq_trap_ids: SlotMap::with_key(),
            seq_shape_ids: SlotMap::with_key(),
            live_seq_atoms: HashMap::new(),
            live_seq_traps: HashMap::new(),
            live_seq_shapes: HashMap::new(),
            trajectories: HashMap::new(),
            record_trajectories: false,
            selection: HashSet::new(),
            selection_style: SelectionStyle::default(),
            draw_mode,
            pending_events: Vec::new(),
        }
    }

    /// Get the background clear colour.
    pub fn background(&self) -> &Color {
        &self.evaluated.background
    }

    /// Set the background clear colour.
    pub fn set_background(&mut self, color: Color) {
        self.evaluated.background = color;
        self.rebuild_path_overlays();
    }

    // Theme

    /// The active theme. Entity styles with `None` fields resolve from this.
    pub fn theme(&self) -> &Theme {
        &self.evaluated.theme
    }

    /// The cached [`DrawMode`] derived from the active theme.
    pub fn draw_mode(&self) -> &DrawMode {
        &self.draw_mode
    }

    /// Override the [`DrawMode`] independently of the theme.
    ///
    /// Useful to switch into [`DrawMode::Ccd`] with custom
    /// [`CcdParams`](crate::CcdParams) without changing the theme, or to
    /// tweak CCD parameters at runtime. The next call to
    /// [`Scene::set_theme`] / [`Scene::apply_theme`] will overwrite this.
    pub fn set_draw_mode(&mut self, mode: DrawMode) {
        self.draw_mode = mode;
    }

    /// Mutable access to the active [`DrawMode`] for in-place tweaks
    /// (e.g. changing a single [`CcdParams`](crate::CcdParams) field).
    pub fn draw_mode_mut(&mut self) -> &mut DrawMode {
        &mut self.draw_mode
    }

    /// Set how gate outlines move while a gate fires, for every gate that does
    /// not override it in its [`GateStyle`](crate::GateStyle). `amplitude` is a
    /// fraction of the outline's size. Changes the active theme, so a later
    /// [`set_theme`](Self::set_theme) replaces it.
    ///
    /// ```
    /// use atomdance_scene::{GateAnimation, Scene};
    ///
    /// let mut scene = Scene::new();
    /// scene.set_gate_animation(GateAnimation::Pulse, 0.15); // gentle breathing
    /// assert_eq!(scene.theme().gate_animation, GateAnimation::Pulse);
    /// ```
    pub fn set_gate_animation(&mut self, kind: crate::GateAnimation, amplitude: f32) {
        self.evaluated.theme.gate_animation = kind;
        self.evaluated.theme.gate_animation_amplitude = amplitude;
        self.rebuild_gate_overlays();
    }

    /// Swap the active theme and update [`Scene::draw_mode`] / background.
    ///
    /// Entities keep their per-field overrides — fields left as `None`
    /// automatically pick up the new theme, fields with explicit `Some(_)`
    /// values stay as they are. Use [`Scene::apply_theme`] to additionally
    /// clear every override and reset entities to the theme.
    pub fn set_theme(&mut self, theme: Theme) {
        self.evaluated.background = theme.background;
        self.draw_mode = theme.draw_mode();
        self.evaluated.theme = theme;
        self.rebuild_path_overlays();
    }

    /// Swap the theme *and* clear every per-field style override on every
    /// entity, resetting all atoms and traps to the new theme's defaults.
    ///
    /// Non-theme fields (atom border, entity labels) are preserved.
    pub fn apply_theme(&mut self, theme: Theme) {
        for (_, atom) in self.evaluated.atoms.iter_mut() {
            atom.style.color = None;
            atom.style.radius = None;
            atom.style.shape = None;
            atom.style.opacity = None;
            atom.style.glow = None;
            atom.style.glow_radius = None;
            atom.style.glow_core = None;
        }
        for (_, trap) in self.evaluated.traps.iter_mut() {
            trap.style.color = None;
            trap.style.radius = None;
            trap.style.shape = None;
            trap.style.opacity = None;
            trap.style.stroke_width = None;
            trap.style.glow = None;
            trap.style.glow_radius = None;
            trap.style.glow_core = None;
        }
        self.set_theme(theme);
    }

    /// Resolve an atom's style against the active theme.
    ///
    /// Convenience wrapper over
    /// [`AtomStyle::resolve`](crate::AtomStyle::resolve).
    ///
    /// Each field comes from the atom's own style if set, else from its
    /// [`Role`](crate::Role), else from the theme.
    pub fn resolve_atom_style(&self, atom: &Atom) -> ResolvedAtomStyle {
        match atom.role.and_then(|r| self.evaluated.roles.get(r)) {
            Some(role) => atom.style.or(&role.style).resolve(&self.evaluated.theme),
            None => atom.style.resolve(&self.evaluated.theme),
        }
    }

    /// Give an atom a [`Role`](crate::Role), or clear it with `None`. Returns
    /// `false` if the atom or the role does not exist.
    pub fn set_atom_role(&mut self, atom: AtomId, role: Option<crate::RoleId>) -> bool {
        if role.is_some_and(|r| !self.evaluated.roles.contains_key(r)) {
            return false;
        }
        let Some(a) = self.evaluated.atoms.get_mut(atom) else { return false };
        a.role = role;
        // Keep the authored base in step, so a seek does not undo it.
        if let Some(base) = self.base.as_mut().and_then(|b| b.atoms.get_mut(atom)) {
            base.role = role;
        }
        true
    }

    /// Resolve a trap's style against the active theme, using the trap's
    /// [`TrapKind`](crate::TrapKind) to choose between static trap and
    /// dynamic tweezer defaults.
    pub fn resolve_trap_style(&self, trap: &Trap) -> ResolvedTrapStyle {
        trap.style.resolve(&self.evaluated.theme, trap.kind)
    }

    // Zone colour cycle

    /// Next colour in the theme's zone cycle, advancing the position.
    ///
    /// Successive calls walk [`Theme::zone_cycle`] and wrap around. Used to
    /// give each new zone a distinct overlay colour without the caller
    /// picking one. Returns [`Color::WHITE`] if the theme's cycle is empty.
    pub fn next_zone_color(&mut self) -> Color {
        let cycle = &self.evaluated.theme.zone_cycle;
        if cycle.is_empty() {
            return Color::WHITE;
        }
        let color = cycle[self.evaluated.zone_cycle_index % cycle.len()];
        self.evaluated.zone_cycle_index = self.evaluated.zone_cycle_index.wrapping_add(1);
        color
    }

    /// The colour [`Scene::next_zone_color`] would return next, without
    /// advancing the cycle.
    pub fn peek_zone_color(&self) -> Color {
        let cycle = &self.evaluated.theme.zone_cycle;
        if cycle.is_empty() {
            Color::WHITE
        } else {
            cycle[self.evaluated.zone_cycle_index % cycle.len()]
        }
    }

    /// Reset the zone colour cycle back to its first colour.
    pub fn reset_zone_cycle(&mut self) {
        self.evaluated.zone_cycle_index = 0;
    }

    /// The physical length scale in micrometres per scene coordinate unit, if
    /// set (the analogue of the microseconds-per-time-unit in
    /// [`time_unit`](Self::time_unit)).
    pub fn length_scale_um(&self) -> Option<f32> {
        self.evaluated.length_unit_um
    }

    /// Set the physical length scale: micrometres per scene coordinate unit.
    /// A non-positive value clears it.
    pub fn set_length_scale(&mut self, micrometers_per_unit: f32) {
        self.evaluated.length_unit_um =
            (micrometers_per_unit.is_finite() && micrometers_per_unit > 0.0).then_some(micrometers_per_unit);
    }

    /// The time unit as `(label, microseconds-per-time-unit)`, if set.
    ///
    /// The label (e.g. `"µs"`) is cosmetic; the microsecond value records the
    /// physical convention a [`Trajectory`](crate::trajectory::Trajectory) was
    /// authored in. Neither affects geometry — see [`Scene::set_time_scale`]
    /// for the playback-speed knob.
    pub fn time_unit(&self) -> Option<(&str, f32)> {
        match (&self.evaluated.time_unit_label, self.evaluated.time_unit_us) {
            (Some(label), Some(us)) => Some((label.as_str(), us)),
            (Some(label), None) => Some((label.as_str(), 1.0)),
            _ => None,
        }
    }

    /// Set the time unit: a display `label` and `microseconds` per scene
    /// time-unit. An empty label clears it.
    pub fn set_time_unit(&mut self, label: impl Into<String>, microseconds: f32) {
        let s = label.into();
        if s.is_empty() {
            self.evaluated.time_unit_label = None;
            self.evaluated.time_unit_us = None;
        } else {
            self.evaluated.time_unit_label = Some(s);
            self.evaluated.time_unit_us = Some(microseconds);
        }
    }

    /// Clear the time unit.
    pub fn clear_time_unit(&mut self) {
        self.evaluated.time_unit_label = None;
        self.evaluated.time_unit_us = None;
    }

    /// Scene time-units advanced per wall-clock second of playback (a driver scales
    /// its [`Scene::advance`] steps by this).
    pub fn time_scale(&self) -> f32 {
        self.evaluated.time_scale
    }

    /// Set the playback time scale — scene time-units advanced per wall-clock
    /// second.
    ///
    /// At `1.0`, one time-unit elapses per real second (a 120 µs trajectory,
    /// times in µs, would take 120 s). Raise it to compress a long protocol
    /// into a watchable span — e.g. `30.0` plays that 120 µs run in ~4 s.
    /// Non-finite or non-positive values are ignored.
    pub fn set_time_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.evaluated.time_scale = scale;
        }
    }

    // Trajectory recording

    /// Enable or disable trajectory recording.
    ///
    /// When enabled, each visible atom's position is sampled on every
    /// [`advance`](Self::advance) and stored. The renderer draws these as fading trails behind atoms.
    pub fn set_record_trajectories(&mut self, enabled: bool) {
        self.record_trajectories = enabled;
        if !enabled {
            self.trajectories.clear();
        }
    }

    /// Whether trajectory recording is active.
    pub fn record_trajectories(&self) -> bool {
        self.record_trajectories
    }

    /// Clear all recorded trajectories.
    pub fn clear_trajectories(&mut self) {
        self.trajectories.clear();
    }

    /// Access recorded trajectories (for rendering).
    pub fn trajectories(&self) -> &HashMap<AtomId, Vec<Vec3>> {
        &self.trajectories
    }

    // Queries

    /// Find the nearest visible atom to a world-space point.
    /// Returns `(id, squared-distance)` or `None` if no visible atoms exist.
    pub fn nearest_atom(&self, point: Vec2) -> Option<(AtomId, f32)> {
        self.evaluated.atoms
            .iter()
            .filter(|(_, a)| a.visible)
            .map(|(id, a)| {
                let d2 = (a.position.truncate() - point).length_squared();
                (id, d2)
            })
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    }

    // Snapshot / restore

    /// Capture a snapshot of all entities, camera, background, and active theme.
    ///
    /// Does not capture animations, playback, or trajectories.
    pub fn snapshot(&self) -> Frame {
        self.evaluated.clone()
    }

    /// The authored base frame: the figure the active timeline animates, or the
    /// current snapshot when no timeline is loaded. This is the [`Frame`] to
    /// pair with [`timeline`](Self::timeline) when saving a composition.
    ///
    /// Derived from the live frame: transient sequence-spawned entities are
    /// dropped and the fields the timeline animates (positions, visibility,
    /// colours, AOD tones, ...) are rewound to their authored baseline, the same
    /// way a seek rewinds them. Everything else, including edits made after the
    /// timeline attached, is kept as it is now, so nothing authored is lost or
    /// saved stale.
    pub fn base_frame(&self) -> Frame {
        let Some(base) = self.base.as_ref() else { return self.snapshot() };
        let mut frame = self.evaluated.clone();
        for id in self.live_seq_atoms.values() {
            frame.atoms.remove(*id);
        }
        for id in self.live_seq_traps.values() {
            frame.traps.remove(*id);
        }
        for id in self.live_seq_shapes.values() {
            frame.shapes.remove(*id);
        }
        base.rewind(&mut frame, self.timeline());
        frame
    }

    /// Restore a previously captured snapshot.
    ///
    /// Stops all in-flight animations and timeline playback. Entity IDs from
    /// the snapshot become valid again; IDs created after the snapshot was
    /// taken become invalid.
    pub fn restore(&mut self, snapshot: &Frame) {
        self.drop_schedule();
        self.trajectories.clear();
        self.selection.clear();

        self.evaluated = snapshot.clone();
        // `draw_mode` is derived, not stored in the frame — recompute it.
        self.draw_mode = self.evaluated.theme.draw_mode();
    }

    /// Remove every entity, animation, and playback state.
    pub fn clear(&mut self) {
        self.evaluated.clear_entities();
        self.drop_schedule();
        self.trajectories.clear();
        self.selection.clear();
    }

    /// Detach the timeline and everything derived from it: the base, the spawn
    /// handle namespace, live spawn maps, pending events, and the per-cursor
    /// overlays and conflicts. Leaves the live frame and trajectories alone;
    /// callers decide what the frame becomes.
    pub(crate) fn drop_schedule(&mut self) {
        self.playhead = None;
        self.base = None;
        self.seq_atom_ids = SlotMap::with_key();
        self.seq_trap_ids = SlotMap::with_key();
        self.seq_shape_ids = SlotMap::with_key();
        self.live_seq_atoms.clear();
        self.live_seq_traps.clear();
        self.live_seq_shapes.clear();
        self.pending_events.clear();
        self.gate_overlays.clear();
        self.path_overlays.clear();
        self.binding_conflicts.clear();
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Atom, CameraMode, Color, Easing, Shape, ShapeStyle, Trap, TrapKind,
        Transition, Sequence,
    };
    use glam::{Vec2, Vec3};

    #[test]
    fn scene_new_is_empty() {
        let scene = Scene::new();
        assert_eq!(scene.trap_count(), 0);
        assert_eq!(scene.atom_count(), 0);
        assert!(matches!(
            scene.camera().mode,
            CameraMode::Orthographic { .. }
        ));
    }

    #[test]
    fn next_zone_color_cycles_and_wraps() {
        let mut scene = Scene::new();
        let n = scene.theme().zone_cycle.len();
        assert!(n >= 2);
        let first = scene.peek_zone_color();
        assert_eq!(first, scene.next_zone_color());
        // The second colour differs from the first, and after a full lap we
        // return to the start.
        assert_ne!(first, scene.next_zone_color());
        for _ in 2..n {
            scene.next_zone_color();
        }
        assert_eq!(first, scene.next_zone_color());
    }

    #[test]
    fn snapshot_preserves_zone_cycle_position() {
        let mut scene = Scene::new();
        scene.next_zone_color();
        scene.next_zone_color();
        let expected = scene.peek_zone_color();

        let snap = scene.snapshot();
        scene.next_zone_color();
        scene.restore(&snap);

        assert_eq!(scene.peek_zone_color(), expected);
    }

    #[test]
    fn add_and_remove_trap() {
        let mut scene = Scene::new();
        let id = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        assert_eq!(scene.trap_count(), 1);
        let removed = scene.remove_trap(id);
        assert!(removed.is_some());
        assert_eq!(scene.trap_count(), 0);
    }

    #[test]
    fn add_and_remove_atom() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        assert_eq!(scene.atom_count(), 1);
        let removed = scene.remove_atom(id);
        assert!(removed.is_some());
        assert_eq!(scene.atom_count(), 0);
    }

    #[test]
    fn add_and_remove_shape() {
        let mut scene = Scene::new();
        let id = scene.add_shape(Shape::rect(
            Vec3::ZERO,
            Vec3::new(1.0, 1.0, 0.0),
            ShapeStyle::default(),
        ));
        assert!(scene.shape(id).is_some());
        let removed = scene.remove_shape(id);
        assert!(removed.is_some());
        assert!(scene.shape(id).is_none());
    }

    #[test]
    fn remove_nonexistent_trap_returns_none() {
        let mut scene = Scene::new();
        let id = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        scene.remove_trap(id);
        assert!(scene.remove_trap(id).is_none());
    }

    #[test]
    fn remove_nonexistent_atom_returns_none() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.remove_atom(id);
        assert!(scene.remove_atom(id).is_none());
    }

    #[test]
    fn clear_removes_everything() {
        let mut scene = Scene::new();
        scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        scene.add_trap(Trap::new(Vec3::X, TrapKind::Dynamic));
        scene.add_atom(Atom::new(Vec3::ZERO));
        scene.add_atom(Atom::new(Vec3::Y));
        scene.add_shape(Shape::circle(Vec3::ZERO, 1.0, ShapeStyle::default()));
        // First-class objects must clear too, not just their backing shapes.
        scene.add_aod(crate::Aod::new(Vec3::ZERO, vec![0.0, 1.0], vec![0.0], crate::TrapStyle::default()));
        scene.add_gate(crate::Gate::new("CZ"));
        let a = scene.add_atom(Atom::new(Vec3::X));
        scene.add_group(crate::Group::new(vec![crate::GroupMember::Atom(a)]));
        let wp = crate::Waypoint::new(&mut scene, Vec3::ZERO, Some("A"));
        scene.add_waypoint(wp);
        scene.add_role(crate::Role::new("data", crate::AtomStyle::default()));
        scene.clear();
        assert_eq!(scene.trap_count(), 0);
        assert_eq!(scene.atom_count(), 0);
        assert_eq!(scene.shapes().count(), 0);
        assert_eq!(scene.aod_count(), 0, "clear must drop AODs");
        assert_eq!(scene.gate_count(), 0, "clear must drop gates");
        assert_eq!(scene.group_count(), 0, "clear must drop groups");
        assert_eq!(scene.waypoint_count(), 0, "clear must drop waypoints");
        assert_eq!(scene.role_count(), 0, "clear must drop roles");
    }

    #[test]
    fn dropping_the_timeline_drops_the_overlays() {
        let drops: [fn(&mut Scene); 4] =
            [Scene::stop, Scene::commit, Scene::reset_playback, |s| s.restore(&s.base_frame())];
        for drop in drops {
            let mut scene = Scene::new();
            let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
            let g = scene.add_gate(crate::Gate::new("CZ"));
            let mut seq = crate::Sequence::new(10.0);
            seq.gate(g, vec![vec![t]], 1.0);
            scene.append(&seq).unwrap();
            scene.seek(0.5);
            assert!(!scene.gate_overlays().is_empty());
            drop(&mut scene);
            assert!(scene.gate_overlays().is_empty());
        }
    }

    #[test]
    fn set_trap_position() {
        let mut scene = Scene::new();
        let id = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        scene.set_trap_position(id, Vec3::new(5.0, 3.0, 0.0));
        let trap = scene.trap(id).unwrap();
        assert!((trap.position - Vec3::new(5.0, 3.0, 0.0)).length() < 0.01);
    }

    #[test]
    fn set_atom_position() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_atom_position(id, Vec3::new(5.0, 3.0, 0.0));
        let atom = scene.atom(id).unwrap();
        assert!((atom.position - Vec3::new(5.0, 3.0, 0.0)).length() < 0.01);
    }

    #[test]
    fn set_atom_color() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_atom_color(id, Color::RED);
        let atom = scene.atom(id).unwrap();
        assert_eq!(atom.style.color, Some(Color::RED));
    }

    #[test]
    fn set_atom_visible() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        assert!(scene.atom(id).unwrap().visible);
        scene.set_atom_visible(id, false);
        assert!(!scene.atom(id).unwrap().visible);
    }

    #[test]
    fn set_trap_visible() {
        let mut scene = Scene::new();
        let id = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        assert!(scene.trap(id).unwrap().visible);
        scene.set_trap_visible(id, false);
        assert!(!scene.trap(id).unwrap().visible);
    }

    #[test]
    fn tick_advances_animation() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(id, Vec3::new(10.0, 0.0, 0.0), 1.0);
        scene.advance(0.5);
        let pos = scene.atom(id).unwrap().position;
        assert!(
            (pos.x - 5.0).abs() < 0.01,
            "expected x~5.0, got {}",
            pos.x
        );
    }

    #[test]
    fn tick_completes_animation() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(id, Vec3::new(10.0, 0.0, 0.0), 1.0);
        scene.advance(1.5);
        let pos = scene.atom(id).unwrap().position;
        assert!(
            (pos.x - 10.0).abs() < 0.01,
            "expected x~10.0, got {}",
            pos.x
        );
        assert!(!scene.is_animating());
    }

    #[test]
    fn animate_nonexistent_atom_is_noop() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.remove_atom(id);
        scene.move_atom_in(id, Vec3::new(10.0, 0.0, 0.0), 1.0);
        assert!(!scene.is_animating());
    }

    #[test]
    fn fit_to_content_updates_camera() {
        let mut scene = Scene::new();
        scene.add_trap(Trap::new(Vec3::new(-5.0, -5.0, 0.0), TrapKind::Static));
        scene.add_trap(Trap::new(Vec3::new(5.0, 5.0, 0.0), TrapKind::Static));
        let old_cam = scene.camera().mode;
        scene.fit_to_content(1.0);
        let new_cam = scene.camera().mode;
        assert_ne!(format!("{:?}", old_cam), format!("{:?}", new_cam));
        if let CameraMode::Orthographic { center, zoom, .. } = new_cam {
            assert!((center.x - 0.0).abs() < 0.5, "center.x = {}", center.x);
            assert!((center.y - 0.0).abs() < 0.5, "center.y = {}", center.y);
            assert!(zoom >= 10.0, "zoom = {}", zoom);
        } else {
            panic!("expected Orthographic camera");
        }
    }

    #[test]
    fn fit_to_content_includes_shapes() {
        let center = |s: &Scene| match s.camera().mode {
            CameraMode::Orthographic { center, .. } => center,
            _ => panic!("expected orthographic"),
        };
        let mut atoms_only = Scene::new();
        atoms_only.add_atom(Atom::new(Vec3::ZERO));
        atoms_only.fit_to_content(0.0);

        let mut with_shape = Scene::new();
        with_shape.add_atom(Atom::new(Vec3::ZERO));
        with_shape.add_shape(Shape::circle(Vec3::new(20.0, 0.0, 0.0), 1.0, ShapeStyle::default()));
        with_shape.fit_to_content(0.0);

        assert!(
            center(&with_shape).x > center(&atoms_only).x + 1.0,
            "a far shape must pull the framing toward it"
        );
    }

    #[test]
    fn fit_to_content_empty_scene_is_noop() {
        let mut scene = Scene::new();
        let before = scene.camera().mode;
        scene.fit_to_content(1.0);
        let after = scene.camera().mode;
        assert_eq!(format!("{:?}", before), format!("{:?}", after));
    }

    #[test]
    fn trajectory_recording() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_record_trajectories(true);
        scene.advance(0.016);
        scene.advance(0.016);
        scene.advance(0.016);
        assert!(scene.record_trajectories());
        assert!(!scene.trajectories().is_empty());
        assert!(scene.trajectories().get(&id).unwrap().len() >= 3);
    }

    #[test]
    fn clear_trajectories() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_record_trajectories(true);
        scene.advance(0.016);
        scene.advance(0.016);
        assert!(!scene.trajectories().is_empty());
        scene.clear_trajectories();
        assert!(scene.trajectories().is_empty());
    }

    #[test]
    fn timeline_playback_basic() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(6.0, 0.0, 0.0));
        seq.unbind(atom);

        let tl = seq.compile(&scene).unwrap();
        let dur = tl.total_duration;
        scene.append_timeline(tl);
        scene.advance(dur + 0.1);

        let atom_pos = scene.atom(atom).unwrap().position;
        assert!(
            (atom_pos.x - 6.0).abs() < 0.01,
            "expected atom at x~6.0, got {}",
            atom_pos.x
        );
    }


    #[test]
    fn timeline_seek() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(10.0, 0.0, 0.0));
        seq.unbind(atom);

        let tl = seq.compile(&scene).unwrap();
        let dur = tl.total_duration;
        scene.append_timeline(tl);
        scene.seek(dur);
        let pos = scene.atom(atom).unwrap().position;
        assert!(
            (pos.x - 10.0).abs() < 0.01,
            "expected atom at x~10 after seek to end, got {}",
            pos.x
        );
    }

    #[test]
    fn reset_playback_restores_positions() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(10.0, 0.0, 0.0));
        seq.unbind(atom);

        let tl = seq.compile(&scene).unwrap();
        let dur = tl.total_duration;
        scene.append_timeline(tl);
        scene.advance(dur / 2.0);
        scene.reset_playback();
        let pos = scene.atom(atom).unwrap().position;
        assert!(
            (pos.x - 0.0).abs() < 0.01,
            "expected atom at x~0 after reset, got {}",
            pos.x
        );
    }

    #[test]
    fn nearest_atom_query() {
        let mut scene = Scene::new();
        let a1 = scene.add_atom(Atom::new(Vec3::new(0.0, 0.0, 0.0)));
        let a2 = scene.add_atom(Atom::new(Vec3::new(10.0, 0.0, 0.0)));
        let _a3 = scene.add_atom(Atom::new(Vec3::new(5.0, 5.0, 0.0)));

        let (nearest, _dist) = scene.nearest_atom(Vec2::new(0.1, 0.0)).unwrap();
        assert_eq!(nearest, a1);

        let (nearest, _dist) = scene.nearest_atom(Vec2::new(9.9, 0.0)).unwrap();
        assert_eq!(nearest, a2);
    }

    #[test]
    fn nearest_atom_empty_scene_returns_none() {
        let scene = Scene::new();
        assert!(scene.nearest_atom(Vec2::ZERO).is_none());
    }

    #[test]
    fn remove_entity_clears_its_animations() {
        let mut scene = Scene::new();
        let id = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        scene.move_trap_in(id, Vec3::new(10.0, 0.0, 0.0), 1.0);
        assert!(scene.is_animating());
        scene.remove_trap(id);
        assert!(!scene.is_animating());
    }

    #[test]
    fn timeline_applies_camera_center() {
        let mut scene = Scene::new();
        scene.set_camera(CameraMode::Orthographic {
            center: Vec2::ZERO,
            zoom: 10.0,
            rotation: 0.0,
        });

        let mut seq = Sequence::new(5.0);
        seq.set_camera_center(Vec2::new(5.0, 3.0), Some(1.0));

        let tl = seq.compile(&scene).unwrap();
        scene.append_timeline(tl);
        scene.advance(1.1);

        match scene.camera().mode {
            CameraMode::Orthographic { center, .. } => {
                assert!((center.x - 5.0).abs() < 0.01, "center.x = {}", center.x);
                assert!((center.y - 3.0).abs() < 0.01, "center.y = {}", center.y);
            }
            _ => panic!("expected orthographic"),
        }
    }

    #[test]
    fn timeline_camera_zoom_interpolation() {
        let mut scene = Scene::new();
        scene.set_camera(CameraMode::Orthographic {
            center: Vec2::ZERO,
            zoom: 10.0,
            rotation: 0.0,
        });

        let mut seq = Sequence::new(5.0);
        seq.set_camera_zoom(20.0, Some(1.0));

        let tl = seq.compile(&scene).unwrap();
        scene.append_timeline(tl);
        scene.advance(0.5);

        match scene.camera().mode {
            CameraMode::Orthographic { zoom, .. } => {
                // Midpoint: ~15.0
                assert!((zoom - 15.0).abs() < 0.5, "zoom = {}", zoom);
            }
            _ => panic!("expected orthographic"),
        }
    }

    #[test]
    fn spawn_atom_materializes_in_slotmap() {
        let mut scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        let sa = seq.spawn_atom(Atom::new(Vec3::new(1.0, 2.0, 0.0)), None);
        seq.move_atom(sa, Vec3::new(4.0, 0.0, 0.0)); // 1 -> 5

        let tl = seq.compile(&scene).unwrap();
        let dur = tl.total_duration;
        assert_eq!(scene.atom_count(), 0, "no atoms before play");
        scene.append_timeline(tl);
        // Tiny tick to cross the spawn event at t=0.
        scene.advance(0.001);
        assert_eq!(scene.atom_count(), 1, "atom spawned after tick");
        scene.advance(dur + 0.1);
        // Atom ended at target position.
        let (_id, only) = scene.atoms().next().expect("atom exists");
        assert!((only.position.x - 5.0).abs() < 0.05, "atom at target, got x={}", only.position.x);
    }

    #[test]
    fn spawn_despawn_seek_round_trip() {
        let mut scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        // Push spawn to a non-zero time by prepending a camera tween.
        seq.set_camera_center(Vec2::new(1.0, 0.0), Some(1.0));
        seq.barrier();
        let sa = seq.spawn_atom(Atom::new(Vec3::ZERO), None);
        seq.move_atom(sa, Vec3::new(3.0, 0.0, 0.0));
        seq.despawn_atom(sa, None);

        let tl = seq.compile(&scene).unwrap();
        scene.append_timeline(tl);
        let dur = scene.timeline_duration();

        // Before the post-barrier spawn: no atoms.
        scene.seek(0.5);
        assert_eq!(scene.atom_count(), 0, "before spawn@barrier");

        // Just after spawn (atom live, move not yet complete).
        scene.seek(1.1);
        assert_eq!(scene.atom_count(), 1, "spawn fired");

        // After despawn at end of timeline.
        scene.seek(dur);
        assert_eq!(scene.atom_count(), 0, "despawn fired");

        // Rewind to between spawn and despawn again.
        scene.seek(1.1);
        assert_eq!(scene.atom_count(), 1, "rewind re-materializes");
    }

    #[test]
    fn hide_show_toggles_scene_owned_atom_visibility() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        assert!(scene.atom(a).unwrap().visible);

        // Use a set_color tween between Hide and Show to put them at
        // different times so the order is observable mid-playback.
        let mut seq = Sequence::new(5.0);
        seq.hide_atom(a, None);
        seq.set_color(a, Color::RED, Some(1.0));
        seq.show_atom(a, None);
        let tl = seq.compile(&scene).unwrap();
        let dur = tl.total_duration;
        assert!(dur >= 1.0);
        scene.append_timeline(tl);

        // After Hide event but before Show (inside the set_color window).
        scene.advance(0.5);
        assert!(!scene.atom(a).unwrap().visible, "hide crossed, show not yet");

        // After Show event at end of timeline.
        scene.advance(dur + 0.1);
        assert!(scene.atom(a).unwrap().visible, "show crossed → visible");
    }

    #[test]
    fn spawn_despawn_bounded_slotmap_growth() {
        // Chained through barriers so spawns are strictly sequential — at
        // most one atom live at any moment, even across many cycles.
        let mut scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        for i in 0..50 {
            let sa = seq.spawn_atom(Atom::new(Vec3::new(i as f32, 0.0, 0.0)), None);
            seq.move_atom(sa, Vec3::new(i as f32 + 0.1, 0.0, 0.0));
            seq.despawn_atom(sa, None);
            seq.barrier();
        }
        let tl = seq.compile(&scene).unwrap();
        let dur = tl.total_duration;
        scene.append_timeline(tl);
        let steps = 500;
        let dt = dur / steps as f32;
        let mut max_seen = 0;
        for _ in 0..steps {
            scene.advance(dt);
            if scene.atom_count() > max_seen { max_seen = scene.atom_count(); }
        }
        assert!(max_seen <= 1, "at most 1 atom live at any tick, saw {max_seen}");
        scene.advance(0.1);
        assert_eq!(scene.atom_count(), 0);
    }

    #[test]
    fn imperative_spawn_despawn_at_cursor() {
        // The Animate-mode path: spawn/despawn straight onto the live timeline
        // at the cursor, no Sequence compile. The fades give the timeline extent
        // so the cursor can advance to author the despawn (as scrubbing would).
        let mut scene = Scene::new();
        let sa = scene.spawn_atom_at(Atom::new(Vec3::new(2.0, 0.0, 0.0)), Some(1.0));
        scene.seek(0.5);
        assert_eq!(scene.atom_count(), 1, "spawned at cursor, fading in");

        // The transient live key resolves back to the stable spawn handle.
        let id = scene.resolve_atom(sa).expect("materialized");
        assert_eq!(scene.atom_ref(id), crate::AtomRef::Seq(sa));

        // Despawn at the end of the fade-in, itself fading out over 0.5s.
        scene.seek(1.0);
        scene.despawn_atom_at(sa, Some(0.5));
        scene.seek(1.5);
        assert_eq!(scene.atom_count(), 0, "despawned");
        scene.seek(0.7);
        assert_eq!(scene.atom_count(), 1, "rewind re-materializes");
    }

    #[test]
    fn concurrent_spawns_get_distinct_live_ids() {
        // Two spawns at the same cursor must materialize as two distinct atoms;
        // a seq-id clash would merge them into one.
        let mut scene = Scene::new();
        let a = scene.spawn_atom_at(Atom::new(Vec3::new(0.0, 0.0, 0.0)), Some(1.0));
        let b = scene.spawn_atom_at(Atom::new(Vec3::new(5.0, 0.0, 0.0)), Some(1.0));
        scene.seek(0.5);
        assert_eq!(scene.atom_count(), 2, "both spawned");
        let ia = scene.resolve_atom(a).expect("a live");
        let ib = scene.resolve_atom(b).expect("b live");
        assert_ne!(ia, ib, "distinct live ids");
    }

    #[test]
    fn spawn_then_move_lands_on_spawn_track() {
        // Moving a spawned atom by its live id must author on its stable Seq
        // track (via atom_owner), not the transient per-seek key — else the move
        // is orphaned and the position never changes.
        let mut scene = Scene::new();
        let sa = scene.spawn_atom_at(Atom::new(Vec3::ZERO), Some(1.0));
        scene.seek(1.0);
        let id = scene.resolve_atom(sa).expect("materialized");
        scene.move_atom_in(id, Vec3::new(3.0, 0.0, 0.0), 1.0);
        scene.seek(2.0);
        let id = scene.resolve_atom(sa).expect("still live");
        assert!((scene.atom(id).unwrap().position.x - 3.0).abs() < 0.05, "move landed on the spawn track");
    }

    #[test]
    fn direct_timeline_concurrent_spawns_and_trap() {
        // next_seq_key hands distinct local ids; the remap on play keeps them
        // distinct. Also covers trap spawn.
        use crate::{Timeline, TrapKind};
        let mut tl = Timeline::new();
        let a = tl.spawn_atom(Atom::new(Vec3::ZERO), 0.0, None);
        let b = tl.spawn_atom(Atom::new(Vec3::new(5.0, 0.0, 0.0)), 0.0, None);
        assert_ne!(a, b, "distinct local seq ids");
        tl.spawn_trap(Trap::new(Vec3::new(1.0, 0.0, 0.0), TrapKind::Dynamic), 0.0, None);

        let mut scene = Scene::new();
        scene.append_timeline(tl);
        scene.seek(0.01);
        assert_eq!(scene.atom_count(), 2, "two distinct atoms");
        assert_eq!(scene.trap_count(), 1, "trap spawned");
    }

    #[test]
    fn direct_timeline_spawn_despawn() {
        // Hand-built timeline (the direct authoring path) can spawn and despawn.
        use crate::Timeline;
        let mut tl = Timeline::new();
        let sa = tl.spawn_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)), 1.0, None);
        tl.despawn_atom(sa, 2.0, None);

        let mut scene = Scene::new();
        scene.append_timeline(tl);
        scene.seek(0.5);
        assert_eq!(scene.atom_count(), 0, "before spawn");
        scene.seek(1.5);
        assert_eq!(scene.atom_count(), 1, "spawned");
        scene.seek(2.0);
        assert_eq!(scene.atom_count(), 0, "despawned");
    }

    // Scene-owned atom, trap and shape after a despawn fading over 1.0..1.5:
    // present before, mid-fade at 1.25, hidden after, back after seeking earlier.
    fn assert_scene_owned_despawned(scene: &mut Scene, a: AtomId, t: TrapId, s: ShapeId) {
        scene.seek(0.5);
        assert!(scene.atom(a).unwrap().visible && scene.trap(t).unwrap().visible && scene.shape(s).unwrap().visible);
        scene.seek(1.25);
        assert!(scene.atom(a).unwrap().visible, "still there mid-fade");
        let op = scene.atom(a).unwrap().style.opacity.unwrap_or(1.0);
        assert!(op > 0.1 && op < 0.9, "atom fading, opacity {op}");
        let i = scene.trap(t).unwrap().intensity;
        assert!(i > 0.1 && i < 0.9, "trap fading, intensity {i}");
        let so = scene.shape(s).unwrap().style.opacity;
        assert!(so > 0.1 && so < 0.9, "shape fading, opacity {so}");
        scene.seek(2.0);
        assert!(!scene.atom(a).unwrap().visible && !scene.trap(t).unwrap().visible && !scene.shape(s).unwrap().visible);
        assert_eq!((scene.atom_count(), scene.trap_count()), (1, 1), "still in the base frame");
        scene.seek(0.5);
        assert!(scene.atom(a).unwrap().visible && scene.trap(t).unwrap().visible && scene.shape(s).unwrap().visible);
    }

    fn scene_owned_trio() -> (Scene, AtomId, TrapId, ShapeId) {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let t = scene.add_trap(Trap::new(Vec3::X, crate::TrapKind::Static));
        let s = scene.add_shape(crate::Shape::circle(Vec3::ZERO, 1.0, crate::ShapeStyle::default()));
        (scene, a, t, s)
    }

    #[test]
    fn sequence_despawn_hides_scene_owned() {
        let (mut scene, a, t, s) = scene_owned_trio();
        let mut seq = Sequence::new(5.0);
        seq.wait_all(1.0);
        seq.despawn_atom(a, Some(0.5)).despawn_trap(t, Some(0.5)).despawn_shape(s, Some(0.5));
        seq.wait_all(1.0);
        scene.append(&seq).unwrap();
        assert_scene_owned_despawned(&mut scene, a, t, s);
    }

    #[test]
    fn timeline_despawn_hides_scene_owned() {
        let (mut scene, a, t, s) = scene_owned_trio();
        let mut tl = crate::Timeline::new();
        tl.despawn_atom(a, 1.0, Some(0.5));
        tl.despawn_trap(t, 1.0, Some(0.5));
        tl.despawn_shape(s, 1.0, Some(0.5));
        scene.append_timeline(tl);
        assert_scene_owned_despawned(&mut scene, a, t, s);
    }

    #[test]
    fn despawn_at_cursor_hides_scene_owned() {
        let (mut scene, a, t, s) = scene_owned_trio();
        // A slow spawn fade gives the timeline extent so the cursor can reach 1.0.
        scene.spawn_atom_at(Atom::new(Vec3::splat(9.0)), Some(3.0));
        scene.seek(1.0);
        scene.despawn_atom_at(a, Some(0.5));
        scene.despawn_trap_at(t, Some(0.5));
        scene.despawn_shape_at(s, Some(0.5));
        scene.seek(0.5);
        assert!(scene.atom(a).unwrap().visible && scene.trap(t).unwrap().visible && scene.shape(s).unwrap().visible);
        scene.seek(1.25);
        let op = scene.atom(a).unwrap().style.opacity.unwrap_or(1.0);
        assert!(op > 0.1 && op < 0.9, "atom fading, opacity {op}");
        scene.seek(2.0);
        assert!(!scene.atom(a).unwrap().visible && !scene.trap(t).unwrap().visible && !scene.shape(s).unwrap().visible);
        scene.seek(0.5);
        assert!(scene.atom(a).unwrap().visible && scene.trap(t).unwrap().visible && scene.shape(s).unwrap().visible);
    }

    #[test]
    fn smart_pickup_skips_despawned_scene_owned_atom() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.despawn_atom(a, None);
        seq.wait_all(0.0);
        seq.pickup(tw, 0.5);
        seq.move_tweezer_in(tw, Vec3::new(3.0, 0.0, 0.0), 1.0);
        scene.append(&seq).unwrap();
        scene.seek(2.0);
        assert_eq!(scene.atom(a).unwrap().position, Vec3::ZERO, "a despawned atom is not grabbed");
    }

    #[test]
    fn seek_timeline_restores_camera() {
        let mut scene = Scene::new();
        scene.set_camera(CameraMode::Orthographic {
            center: Vec2::ZERO,
            zoom: 10.0,
            rotation: 0.0,
        });

        let mut seq = Sequence::new(5.0);
        seq.set_camera_center(Vec2::new(5.0, 0.0), Some(1.0));

        let tl = seq.compile(&scene).unwrap();
        scene.append_timeline(tl);
        scene.advance(1.1);

        // Camera should be at (5, 0)
        match scene.camera().mode {
            CameraMode::Orthographic { center, .. } => {
                assert!((center.x - 5.0).abs() < 0.01);
            }
            _ => panic!("expected orthographic"),
        }

        // Seek back to 0 — camera should return to (0, 0)
        scene.seek(0.0);
        match scene.camera().mode {
            CameraMode::Orthographic { center, .. } => {
                assert!((center.x - 0.0).abs() < 0.01, "after seek(0), center.x = {}", center.x);
            }
            _ => panic!("expected orthographic"),
        }

        // Seek to midpoint — camera should be ~(2.5, 0)
        scene.seek(0.5);
        match scene.camera().mode {
            CameraMode::Orthographic { center, .. } => {
                assert!((center.x - 2.5).abs() < 0.5, "after seek(0.5), center.x = {}", center.x);
            }
            _ => panic!("expected orthographic"),
        }
    }

    // Theming regression tests

    #[test]
    fn set_theme_flows_into_default_atoms() {
        // A plain atom with no per-field overrides should pick up the new
        // theme's colour when `set_theme` swaps the scene theme.
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));

        let dark_atom_color = crate::Theme::dark().atom_style().color;
        assert_eq!(scene.resolve_atom_style(scene.atom(id).unwrap()).color, dark_atom_color);

        scene.set_theme(crate::Theme::light());
        let light_atom_color = crate::Theme::light().atom_style().color;
        assert_eq!(scene.resolve_atom_style(scene.atom(id).unwrap()).color, light_atom_color);
        assert_ne!(dark_atom_color, light_atom_color);
    }

    #[test]
    fn set_theme_reaches_sequence_spawned_atoms() {
        // Reproduces the original bug: an atom spawned by a Sequence with no
        // style override must follow the scene's theme instead of the
        // hard-coded default.
        let mut scene = Scene::new();
        scene.set_theme(crate::Theme::light());

        let mut seq = Sequence::new(5.0);
        let sa = seq.spawn_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)), None);
        seq.move_atom(sa, Vec3::new(2.0, 0.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        scene.append_timeline(tl);
        scene.advance(0.001); // crosses the spawn event at t=0

        let (_id, only) = scene.atoms().next().expect("atom spawned");
        let light_atom_color = crate::Theme::light().atom_style().color;
        assert_eq!(scene.resolve_atom_style(only).color, light_atom_color);
    }

    #[test]
    fn color_override_survives_theme_swap_while_radius_tracks_theme() {
        // The user's ancilla / heat-up scenario: override just the colour.
        // The custom colour must survive a theme change, but radius (and other
        // non-overridden fields) should pick up the new theme's values.
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_atom_color(id, Color::RED);
        assert_eq!(scene.resolve_atom_style(scene.atom(id).unwrap()).color, Color::RED);

        scene.set_theme(crate::Theme::light());
        let resolved = scene.resolve_atom_style(scene.atom(id).unwrap());
        assert_eq!(resolved.color, Color::RED, "color override preserved");
        let light_radius = crate::Theme::light().atom_style().radius;
        assert!(
            (resolved.radius - light_radius).abs() < 1e-5,
            "radius tracks theme: {} vs {}",
            resolved.radius,
            light_radius
        );
    }

    #[test]
    fn apply_theme_clears_overrides() {
        let mut scene = Scene::new();
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_atom_color(id, Color::RED);
        assert_eq!(scene.atom(id).unwrap().style.color, Some(Color::RED));

        scene.apply_theme(crate::Theme::light());
        // Override cleared; atom now resolves fully against the light theme.
        assert_eq!(scene.atom(id).unwrap().style.color, None);
        let light_atom_color = crate::Theme::light().atom_style().color;
        assert_eq!(scene.resolve_atom_style(scene.atom(id).unwrap()).color, light_atom_color);
    }

    #[test]
    fn set_theme_updates_draw_mode_and_background() {
        let mut scene = Scene::new();
        scene.set_theme(crate::Theme::ccd_dark());
        let ccd_theme = crate::Theme::ccd_dark();
        assert_eq!(*scene.draw_mode(), ccd_theme.draw_mode());
        assert_eq!(*scene.background(), ccd_theme.background);
    }

    #[test]
    fn ccd_light_alias_targets_fluorescence_on_white() {
        use crate::draw_mode::CcdBackground;
        let theme = crate::Theme::ccd_light();
        let crate::DrawMode::Ccd(p) = theme.draw_mode() else {
            panic!("ccd_light theme must yield DrawMode::Ccd");
        };
        assert_eq!(p.background, CcdBackground::White);
    }

    #[test]
    fn ccd_emccd_theme_uses_the_emccd_camera() {
        let crate::DrawMode::Ccd(p) = crate::Theme::ccd_emccd().draw_mode() else {
            panic!("ccd_emccd theme must yield Ccd mode");
        };
        assert_eq!(p, crate::CcdParams::emccd());
        let mut scene = Scene::new();
        scene.set_theme(crate::Theme::ccd_emccd());
        assert_eq!(*scene.draw_mode(), crate::DrawMode::Ccd(crate::CcdParams::emccd()));
    }

    #[test]
    fn emccd_variants_match_their_fluorescence_looks() {
        use crate::Theme;
        for (emccd, look) in [
            (Theme::ccd_emccd_on_white(), Theme::ccd_fluorescence_on_white()),
            (Theme::ccd_emccd_negative(), Theme::ccd_fluorescence_negative()),
        ] {
            let (crate::DrawMode::Ccd(e), crate::DrawMode::Ccd(l)) = (emccd.draw_mode(), look.draw_mode()) else {
                panic!("camera themes must yield Ccd mode");
            };
            // Same display, EMCCD camera.
            assert_eq!(e.background, l.background);
            assert_eq!(e.invert_colors, l.invert_colors);
            assert_eq!(e.sensor, crate::CcdParams::emccd().sensor);
            assert_eq!(emccd.background.r, look.background.r);
        }
    }

    #[test]
    fn ccd_fluorescence_inverted_legacy_alias_still_works() {
        // Deprecated in 0.11 but kept until 0.13 — still resolves to the
        // same on-white preset.
        #[allow(deprecated)]
        let renamed = crate::Theme::ccd_fluorescence_inverted();
        let new = crate::Theme::ccd_fluorescence_on_white();
        assert_eq!(renamed.draw_mode(), new.draw_mode());
        assert_eq!(renamed.background.r, new.background.r);
    }

    #[test]
    fn color_tween_materialises_from_theme_when_unset() {
        // A color tween on an atom whose style.color is None must start from
        // the theme colour, not from the Option's None — otherwise the first
        // tick would jump to black or crash.
        let mut scene = Scene::new();
        scene.set_theme(crate::Theme::light());
        let id = scene.add_atom(Atom::new(Vec3::ZERO));
        assert_eq!(scene.atom(id).unwrap().style.color, None);

        scene.animate_atom_color(
            id,
            Color::RED,
            Transition::new(1.0, Easing::Linear),
        );
        scene.advance(0.0);

        // Materialised; at t=0 it should equal the theme colour.
        let light_atom_color = crate::Theme::light().atom_style().color;
        let got = scene.atom(id).unwrap().style.color.expect("materialised");
        assert!((got.r - light_atom_color.r).abs() < 1e-4);
        assert!((got.g - light_atom_color.g).abs() < 1e-4);
        assert!((got.b - light_atom_color.b).abs() < 1e-4);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn snapshot_round_trips_theme() {
        let mut scene = Scene::new();
        scene.set_theme(crate::Theme::light());
        let snap = scene.snapshot();
        let json = snap.to_json().expect("to_json");
        let snap2 = Frame::from_json(&json).expect("from_json");

        let mut scene2 = Scene::new();
        // Fresh scene starts with dark, make sure restore overrides it.
        scene2.restore(&snap2);
        let light_bg = crate::Theme::light().background;
        assert_eq!(*scene2.background(), light_bg);
        // And the draw mode is recomputed from the restored theme.
        assert_eq!(*scene2.draw_mode(), crate::Theme::light().draw_mode());
    }

    #[test]
    fn length_scale_guards_and_round_trips() {
        let mut scene = Scene::new();
        assert_eq!(scene.length_scale_um(), None);
        scene.set_length_scale(0.0); // non-positive clears
        assert_eq!(scene.length_scale_um(), None);
        scene.set_length_scale(0.5); // 500 nm per unit
        assert_eq!(scene.length_scale_um(), Some(0.5));

        // Survives a snapshot/restore round trip.
        let snap = scene.snapshot();
        let mut scene2 = Scene::new();
        scene2.restore(&snap);
        assert_eq!(scene2.length_scale_um(), Some(0.5));
    }

    #[test]
    fn play_appends_and_seeds_from_end_state() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));

        let mut seq1 = Sequence::new(5.0);
        seq1.move_tweezer(tw, Vec3::new(5.0, 0.0, 0.0));
        scene.append(&seq1).unwrap();
        let d1 = scene.timeline_duration();

        // A second sequence appends after the first and is compiled from its
        // end-state, so it continues from (5, 0) rather than the base (0, 0).
        let mut seq2 = Sequence::new(5.0);
        seq2.move_tweezer(tw, Vec3::new(0.0, 5.0, 0.0)); // (5,0) -> (5,5)
        scene.append(&seq2).unwrap();
        assert!(scene.timeline_duration() > d1, "append extends the timeline");

        scene.seek(d1);
        let join = scene.trap(tw).unwrap().position;
        assert!((join - Vec3::new(5.0, 0.0, 0.0)).length() < 0.05, "join at seq1 end, got {join:?}");

        scene.seek(scene.timeline_duration());
        let end = scene.trap(tw).unwrap().position;
        assert!((end - Vec3::new(5.0, 5.0, 0.0)).length() < 0.05, "ends at seq2 target, got {end:?}");
    }

    #[test]
    fn commit_bakes_end_state_and_clears_timeline() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let mut seq = Sequence::new(5.0);
        seq.move_tweezer(tw, Vec3::new(4.0, 0.0, 0.0));
        scene.append_timeline(seq.compile(&scene).unwrap());

        scene.commit();
        assert!(!scene.has_timeline(), "commit drops the timeline");
        assert_eq!(scene.cursor(), 0.0);
        let p = scene.trap(tw).unwrap().position;
        assert!((p - Vec3::new(4.0, 0.0, 0.0)).length() < 0.05, "committed at end-state, got {p:?}");
    }
}
