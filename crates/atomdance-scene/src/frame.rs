// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use slotmap::SlotMap;

use crate::{Atom, AtomId, Camera, Color, Shape, ShapeId, Theme, Trap, TrapId, Zone, ZoneId};

/// One static moment of a scene: entities, camera, and theme.
///
/// A `Frame` stores all entity data (positions, styles, visibility), the
/// camera, the background colour, and the active theme. It does **not** carry
/// timeline playback or trajectory recordings — those are runtime state of a
/// playing [`Scene`](crate::Scene).
///
/// A `Scene` derives the displayed frame purely from a base `Frame` plus its
/// timeline at the current cursor, so a `Frame` is also the natural unit for
/// serialising a still figure or the end-state of a session.
///
/// Cloning a `Frame` is cheap relative to the number of entities: it
/// duplicates the [`SlotMap`] backing stores so that entity IDs remain valid
/// after a [`Scene::restore`](crate::Scene::restore).
///
/// Entity IDs also survive a JSON or postcard round-trip, so handles saved
/// alongside a frame still resolve after load.
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Frame {
    pub(crate) traps: SlotMap<TrapId, Trap>,
    pub(crate) atoms: SlotMap<AtomId, Atom>,
    pub(crate) shapes: SlotMap<ShapeId, Shape>,
    pub(crate) camera: Camera,
    pub(crate) background: Color,
    pub(crate) theme: Theme,
    /// Position in the theme's zone colour cycle. Defaults to 0 for snapshots
    /// saved before this field existed (JSON only — postcard is positional).
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) zone_cycle_index: usize,
    /// Time-unit label and microseconds-per-time-unit. JSON-default to `None`
    /// for older snapshots; postcard byte layout changed when these were added.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) time_unit_label: Option<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) time_unit_us: Option<f32>,
    /// Playback time scale; defaults to `1.0` for older snapshots.
    #[cfg_attr(feature = "serde", serde(default = "default_time_scale"))]
    pub(crate) time_scale: f32,
    /// Micrometres per scene coordinate unit. JSON-defaults to `None` for older
    /// snapshots; postcard byte layout changed when this was added (appended
    /// last to keep the preceding fields' positions stable).
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) length_unit_um: Option<f32>,
    /// First-class zone objects. Their backing shapes live in `shapes` and
    /// round-trip with stable keys, so no regeneration is needed on load.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) zones: SlotMap<ZoneId, Zone>,
    /// Standard measurement/overlay objects (axes, scale bars, grids). Like
    /// zones, their derived shapes persist in `shapes` with stable keys.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) axes: SlotMap<crate::AxisId, crate::Axis>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) scale_bars: SlotMap<crate::ScaleBarId, crate::ScaleBar>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) grids: SlotMap<crate::GridId, crate::Grid>,
    /// First-class AOD arrays. Their derived spot shapes live in `shapes` and
    /// round-trip with stable keys, like zones and the other objects.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) aods: SlotMap<crate::AodId, crate::Aod>,
    /// Gate types in the machine's gate set. Static config (no derived shapes);
    /// applications are timeline events that derive overlays at playback.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) gates: SlotMap<crate::GateId, crate::Gate>,
    /// Groups — explicit sets of entities that move together. Own no shapes;
    /// member carry is realised on the timeline at playback.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) groups: SlotMap<crate::GroupId, crate::Group>,
    /// Waypoints — labelled points of interest. Like zones, their derived dot
    /// and label shapes persist in `shapes` with stable keys. Appended last so
    /// the postcard byte layout of pre-waypoint snapshots stays stable.
    #[cfg_attr(feature = "serde", serde(default))]
    pub(crate) waypoints: SlotMap<crate::WaypointId, crate::Waypoint>,
    /// Screen-space clock, progress bar and minimap. Appended last, like
    /// `waypoints`, for the postcard layout.
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4"))]
    pub(crate) hud: crate::Hud,
    /// Named atom styles. Appended last for the postcard layout.
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4"))]
    pub(crate) roles: SlotMap<crate::RoleId, crate::Role>,
    /// User-supplied Gantt chart (document v6).
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::since::<6, _, _>"))]
    pub(crate) gantt: crate::Gantt,
    /// Move-path previews (document v7).
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::since::<7, _, _>"))]
    pub(crate) path_preview: crate::PathPreview,
}

#[cfg(feature = "serde")]
fn default_time_scale() -> f32 {
    1.0
}

impl Frame {
    /// An empty frame themed from `theme`: no entities, a default camera, and
    /// the theme's background. The single source the [`Scene`](crate::Scene)
    /// constructs and resets its persisted state through, so the field set
    /// lives in one place.
    pub(crate) fn empty(theme: Theme) -> Self {
        let background = theme.background;
        Self {
            traps: SlotMap::with_key(),
            atoms: SlotMap::with_key(),
            shapes: SlotMap::with_key(),
            zones: SlotMap::with_key(),
            axes: SlotMap::with_key(),
            scale_bars: SlotMap::with_key(),
            grids: SlotMap::with_key(),
            aods: SlotMap::with_key(),
            gates: SlotMap::with_key(),
            groups: SlotMap::with_key(),
            waypoints: SlotMap::with_key(),
            camera: Camera::default(),
            background,
            theme,
            zone_cycle_index: 0,
            time_unit_label: None,
            time_unit_us: None,
            time_scale: 1.0,
            length_unit_um: None,
            hud: crate::Hud::default(),
            roles: SlotMap::with_key(),
            gantt: crate::Gantt::default(),
            path_preview: crate::PathPreview::default(),
        }
    }

    /// Drop every entity and first-class object, keeping the camera, theme,
    /// units and display settings. A new entity or object map is cleared here
    /// too, or [`Scene::clear`](crate::Scene::clear) leaves it behind.
    pub(crate) fn clear_entities(&mut self) {
        self.traps.clear();
        self.atoms.clear();
        self.shapes.clear();
        self.zones.clear();
        self.axes.clear();
        self.scale_bars.clear();
        self.grids.clear();
        self.aods.clear();
        self.gates.clear();
        self.groups.clear();
        self.waypoints.clear();
        self.roles.clear();
    }
}

json_postcard_codec!(Frame, "snapshot");

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use crate::{Atom, Scene, Trap, TrapKind};

    #[test]
    fn restore_resets_to_snapshot_state() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let snap = scene.snapshot();

        scene.set_atom_position(a, Vec3::new(99.0, 0.0, 0.0));
        let extra = scene.add_atom(Atom::new(Vec3::new(5.0, 5.0, 0.0)));
        assert_eq!(scene.atom_count(), 2);

        scene.restore(&snap);

        assert_eq!(scene.atom_count(), 1);
        assert_eq!(scene.atom(a).unwrap().position, Vec3::ZERO);
        assert!(scene.atom(extra).is_none());
    }

    #[test]
    fn restore_stops_animations() {
        let mut scene = Scene::new();
        let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let snap = scene.snapshot();

        scene.move_trap_in(t, Vec3::new(10.0, 0.0, 0.0), 1.0);
        assert!(scene.is_animating());

        scene.restore(&snap);
        assert!(!scene.is_animating());
    }

    #[test]
    fn restore_replaces_all_entities() {
        let mut scene = Scene::new();
        let a1 = scene.add_atom(Atom::new(Vec3::ZERO));
        let a2 = scene.add_atom(Atom::new(Vec3::ONE));
        let snap = scene.snapshot();

        scene.remove_atom(a1);
        scene.add_atom(Atom::new(Vec3::X));
        scene.add_atom(Atom::new(Vec3::Y));
        scene.add_atom(Atom::new(Vec3::Z));
        assert_eq!(scene.atom_count(), 4);

        scene.restore(&snap);
        assert_eq!(scene.atom_count(), 2);
        assert!(scene.atom(a1).is_some());
        assert!(scene.atom(a2).is_some());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn snapshot_json_roundtrip_preserves_ids_and_state() {
        use crate::{Color, ShapeStyle};

        let mut scene = Scene::new();
        scene.set_length_scale(1.0);
        let t = scene.add_trap(Trap::new(Vec3::new(1.0, 2.0, 0.0), TrapKind::Static));
        let a = scene.add_atom(Atom::new(Vec3::new(3.0, 4.0, 0.0)));
        let s = scene.add_shape(crate::Shape::circle(
            Vec3::new(0.0, 0.0, 0.0),
            1.5,
            ShapeStyle::filled(Color::RED),
        ));

        let snap = scene.snapshot();
        let json = snap.to_json().expect("to_json");
        let snap2 = crate::Frame::from_json(&json).expect("from_json");

        // Restore from the deserialised snapshot and verify the same IDs
        // still resolve to the same state.
        let mut scene2 = Scene::new();
        scene2.restore(&snap2);
        assert_eq!(scene2.length_scale_um(), Some(1.0));
        assert_eq!(scene2.trap(t).unwrap().position, Vec3::new(1.0, 2.0, 0.0));
        assert_eq!(scene2.atom(a).unwrap().position, Vec3::new(3.0, 4.0, 0.0));
        assert!(scene2.shape(s).is_some());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn snapshot_pretty_json_is_roundtrippable() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(1.0, 2.0, 3.0)));
        let snap = scene.snapshot();
        let pretty = snap.to_json_pretty().unwrap();
        assert!(pretty.contains('\n'), "pretty JSON should span multiple lines");
        let round = crate::Frame::from_json(&pretty).unwrap();
        let mut scene2 = Scene::new();
        scene2.restore(&round);
        assert_eq!(scene2.atom_count(), 1);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn snapshot_postcard_roundtrip_preserves_ids_and_state() {
        use crate::{Color, ShapeStyle};

        let mut scene = Scene::new();
        scene.set_length_scale(1.0);
        let t = scene.add_trap(Trap::new(Vec3::new(1.0, 2.0, 0.0), TrapKind::Static));
        let a = scene.add_atom(Atom::new(Vec3::new(3.0, 4.0, 0.0)));
        let s = scene.add_shape(crate::Shape::circle(
            Vec3::new(0.0, 0.0, 0.0),
            1.5,
            ShapeStyle::filled(Color::RED),
        ));

        let snap = scene.snapshot();
        let bytes = snap.to_postcard().expect("to_postcard");
        let snap2 = crate::Frame::from_postcard(&bytes).expect("from_postcard");

        let mut scene2 = Scene::new();
        scene2.restore(&snap2);
        assert_eq!(scene2.length_scale_um(), Some(1.0));
        assert_eq!(scene2.trap(t).unwrap().position, Vec3::new(1.0, 2.0, 0.0));
        assert_eq!(scene2.atom(a).unwrap().position, Vec3::new(3.0, 4.0, 0.0));
        assert!(scene2.shape(s).is_some());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn snapshot_postcard_is_smaller_than_json() {
        let mut scene = Scene::new();
        for i in 0..32 {
            scene.add_atom(Atom::new(Vec3::new(i as f32, i as f32, 0.0)));
        }
        let snap = scene.snapshot();
        let json_len = snap.to_json().unwrap().len();
        let bin_len = snap.to_postcard().unwrap().len();
        assert!(bin_len < json_len, "postcard ({bin_len}) should be smaller than JSON ({json_len})");
    }
}
