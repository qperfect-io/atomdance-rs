// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! What is under the cursor in the 3D view: a ray from the eye through the
//! cursor, tested against atoms (spheres) and traps (discs in their plane).

use atomdance_render::scene3d::Camera3d;
use atomdance_scene::{EntityRef, Scene};
use glam::{Vec3, Vec4};

/// A ray from the eye through a point on the screen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ray {
    origin: Vec3,
    /// Unit length.
    dir: Vec3,
}

impl Ray {
    /// The ray through pixel `(x, y)` of a `width` × `height` view.
    pub(crate) fn through(camera: &Camera3d, x: f32, y: f32, width: f32, height: f32) -> Option<Self> {
        let inverse = (camera.proj * camera.view).inverse();
        let ndc_x = 2.0 * x / width.max(1.0) - 1.0;
        let ndc_y = 1.0 - 2.0 * y / height.max(1.0);
        // Depth runs 0 (near) to 1 (far).
        let unproject = |depth: f32| {
            let p = inverse * Vec4::new(ndc_x, ndc_y, depth, 1.0);
            (p.w.abs() > 1e-12).then(|| p.truncate() / p.w)
        };
        let (near, far) = (unproject(0.0)?, unproject(1.0)?);
        let dir = (far - near).try_normalize()?;
        Some(Self { origin: near, dir })
    }

    /// Where the ray meets the plane at height `z`, if it does in front.
    pub(crate) fn on_plane(&self, z: f32) -> Option<Vec3> {
        let t = self.plane_distance(z)?;
        Some(self.origin + self.dir * t)
    }

    fn plane_distance(&self, z: f32) -> Option<f32> {
        if self.dir.z.abs() < 1e-9 {
            return None;
        }
        let t = (z - self.origin.z) / self.dir.z;
        (t >= 0.0).then_some(t)
    }

    /// Distance along the ray to a sphere's near side.
    fn sphere_distance(&self, center: Vec3, radius: f32) -> Option<f32> {
        let to_origin = self.origin - center;
        let b = self.dir.dot(to_origin);
        let disc = b * b - (to_origin.length_squared() - radius * radius);
        if disc < 0.0 {
            return None;
        }
        let root = disc.sqrt();
        [-b - root, -b + root].into_iter().find(|&t| t >= 0.0)
    }

    /// Distance along the ray to a disc lying in the plane of its centre.
    fn disc_distance(&self, center: Vec3, radius: f32) -> Option<f32> {
        let t = self.plane_distance(center.z)?;
        let hit = self.origin + self.dir * t;
        (hit.truncate().distance(center.truncate()) <= radius).then_some(t)
    }
}

/// The visible atoms and traps along `ray`, nearest the eye first.
pub(crate) fn pick(scene: &Scene, ray: &Ray) -> Vec<EntityRef> {
    let atoms = scene.atoms().filter(|(_, a)| a.visible).filter_map(|(id, a)| {
        let radius = scene.resolve_atom_style(a).radius;
        ray.sphere_distance(a.position, radius).map(|t| (t, EntityRef::Atom(id)))
    });
    let traps = scene.traps().filter(|(_, t)| t.visible).filter_map(|(id, t)| {
        let radius = scene.resolve_trap_style(t).radius;
        ray.disc_distance(t.position, radius).map(|d| (d, EntityRef::Trap(id)))
    });
    let mut hits: Vec<_> = atoms.chain(traps).collect();
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits.into_iter().map(|(_, hit)| hit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomdance_scene::{Atom, Trap, TrapKind};
    use glam::camera::rh::{proj::directx::perspective, view::look_at_mat4};

    // From above, the centre pixel hits the atom sitting in a trap, a pixel
    // over a lone trap hits the trap, and empty space hits nothing.
    #[test]
    fn picks_the_nearest_entity_under_the_cursor() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let lone = scene.add_trap(Trap::new(Vec3::new(2.0, 0.0, 0.0), TrapKind::Static));
        let camera = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y),
            proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
        };
        let (w, h) = (400.0, 400.0);
        let at = |x: f32, y: f32| Ray::through(&camera, x, y, w, h).and_then(|r| pick(&scene, &r).first().copied());

        assert_eq!(at(200.0, 200.0), Some(EntityRef::Atom(atom)));
        // World x = 2 at distance 10 with a 40° field of view.
        let px = 200.0 + 2.0 / (10.0 * 20f32.to_radians().tan()) * 200.0;
        assert_eq!(at(px, 200.0), Some(EntityRef::Trap(lone)));
        assert_eq!(at(200.0, 20.0), None);

        let ray = Ray::through(&camera, 200.0, 200.0, w, h).expect("ray");
        let floor = ray.on_plane(0.0).expect("hits the floor");
        assert!(floor.length() < 1e-3, "centre ray should meet z = 0 at the origin, got {floor}");
    }
}
