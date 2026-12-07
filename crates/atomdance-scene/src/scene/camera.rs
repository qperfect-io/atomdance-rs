// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Camera accessors, auto-fit, and camera-specific tweens.

use glam::Vec2;

use super::Scene;
use crate::timeline::{ChannelKind, Segment, SegmentKind, TrackId};
use crate::{Camera, CameraMode, Transition};

impl Scene {
    /// The camera at the cursor.
    pub fn camera(&self) -> &Camera {
        &self.evaluated.camera
    }

    /// Mutable access to the camera at the cursor.
    pub fn camera_mut(&mut self) -> &mut Camera {
        &mut self.evaluated.camera
    }

    /// Switch the camera mode (orthographic or perspective) instantly.
    pub fn set_camera(&mut self, mode: CameraMode) {
        self.evaluated.camera.mode = mode;
    }

    /// Fit the orthographic camera to contain all visible content — traps,
    /// atoms, and shapes (including text labels and arrows), so an annotation
    /// at the edge of the figure stays on-screen.
    ///
    /// Fits a square viewport. Use [`Scene::fit_to_content_in`] when the
    /// viewport size is known.
    pub fn fit_to_content(&mut self, padding: f32) {
        self.fit_to_content_in(padding, 1.0, 1.0);
    }

    /// [`Scene::fit_to_content`] for a viewport of `width` x `height` (pixels or
    /// any unit; only the ratio matters), so content wider than the viewport's
    /// shape stays on-screen.
    ///
    /// ```
    /// use atomdance_scene::{Scene, Trap, TrapKind};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// for i in 0..11 {
    ///     scene.add_trap(Trap::new(Vec3::new(i as f32 * 2.0, 0.0, 0.0), TrapKind::Static));
    /// }
    /// // Frame the 20-unit row for a portrait 600 x 1000 export.
    /// scene.fit_to_content_in(1.0, 600.0, 1000.0);
    /// ```
    pub fn fit_to_content_in(&mut self, padding: f32, width: f32, height: f32) {
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        let ev = &self.evaluated;
        if let Some((lo, hi)) =
            self.bounds_of(ev.traps.values(), ev.atoms.values(), ev.shapes.values())
        {
            min = lo;
            max = hi;
        }
        // AOD spots are render-derived (not entities/shapes), so include them
        // explicitly when the array is on.
        for (_, aod) in &self.evaluated.aods {
            if aod.enabled && aod.visible {
                let r = aod.style.radius.unwrap_or_else(|| self.evaluated.theme.trap_style().radius);
                for p in aod.spot_positions() {
                    let p = p.truncate();
                    min = min.min(p - Vec2::splat(r));
                    max = max.max(p + Vec2::splat(r));
                }
            }
        }

        if min.x.is_finite() && max.x.is_finite() {
            self.evaluated.camera.fit_to_bounds_in(min, max, padding, width / height);
        }
    }

    /// Bounds of the authored figure: the base frame's visible traps, atoms and
    /// shapes, or the live ones while no timeline is attached. Unlike the live
    /// state it does not follow playback. `None` for an empty scene.
    pub(crate) fn authored_bounds(&self) -> Option<(Vec2, Vec2)> {
        match &self.base {
            Some(b) => self.bounds_of(b.traps.values(), b.atoms.values(), b.shapes.values()),
            None => {
                let ev = &self.evaluated;
                self.bounds_of(ev.traps.values(), ev.atoms.values(), ev.shapes.values())
            }
        }
    }

    // Bounding box of the visible entities among these, including their radii
    // and text extents.
    fn bounds_of<'a>(
        &self,
        traps: impl Iterator<Item = &'a crate::Trap>,
        atoms: impl Iterator<Item = &'a crate::Atom>,
        shapes: impl Iterator<Item = &'a crate::Shape>,
    ) -> Option<(Vec2, Vec2)> {
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        let mut add = |lo: Vec2, hi: Vec2| {
            min = min.min(lo);
            max = max.max(hi);
        };
        for trap in traps.filter(|t| t.visible) {
            let (p, r) = (trap.position.truncate(), self.resolve_trap_style(trap).radius);
            add(p - Vec2::splat(r), p + Vec2::splat(r));
        }
        for atom in atoms.filter(|a| a.visible) {
            let (p, r) = (atom.position.truncate(), self.resolve_atom_style(atom).radius);
            add(p - Vec2::splat(r), p + Vec2::splat(r));
        }
        for (lo, hi) in shapes.filter(|s| s.visible).filter_map(|s| s.world_bounds()) {
            add(lo, hi);
        }
        min.x.is_finite().then_some((min, max))
    }

    /// Smoothly pan the camera to a new center position. Camera center is
    /// displacement-native (like an entity): a timed pan is a relative `Move`,
    /// an instant set a `Teleport` — so the easing is unused (motion is physical).
    pub fn animate_camera_center(&mut self, to: Vec2, transition: Transition) {
        if let CameraMode::Orthographic { center, .. } = self.evaluated.camera.mode {
            let start = f64::from(self.cursor() + transition.delay);
            let seg = Segment::camera_center(start, center, to, transition.duration);
            self.push_segment(TrackId::Camera, ChannelKind::CameraCenter, seg);
        }
    }

    /// Smoothly zoom the camera to a new zoom level.
    pub fn animate_camera_zoom(&mut self, to: f32, transition: Transition) {
        if let CameraMode::Orthographic { zoom, .. } = self.evaluated.camera.mode {
            let start = self.cursor() + transition.delay;
            self.push_segment(TrackId::Camera, ChannelKind::CameraZoom, Segment {
                start: f64::from(start),
                duration: f64::from(transition.duration),
                kind: SegmentKind::CameraZoom { from: zoom, to, easing: transition.easing },
            });
        }
    }
}
