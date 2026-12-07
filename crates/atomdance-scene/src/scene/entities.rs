// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Entity CRUD and iteration methods on [`Scene`].

use slotmap::Key;

use super::Scene;
use crate::{Atom, AtomId, Shape, ShapeId, Trap, TrapId, Zone, ZoneId};

impl Scene {
    /// Insert a trap and return its stable [`TrapId`].
    ///
    /// With a timeline attached, the trap also gets a baseline entry so it is a
    /// persistent, authored entity.
    pub fn add_trap(&mut self, trap: Trap) -> TrapId {
        let id = self.evaluated.traps.insert(trap.clone());
        // Record the baseline: `seek` rewinds live entities to it, so an entity
        // without one has no anchor and any timeline move on it re-accumulates
        // its delta every frame (it "flies off").
        if let Some(base) = self.base.as_mut() {
            base.traps.insert(id, trap);
        }
        id
    }

    /// Insert an atom and return its stable [`AtomId`].
    ///
    /// With a timeline attached, the atom also gets a baseline entry so it is a
    /// persistent, authored entity — a timeline move on it then rewinds to the
    /// right anchor. (Sequence *spawns* take a separate, transient path and
    /// deliberately get no baseline.)
    pub fn add_atom(&mut self, atom: Atom) -> AtomId {
        let id = self.evaluated.atoms.insert(atom.clone());
        if let Some(base) = self.base.as_mut() {
            base.atoms.insert(id, atom);
        }
        id
    }

    /// Insert a shape overlay and return its stable [`ShapeId`].
    pub fn add_shape(&mut self, shape: Shape) -> ShapeId {
        let id = self.evaluated.shapes.insert(shape.clone());
        if let Some(base) = self.base.as_mut() {
            base.shapes.insert(id, shape);
        }
        id
    }

    // Removals drop the baseline too: a live id is never reused while its
    // entity exists, but leaving the entry behind would keep a dead entity's
    // baseline in memory for the life of the scene.

    /// Remove a trap and its timeline entries. Returns the trap, or `None` if
    /// the id is stale.
    pub fn remove_trap(&mut self, id: TrapId) -> Option<Trap> {
        self.drop_entries_for_trap(id);
        if let Some(base) = self.base.as_mut() {
            base.traps.remove(id);
        }
        self.evaluated.traps.remove(id)
    }

    /// Remove an atom and its timeline entries. Returns the atom, or `None` if
    /// the id is stale.
    pub fn remove_atom(&mut self, id: AtomId) -> Option<Atom> {
        self.drop_entries_for_atom(id);
        if let Some(base) = self.base.as_mut() {
            base.atoms.remove(id);
        }
        self.evaluated.atoms.remove(id)
    }

    /// Remove a shape and its timeline entries. Returns the shape, or `None`
    /// if the id is stale.
    pub fn remove_shape(&mut self, id: ShapeId) -> Option<Shape> {
        self.drop_entries_for_shape(id);
        if let Some(base) = self.base.as_mut() {
            base.shapes.remove(id);
        }
        self.evaluated.shapes.remove(id)
    }

    /// The trap as displayed at the cursor.
    pub fn trap(&self, id: TrapId) -> Option<&Trap> {
        self.evaluated.traps.get(id)
    }

    /// Mutable access to the displayed trap (see [`set_atom_position`](Self::set_atom_position)
    /// for how edits interact with an active timeline).
    pub fn trap_mut(&mut self, id: TrapId) -> Option<&mut Trap> {
        self.evaluated.traps.get_mut(id)
    }

    /// The atom as displayed at the cursor.
    pub fn atom(&self, id: AtomId) -> Option<&Atom> {
        self.evaluated.atoms.get(id)
    }

    /// Mutable access to the displayed atom (see [`set_atom_position`](Self::set_atom_position)
    /// for how edits interact with an active timeline).
    pub fn atom_mut(&mut self, id: AtomId) -> Option<&mut Atom> {
        self.evaluated.atoms.get_mut(id)
    }

    /// The shape as displayed at the cursor.
    pub fn shape(&self, id: ShapeId) -> Option<&Shape> {
        self.evaluated.shapes.get(id)
    }

    /// Mutable access to the displayed shape (see [`set_atom_position`](Self::set_atom_position)
    /// for how edits interact with an active timeline).
    pub fn shape_mut(&mut self, id: ShapeId) -> Option<&mut Shape> {
        self.evaluated.shapes.get_mut(id)
    }

    /// Iterate all traps.
    pub fn traps(&self) -> impl Iterator<Item = (TrapId, &Trap)> {
        self.evaluated.traps.iter()
    }

    /// Iterate all atoms.
    pub fn atoms(&self) -> impl Iterator<Item = (AtomId, &Atom)> {
        self.evaluated.atoms.iter()
    }

    /// Iterate all shapes.
    pub fn shapes(&self) -> impl Iterator<Item = (ShapeId, &Shape)> {
        self.evaluated.shapes.iter()
    }

    /// Transient gate overlays for the current cursor (dashed group outlines,
    /// zone illumination, gate labels), rebuilt on every seek. Renderers draw these
    /// on top of the scene's own shapes; they are not pickable or persisted.
    pub fn gate_overlays(&self) -> &[Shape] {
        &self.gate_overlays
    }

    /// Binding conflicts at the current cursor — each is an atom that was grabbed
    /// while already held, so the later binding won and the earlier carrier was
    /// released. Recomputed on every seek; an editor reads it to warn the user.
    pub fn binding_conflicts(&self) -> &[crate::BindingConflict] {
        &self.binding_conflicts
    }

    /// Number of traps in the displayed frame.
    pub fn trap_count(&self) -> usize {
        self.evaluated.traps.len()
    }

    /// Number of atoms in the displayed frame.
    pub fn atom_count(&self) -> usize {
        self.evaluated.atoms.len()
    }

    /// Number of shapes in the displayed frame.
    pub fn shape_count(&self) -> usize {
        self.evaluated.shapes.len()
    }

    // Stable u64 keys — the same encoding the FFI ships
    // (`KeyData::as_ffi`). A [`Trajectory`](crate::trajectory::Trajectory)
    // targets entities by this value, so the host can save a document keyed to
    // handles it already holds.

    /// The stable FFI key (`u64`) for an atom handle, for use as a
    /// [`Trajectory`](crate::trajectory::Trajectory) target.
    pub fn atom_key(&self, id: AtomId) -> u64 {
        id.data().as_ffi()
    }

    /// The stable FFI key (`u64`) for a trap handle.
    pub fn trap_key(&self, id: TrapId) -> u64 {
        id.data().as_ffi()
    }

    // Zones (first-class objects)

    /// Store a [`Zone`](crate::Zone) as a first-class scene object and return its
    /// stable [`ZoneId`]. Build the zone with [`Zone::new`](crate::Zone::new),
    /// [`Zone::with_grid`](crate::Zone::with_grid), or
    /// [`Zone::from_traps`](crate::Zone::from_traps) first; its backing shapes
    /// already live in this scene. Stored zones persist in a [`Frame`](crate::Frame)
    /// and are re-editable via [`edit_zone`](Self::edit_zone).
    pub fn add_zone(&mut self, zone: Zone) -> ZoneId {
        self.evaluated.zones.insert(zone)
    }

    /// Borrow a stored zone.
    pub fn zone(&self, id: ZoneId) -> Option<&Zone> {
        self.evaluated.zones.get(id)
    }

    /// Iterate all stored zones.
    pub fn zones(&self) -> impl Iterator<Item = (ZoneId, &Zone)> {
        self.evaluated.zones.iter()
    }

    /// Number of stored zones.
    pub fn zone_count(&self) -> usize {
        self.evaluated.zones.len()
    }

    /// Edit a stored zone whose methods need `&mut Scene` (e.g.
    /// [`Zone::set_color`](crate::Zone::set_color),
    /// [`Zone::set_padding`](crate::Zone::set_padding)). The zone is briefly taken out
    /// by value so its methods can mutate the rest of the scene without a borrow
    /// conflict, then written back to the same [`ZoneId`]. Returns `None` if the
    /// id is unknown (the closure does not run).
    pub fn edit_zone<R>(&mut self, id: ZoneId, f: impl FnOnce(&mut Zone, &mut Scene) -> R) -> Option<R> {
        let mut zone = self.evaluated.zones.get(id)?.clone();
        let result = f(&mut zone, self);
        if let Some(slot) = self.evaluated.zones.get_mut(id) {
            *slot = zone;
        }
        Some(result)
    }

    /// Remove a stored zone and its backing shapes (area + label). Member traps
    /// are scene entities and are left in place — remove them separately if the
    /// zone owned them.
    pub fn remove_zone(&mut self, id: ZoneId) -> Option<Zone> {
        let zone = self.evaluated.zones.remove(id)?;
        self.remove_shape(zone.shape_id);
        if let Some(label) = zone.label_id {
            self.remove_shape(label);
        }
        Some(zone)
    }
}

#[cfg(test)]
mod add_entity_tests {
    use crate::{Atom, Scene};
    use glam::Vec3;

    // Regression: a sequence spawn materialises a transient atom into the live
    // slotmap and its despawn frees that slot again — churn the authored base
    // never sees. While the base was a second `Frame` with its own slotmap, the
    // next `add_atom` therefore landed on a different key in each map, so the
    // new atom had no baseline to rewind to (and tripped the key-alignment
    // assert in debug builds).
    #[test]
    fn atom_added_after_a_spawn_despawn_is_anchored() {
        use crate::Sequence;

        let mut scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        let ghost = seq.spawn_atom(Atom::new(Vec3::ZERO), None);
        seq.wait(ghost, 1.0);
        seq.despawn_atom(ghost, None);
        scene.append(&seq).expect("compile");
        scene.seek(0.5); // ghost live — it holds a live slot
        scene.seek(2.0); // ghost gone — the slot is free again

        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(a, Vec3::new(5.0, 0.0, 0.0), 1.0);
        let end = scene.timeline_duration();
        scene.seek(end);
        scene.seek(end); // idempotent only if `a` has a baseline
        let p = scene.atom(a).unwrap().position;
        assert!((p - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-3, "unanchored: {p:?}");
    }

    // Regression: removing an entity must clear it from the base frame too. A
    // ghost left there is what `base_frame` saves (so the atom came back on
    // load) and it kept its slotmap slot occupied, so the next `add_atom`
    // landed on a base key the evaluated map did not share — leaving the new
    // atom unanchored (and tripping the key-alignment assert in debug builds).
    #[test]
    fn removing_an_atom_clears_it_from_the_base_frame() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(a, Vec3::new(1.0, 0.0, 0.0), 1.0); // attaches a timeline
        scene.remove_atom(a);
        assert!(scene.base_frame().atoms.is_empty(), "removed atom still in the base frame");

        // Both maps freed the same slot, so the next atom is anchored again.
        let b = scene.add_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0)));
        scene.move_atom_in(b, Vec3::new(5.0, 0.0, 0.0), 1.0);
        let end = scene.timeline_duration();
        scene.seek(end);
        scene.seek(end); // idempotent only if `b` has a base anchor
        let p = scene.atom(b).unwrap().position;
        assert!((p - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-3, "unanchored: {p:?}");
    }

    // Regression: an atom added while a timeline is attached must be written to
    // the base frame, so a move authored on it rewinds to the right anchor.
    // Before the fix it existed only in the evaluated map, so seek couldn't
    // reset it and its move delta re-accumulated every seek (it flew off).
    #[test]
    fn added_atom_with_timeline_is_anchored_and_does_not_drift() {
        let mut scene = Scene::new();
        let a0 = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(a0, Vec3::new(1.0, 0.0, 0.0), 1.0); // attaches a timeline

        let a1 = scene.add_atom(Atom::new(Vec3::new(2.0, 1.0, 0.0)));
        scene.move_atom_in(a1, Vec3::new(7.0, 1.0, 0.0), 1.0);

        let end = scene.timeline_duration();
        scene.seek(end);
        let p1 = scene.atom(a1).unwrap().position;
        assert!((p1 - Vec3::new(7.0, 1.0, 0.0)).length() < 1e-3, "1st seek: {p1:?}");
        scene.seek(end); // must be idempotent, not drift
        let p2 = scene.atom(a1).unwrap().position;
        assert!((p2 - Vec3::new(7.0, 1.0, 0.0)).length() < 1e-3, "2nd seek: {p2:?}");
    }

    // An AOD added while a timeline is attached needs a baseline like an atom:
    // carry reads the AOD from the base, and seek rewinds the live tones to it
    // before folding the sweeps again.
    #[test]
    fn aod_added_with_timeline_carries_and_does_not_creep() {
        use crate::{Aod, Sequence, TrapStyle};
        let mut scene = Scene::new();
        let a0 = scene.add_atom(Atom::new(Vec3::new(0.0, 5.0, 0.0)));
        scene.move_atom_in(a0, Vec3::new(1.0, 5.0, 0.0), 1.0); // attaches a timeline

        let aod = scene.add_aod(Aod::grid(Vec3::ZERO, 2, 1, 2.0, TrapStyle::default()));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.bind_tone(atom, aod, 0, 0);
        seq.aod_sweep_x(aod, vec![3.0, 3.0], 1.0);
        seq.unbind(atom);
        scene.append(&seq).unwrap();

        let end = scene.timeline_duration();
        for _ in 0..2 {
            scene.seek(end);
            assert_eq!(scene.aod(aod).unwrap().x_tones, vec![3.0, 5.0]);
            let p = scene.atom(atom).unwrap().position;
            assert!((p - Vec3::new(3.0, 0.0, 0.0)).length() < 1e-3, "atom not carried: {p:?}");
        }
    }

    // `edit_aod` with a timeline attached edits the authored AOD, so the next
    // seek keeps the edit instead of rewinding it away.
    #[test]
    fn aod_edit_with_timeline_survives_a_seek() {
        use crate::{Aod, TrapStyle};
        let mut scene = Scene::new();
        let aod = scene.add_aod(Aod::grid(Vec3::ZERO, 2, 1, 2.0, TrapStyle::default()));
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(a, Vec3::new(1.0, 0.0, 0.0), 1.0); // attaches a timeline

        scene.edit_aod(aod, |a| a.x_tones.push(4.0));
        scene.seek(0.0);
        assert_eq!(scene.aod(aod).unwrap().x_tones, vec![0.0, 2.0, 4.0]);
        assert_eq!(scene.base_frame().aods[aod].x_tones, vec![0.0, 2.0, 4.0]);
    }

    // A group added with a timeline attached gets a baseline too, and removing
    // it drops that baseline.
    #[test]
    fn group_baseline_follows_add_and_remove() {
        use crate::{Group, GroupMember};
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(a, Vec3::new(1.0, 0.0, 0.0), 1.0); // attaches a timeline
        let g = scene.add_group(Group::new(vec![GroupMember::Atom(a)]));
        assert!(scene.base.as_ref().unwrap().groups.contains_key(g));
        scene.remove_group(g);
        assert!(!scene.base.as_ref().unwrap().groups.contains_key(g));
    }

    // Seeking back before a trap colour animation, or saving after it, gives
    // the authored colour, not the animated one.
    #[test]
    fn trap_color_rewinds_to_the_base() {
        use crate::{Color, Easing, Trap, TrapKind, Transition};
        let mut scene = Scene::new();
        let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let fade_later = Transition { delay: 1.0, ..Transition::new(1.0, Easing::Linear) };
        scene.animate_trap_color(t, red, fade_later);
        scene.seek(scene.timeline_duration());
        assert_eq!(scene.trap(t).unwrap().style.color, Some(red));
        assert_eq!(scene.base_frame().traps[t].style.color, None, "animated colour saved");
        scene.seek(0.5);
        assert_eq!(scene.trap(t).unwrap().style.color, None, "seek back kept the animated colour");
    }

    // Membership edits made while a timeline is attached reach the baseline,
    // which carry reads.
    #[test]
    fn group_membership_edits_reach_the_baseline() {
        use crate::{Group, GroupMember};
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let b = scene.add_atom(Atom::new(Vec3::X));
        let g = scene.add_group(Group::new(vec![GroupMember::Atom(a)]));
        scene.move_atom_in(a, Vec3::new(1.0, 0.0, 0.0), 1.0); // attaches a timeline
        let base = |s: &Scene| s.base.as_ref().unwrap().groups[g].clone();

        assert!(scene.add_to_group(g, GroupMember::Atom(b)));
        assert_eq!(base(&scene).members, vec![GroupMember::Atom(a), GroupMember::Atom(b)]);
        assert!(scene.set_group_anchor(g, GroupMember::Atom(b)));
        assert_eq!(base(&scene).anchor, GroupMember::Atom(b));
        assert!(scene.remove_from_group(g, GroupMember::Atom(a)));
        assert_eq!(base(&scene).members, vec![GroupMember::Atom(b)]);
        assert!(scene.remove_from_group(g, GroupMember::Atom(b)));
        assert!(!scene.base.as_ref().unwrap().groups.contains_key(g));
    }

    // Saving keeps edits made after the timeline attached to fields the
    // timeline does not animate; only the animated ones rewind to the base.
    #[test]
    fn base_frame_keeps_non_animated_edits() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.move_atom_in(a, Vec3::new(1.0, 0.0, 0.0), 1.0); // attaches a timeline
        scene.seek(scene.timeline_duration());
        scene.atom_mut(a).unwrap().style.radius = Some(0.7);

        let saved = &scene.base_frame().atoms[a];
        assert_eq!(saved.style.radius, Some(0.7), "non-animated edit lost");
        assert_eq!(saved.position, Vec3::ZERO, "position not rewound");
    }
}
