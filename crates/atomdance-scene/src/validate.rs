// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use glam::Vec2;

use crate::{AtomId, Scene, TrapId};

/// All pairs among `items` whose centres are closer than `tolerance`, as
/// `(a, b, distance)` sorted closest-first. O(n²) — fine for typical scenes.
fn overlapping_pairs<K: Copy>(items: &[(K, Vec2)], tolerance: f32) -> Vec<(K, K, f32)> {
    let mut results = Vec::new();
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            let d = (items[i].1 - items[j].1).length();
            if d < tolerance {
                results.push((items[i].0, items[j].0, d));
            }
        }
    }
    results.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    results
}

impl Scene {
    /// Find pairs of visible atoms whose centres are closer than `tolerance`.
    ///
    /// Returns `(id_a, id_b, distance)` triples sorted by distance (closest first).
    /// Complexity is O(n²) — fine for typical scene sizes.
    pub fn overlapping_atoms(&self, tolerance: f32) -> Vec<(AtomId, AtomId, f32)> {
        let items: Vec<_> = self.atoms().filter(|(_, a)| a.visible)
            .map(|(id, a)| (id, a.position.truncate())).collect();
        overlapping_pairs(&items, tolerance)
    }

    /// Find pairs of visible traps whose centres are closer than `tolerance`.
    pub fn overlapping_traps(&self, tolerance: f32) -> Vec<(TrapId, TrapId, f32)> {
        let items: Vec<_> = self.traps().filter(|(_, t)| t.visible)
            .map(|(id, t)| (id, t.position.truncate())).collect();
        overlapping_pairs(&items, tolerance)
    }

    /// Find visible atoms whose centre is outside the given rectangle.
    pub fn atoms_outside_rect(&self, min: Vec2, max: Vec2) -> Vec<AtomId> {
        self.atoms()
            .filter(|(_, a)| a.visible)
            .filter(|(_, a)| {
                let p = a.position.truncate();
                p.x < min.x || p.x > max.x || p.y < min.y || p.y > max.y
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// Find visible atoms whose centre is inside the given rectangle (edges
    /// inclusive). The query [`Zone::atoms_inside`](crate::Zone::atoms_inside)
    /// builds on, using the zone's padded bounds.
    pub fn atoms_inside_rect(&self, min: Vec2, max: Vec2) -> Vec<AtomId> {
        self.atoms()
            .filter(|(_, a)| a.visible)
            .filter(|(_, a)| {
                let p = a.position.truncate();
                p.x >= min.x && p.x <= max.x && p.y >= min.y && p.y <= max.y
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// Find visible traps whose centre is outside the given rectangle.
    pub fn traps_outside_rect(&self, min: Vec2, max: Vec2) -> Vec<TrapId> {
        self.traps()
            .filter(|(_, t)| t.visible)
            .filter(|(_, t)| {
                let p = t.position.truncate();
                p.x < min.x || p.x > max.x || p.y < min.y || p.y > max.y
            })
            .map(|(id, _)| id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};

    use crate::{Atom, Scene, Trap, TrapKind};

    #[test]
    fn no_overlaps_when_far_apart() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(0.0, 0.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(10.0, 0.0, 0.0)));
        assert!(scene.overlapping_atoms(1.0).is_empty());
    }

    #[test]
    fn finds_overlapping_atoms() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::new(0.0, 0.0, 0.0)));
        let b = scene.add_atom(Atom::new(Vec3::new(0.3, 0.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(10.0, 0.0, 0.0)));

        let overlaps = scene.overlapping_atoms(0.5);
        assert_eq!(overlaps.len(), 1);
        assert_eq!(overlaps[0].0, a);
        assert_eq!(overlaps[0].1, b);
        assert!((overlaps[0].2 - 0.3).abs() < 1e-5);
    }

    #[test]
    fn finds_overlapping_traps() {
        let mut scene = Scene::new();
        scene.add_trap(Trap::new(Vec3::new(0.0, 0.0, 0.0), TrapKind::Static));
        scene.add_trap(Trap::new(Vec3::new(0.1, 0.0, 0.0), TrapKind::Static));

        let overlaps = scene.overlapping_traps(0.5);
        assert_eq!(overlaps.len(), 1);
    }

    #[test]
    fn overlaps_sorted_by_distance() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(0.0, 0.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(0.5, 0.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(0.1, 0.0, 0.0)));

        let overlaps = scene.overlapping_atoms(1.0);
        for i in 1..overlaps.len() {
            assert!(overlaps[i - 1].2 <= overlaps[i].2);
        }
    }

    #[test]
    fn atoms_outside_rect_finds_outliers() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(1.0, 1.0, 0.0))); // inside
        let outside = scene.add_atom(Atom::new(Vec3::new(5.0, 5.0, 0.0)));

        let out = scene.atoms_outside_rect(Vec2::ZERO, Vec2::new(3.0, 3.0));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0], outside);
    }

    #[test]
    fn all_inside_returns_empty() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(1.0, 1.0, 0.0)));
        scene.add_atom(Atom::new(Vec3::new(2.0, 2.0, 0.0)));

        assert!(scene.atoms_outside_rect(Vec2::ZERO, Vec2::new(3.0, 3.0)).is_empty());
    }

    #[test]
    fn empty_scene_returns_empty() {
        let scene = Scene::new();
        assert!(scene.overlapping_atoms(1.0).is_empty());
        assert!(scene.overlapping_traps(1.0).is_empty());
        assert!(scene.atoms_outside_rect(Vec2::ZERO, Vec2::ONE).is_empty());
        assert!(scene.traps_outside_rect(Vec2::ZERO, Vec2::ONE).is_empty());
    }
}
