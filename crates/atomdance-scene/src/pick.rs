// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use glam::Vec2;

use crate::{AtomId, CameraMode, Scene, ShapeId, ShapeKind, TrapId};

/// Identifies an entity in the scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityRef {
    /// A trap.
    Trap(TrapId),
    /// An atom.
    Atom(AtomId),
    /// A shape.
    Shape(ShapeId),
}

/// A hit-test result: the matched entity and its distance from the query point.
#[derive(Debug, Clone)]
pub struct HitResult {
    /// The entity that was hit.
    pub entity: EntityRef,
    /// Distance from the query point, in world units (0 inside a rect).
    pub distance: f32,
}

impl Scene {
    /// Find all visible entities within `radius` of `world_pos`.
    ///
    /// Results are sorted by distance (closest first).  For atoms and traps the
    /// distance is measured from `world_pos` to the entity centre.  For shapes,
    /// `Rect` uses point-in-AABB (distance 0 if inside, edge distance otherwise)
    /// and `Circle` uses centre distance minus radius.
    pub fn pick(&self, world_pos: Vec2, radius: f32) -> Vec<HitResult> {
        let mut hits = Vec::new();

        // Atoms
        for (id, atom) in self.atoms() {
            if !atom.visible {
                continue;
            }
            let d = (atom.position.truncate() - world_pos).length();
            if d <= radius + self.resolve_atom_style(atom).radius {
                hits.push(HitResult {
                    entity: EntityRef::Atom(id),
                    distance: d,
                });
            }
        }

        // Traps
        for (id, trap) in self.traps() {
            if !trap.visible {
                continue;
            }
            let d = (trap.position.truncate() - world_pos).length();
            if d <= radius + self.resolve_trap_style(trap).radius {
                hits.push(HitResult {
                    entity: EntityRef::Trap(id),
                    distance: d,
                });
            }
        }

        // Shapes (Rect and Circle only)
        for (id, shape) in self.shapes() {
            if !shape.visible {
                continue;
            }
            let d = match &shape.kind {
                ShapeKind::Rect { min, max, .. } => {
                    let clamped = world_pos.clamp(min.truncate(), max.truncate());
                    (clamped - world_pos).length()
                }
                ShapeKind::Circle { center, radius: r } => {
                    (center.truncate() - world_pos).length() - r
                }
                _ => continue,
            };
            if d <= radius {
                hits.push(HitResult {
                    entity: EntityRef::Shape(id),
                    distance: d.max(0.0),
                });
            }
        }

        hits.sort_by(|a, b| a.distance.partial_cmp(&b.distance).unwrap_or(std::cmp::Ordering::Equal));
        hits
    }

    /// Convert world coordinates to screen pixels — the inverse of
    /// [`screen_to_world`](Self::screen_to_world) on the `z = 0` plane. Used by
    /// editors to place an overlay at a world point.
    ///
    /// Goes through [`Camera::projection`](crate::Camera::projection), the same
    /// matrix the renderer draws with, so a point lands where it is drawn.
    pub fn world_to_screen(&self, world: Vec2, viewport_w: f32, viewport_h: f32) -> Vec2 {
        let proj = self.camera().projection(viewport_w, viewport_h);
        let ndc = proj.project_point3(glam::Vec3::new(world.x, world.y, 0.0));
        Vec2::new((ndc.x + 1.0) * 0.5 * viewport_w, (1.0 - ndc.y) * 0.5 * viewport_h)
    }

    /// Convert screen pixel coordinates to world coordinates.
    ///
    /// Casts the pixel's ray through the inverse of
    /// [`Camera::projection`](crate::Camera::projection) and intersects it with
    /// the `z = 0` plane. For orthographic cameras this is exact.
    pub fn screen_to_world(
        &self,
        screen_x: f32,
        screen_y: f32,
        viewport_w: f32,
        viewport_h: f32,
    ) -> Vec2 {
        let inv = self.camera().projection(viewport_w, viewport_h).inverse();
        let ndc_x = (2.0 * screen_x / viewport_w) - 1.0;
        let ndc_y = 1.0 - (2.0 * screen_y / viewport_h);
        let near = inv.project_point3(glam::Vec3::new(ndc_x, ndc_y, 0.0));
        let far = inv.project_point3(glam::Vec3::new(ndc_x, ndc_y, 1.0));
        let dir = far - near;
        if dir.z.abs() < 1e-9 {
            // Ray parallel to the plane (perspective looking along it).
            return match self.camera().mode {
                CameraMode::Perspective { eye, .. } => Vec2::new(eye.x, eye.y),
                CameraMode::Orthographic { center, .. } => center,
            };
        }
        let t = -near.z / dir.z;
        Vec2::new(near.x + dir.x * t, near.y + dir.y * t)
    }
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};

    use crate::{Atom, CameraMode, Scene, Shape, ShapeStyle, Trap, TrapKind};

    #[test]
    fn pick_finds_atom_within_radius() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::new(5.0, 5.0, 0.0)));

        let hits = scene.pick(Vec2::new(5.1, 5.0), 1.0);
        assert_eq!(hits.len(), 1);
        assert!(matches!(hits[0].entity, super::EntityRef::Atom(id) if id == a));
    }

    #[test]
    fn pick_finds_trap_within_radius() {
        let mut scene = Scene::new();
        let t = scene.add_trap(Trap::new(Vec3::new(3.0, 3.0, 0.0), TrapKind::Static));

        let hits = scene.pick(Vec2::new(3.0, 3.0), 0.5);
        assert_eq!(hits.len(), 1);
        assert!(matches!(hits[0].entity, super::EntityRef::Trap(id) if id == t));
    }

    #[test]
    fn pick_returns_sorted_by_distance() {
        let mut scene = Scene::new();
        let _far = scene.add_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0)));
        let _near = scene.add_atom(Atom::new(Vec3::new(0.5, 0.0, 0.0)));

        let hits = scene.pick(Vec2::ZERO, 3.0);
        assert_eq!(hits.len(), 2);
        assert!(hits[0].distance <= hits[1].distance);
    }

    #[test]
    fn pick_ignores_invisible_entities() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_atom_visible(a, false);

        let hits = scene.pick(Vec2::ZERO, 1.0);
        assert!(hits.is_empty());
    }

    #[test]
    fn pick_finds_rect_shape() {
        let mut scene = Scene::new();
        let s = scene.add_shape(Shape::rect(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 2.0, 0.0),
            ShapeStyle::default(),
        ));

        // Inside rect — distance 0
        let hits = scene.pick(Vec2::new(1.0, 1.0), 0.5);
        assert_eq!(hits.len(), 1);
        assert!(matches!(hits[0].entity, super::EntityRef::Shape(id) if id == s));
    }

    #[test]
    fn pick_empty_scene_returns_empty() {
        let scene = Scene::new();
        assert!(scene.pick(Vec2::ZERO, 10.0).is_empty());
    }

    #[test]
    fn screen_to_world_orthographic_centre() {
        let scene = Scene::new(); // default: center=(0,0), zoom=10
        let w = scene.screen_to_world(400.0, 300.0, 800.0, 600.0);
        // Centre of screen → centre of world
        assert!((w.x).abs() < 0.01);
        assert!((w.y).abs() < 0.01);
    }

    #[test]
    fn screen_to_world_orthographic_offset() {
        let scene = Scene::new(); // zoom=10 → half_h=5, aspect=800/600→half_w=6.667
        // Top-left corner of screen
        let w = scene.screen_to_world(0.0, 0.0, 800.0, 600.0);
        assert!((w.x - (-10.0 * 0.5 * 800.0 / 600.0)).abs() < 0.01);
        assert!((w.y - 5.0).abs() < 0.01);
    }

    #[test]
    fn world_to_screen_inverts_screen_to_world() {
        let mut scene = Scene::new();
        scene.set_camera(CameraMode::Orthographic {
            center: Vec2::new(2.0, -1.0),
            zoom: 8.0,
            rotation: 0.4,
        }); // offset, zoomed, rotated
        for &(sx, sy) in &[(120.0, 90.0), (640.0, 360.0), (799.0, 1.0)] {
            let w = scene.screen_to_world(sx, sy, 800.0, 600.0);
            let s = scene.world_to_screen(w, 800.0, 600.0);
            assert!((s.x - sx).abs() < 0.05 && (s.y - sy).abs() < 0.05, "{s:?} != ({sx},{sy})");
        }
    }

    #[test]
    fn world_to_screen_matches_render_projection_when_rotated() {
        let mut scene = Scene::new();
        scene.set_camera(CameraMode::Orthographic { center: Vec2::new(3.0, -1.0), zoom: 4.0, rotation: 0.7 });
        let w = Vec2::new(4.0, 0.5);
        let ndc = scene.camera().projection(800.0, 600.0).project_point3(Vec3::new(w.x, w.y, 0.0));
        let drawn = Vec2::new((ndc.x + 1.0) * 400.0, (1.0 - ndc.y) * 300.0);
        assert!((scene.world_to_screen(w, 800.0, 600.0) - drawn).length() < 1e-3);
        assert!((scene.screen_to_world(drawn.x, drawn.y, 800.0, 600.0) - w).length() < 1e-4);
    }
}
