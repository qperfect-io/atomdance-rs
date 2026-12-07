// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use glam::{Mat4, Vec2, Vec3};
use glam::camera::rh::{proj::directx, view::look_at_mat4};

/// Camera projection mode.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CameraMode {
    /// Top-down 2D view (default and most common).
    Orthographic {
        /// World point at the centre of the view.
        center: Vec2,
        /// World-units visible per screen height.
        zoom: f32,
        /// Rotation around the view axis in radians (usually 0).
        rotation: f32,
    },

    /// 3D perspective view.
    Perspective {
        /// Camera position in world space.
        eye: Vec3,
        /// World point the camera looks at.
        target: Vec3,
        /// Up direction of the view.
        up: Vec3,
        /// Vertical field of view in radians.
        fov_y: f32,
    },
}

impl Default for CameraMode {
    fn default() -> Self {
        Self::Orthographic {
            center: Vec2::ZERO,
            zoom: 10.0,
            rotation: 0.0,
        }
    }
}

impl CameraMode {
    /// Drag the view by a pixel delta: the world follows the pointer. Screen y
    /// points down, world y up, and the drag follows the camera's rotation.
    /// `viewport_h` is the viewport height in the same units as the delta.
    /// A perspective camera is left unchanged.
    ///
    /// ```
    /// use atomdance_scene::CameraMode;
    /// use glam::Vec2;
    ///
    /// // 10 world units on a 100 px tall viewport: 0.1 unit per pixel.
    /// let mut cam = CameraMode::Orthographic { center: Vec2::ZERO, zoom: 10.0, rotation: 0.0 };
    /// // Dragging 20 px right shows what was to the left: the centre moves -2 in x.
    /// cam.pan_pixels(20.0, 0.0, 100.0);
    /// let CameraMode::Orthographic { center, .. } = cam else { unreachable!() };
    /// assert!((center - Vec2::new(-2.0, 0.0)).length() < 1e-5);
    /// ```
    pub fn pan_pixels(&mut self, dx: f32, dy: f32, viewport_h: f32) {
        if let Self::Orthographic { center, zoom, rotation } = self {
            let world_per_px = *zoom / viewport_h.max(1.0);
            *center -= Vec2::from_angle(*rotation).rotate(Vec2::new(dx, -dy)) * world_per_px;
        }
    }

    /// Scale the visible height by `factor` (below 1 zooms in), clamped to a
    /// range that keeps the projection usable. A perspective camera is left
    /// unchanged.
    ///
    /// ```
    /// use atomdance_scene::CameraMode;
    ///
    /// let mut cam = CameraMode::default(); // zoom 10
    /// cam.zoom_by(0.5);
    /// assert!(matches!(cam, CameraMode::Orthographic { zoom, .. } if zoom == 5.0));
    /// ```
    pub fn zoom_by(&mut self, factor: f32) {
        if let Self::Orthographic { zoom, .. } = self {
            *zoom = (*zoom * factor).clamp(0.05, 1.0e5);
        }
    }
}

/// Camera state with projection computation.
///
/// The scene owns one camera ([`Scene::camera`](crate::Scene::camera)); set
/// its mode with [`Scene::set_camera`](crate::Scene::set_camera).
///
/// ```
/// use atomdance_scene::{Camera, CameraMode};
/// use glam::Vec2;
///
/// // A 2D view centred on (5, 0), 20 world units tall.
/// let cam = Camera {
///     mode: CameraMode::Orthographic { center: Vec2::new(5.0, 0.0), zoom: 20.0, rotation: 0.0 },
///     controls_enabled: true,
/// };
/// // The world-to-clip matrix for an 800 x 600 viewport.
/// let proj = cam.projection(800.0, 600.0);
/// // The view centre maps to the middle of the screen.
/// let p = proj.project_point3(glam::Vec3::new(5.0, 0.0, 0.0));
/// assert!(p.x.abs() < 1e-6 && p.y.abs() < 1e-6);
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Camera {
    /// Projection and view parameters.
    pub mode: CameraMode,
    /// Whether an interactive driver should let the user pan and zoom.
    pub controls_enabled: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            mode: CameraMode::default(),
            controls_enabled: true,
        }
    }
}

impl Camera {
    /// Compute the projection matrix for a viewport of the given size in pixels.
    pub fn projection(&self, viewport_width: f32, viewport_height: f32) -> Mat4 {
        match self.mode {
            CameraMode::Orthographic {
                center,
                zoom,
                rotation,
            } => {
                let aspect = viewport_width / viewport_height;
                let half_h = zoom / 2.0;
                let half_w = half_h * aspect;

                let proj = directx::orthographic(
                    -half_w, half_w, -half_h, half_h, -100.0, 100.0,
                );
                let view = Mat4::from_rotation_z(-rotation)
                    * Mat4::from_translation(Vec3::new(-center.x, -center.y, 0.0));

                proj * view
            }
            CameraMode::Perspective {
                eye,
                target,
                up,
                fov_y,
            } => {
                let aspect = viewport_width / viewport_height;
                let proj = directx::perspective(fov_y, aspect, 0.1, 1000.0);
                let view = look_at_mat4(eye, target, up);
                proj * view
            }
        }
    }

    /// Auto-fit to show all content within the given bounding box with padding,
    /// on a square viewport. See [`Camera::fit_to_bounds_in`] for other shapes.
    pub fn fit_to_bounds(&mut self, min: Vec2, max: Vec2, padding: f32) {
        self.fit_to_bounds_in(min, max, padding, 1.0);
    }

    /// Auto-fit to show the bounding box with padding on a viewport of the
    /// given `aspect` (width / height), so wide content on a portrait viewport
    /// is not cut off at the sides.
    ///
    /// ```
    /// use atomdance_scene::{Camera, CameraMode};
    /// use glam::Vec2;
    ///
    /// let mut cam = Camera::default();
    /// // A 20-unit row on a 600 x 1000 viewport: the zoom (visible height)
    /// // grows so the visible width, zoom * 0.6, still covers the row.
    /// cam.fit_to_bounds_in(Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0), 0.0, 0.6);
    /// let CameraMode::Orthographic { zoom, .. } = cam.mode else { unreachable!() };
    /// assert!((zoom * 0.6 - 20.0).abs() < 1e-4);
    /// ```
    pub fn fit_to_bounds_in(&mut self, min: Vec2, max: Vec2, padding: f32, aspect: f32) {
        let center = (min + max) / 2.0;
        let extent = max - min + Vec2::splat(padding * 2.0);
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
        // Zoom is the visible height. Never collapse to ~0 (a single-point bound
        // with no padding would otherwise give a non-invertible projection).
        let zoom = extent.y.max(extent.x / aspect).max(0.1);
        self.mode = CameraMode::Orthographic {
            center,
            zoom,
            rotation: 0.0,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec2, Vec3};

    #[test]
    fn default_camera_is_orthographic() {
        let cam = Camera::default();
        match cam.mode {
            CameraMode::Orthographic {
                center, zoom, rotation,
            } => {
                assert!((center - Vec2::ZERO).length() < 0.01);
                assert!((zoom - 10.0).abs() < 0.01);
                assert!((rotation - 0.0).abs() < 0.01);
            }
            _ => panic!("expected Orthographic"),
        }
    }

    #[test]
    fn perspective_projection() {
        let cam = Camera {
            mode: CameraMode::Perspective {
                eye: Vec3::new(0.0, 0.0, 10.0),
                target: Vec3::ZERO,
                up: Vec3::Y,
                fov_y: std::f32::consts::FRAC_PI_4,
            },
            controls_enabled: true,
        };
        let proj = cam.projection(800.0, 600.0);
        // The target lands at the centre; a unit offset at the target's depth
        // spans 1 / (distance · tan(fov/2)) of NDC, divided by the aspect in x.
        let half = 10.0 * (std::f32::consts::FRAC_PI_8).tan();
        assert!(proj.project_point3(Vec3::ZERO).truncate().length() < 1e-5);
        let right = proj.project_point3(Vec3::X);
        assert!((right.x - 1.0 / (half * 800.0 / 600.0)).abs() < 1e-4, "{right:?}");
        assert!(right.y.abs() < 1e-5);
        let up = proj.project_point3(Vec3::Y);
        assert!((up.y - 1.0 / half).abs() < 1e-4, "{up:?}");
    }

    #[test]
    fn pan_follows_the_pointer_on_a_rotated_camera() {
        let mut cam = Camera {
            mode: CameraMode::Orthographic { center: Vec2::new(1.0, 2.0), zoom: 10.0, rotation: 0.7 },
            controls_enabled: true,
        };
        let (w, h) = (300.0, 200.0);
        let screen = |cam: &Camera, p: Vec3| {
            let ndc = cam.projection(w, h).project_point3(p);
            Vec2::new((ndc.x + 1.0) * 0.5 * w, (1.0 - ndc.y) * 0.5 * h)
        };
        let p = Vec3::new(3.0, -1.0, 0.0);
        let before = screen(&cam, p);
        cam.mode.pan_pixels(25.0, -40.0, h);
        let after = screen(&cam, p);
        assert!((after - before - Vec2::new(25.0, -40.0)).length() < 1e-3, "{before:?} -> {after:?}");
    }

    #[test]
    fn zoom_by_clamps() {
        let mut cam = CameraMode::default();
        cam.zoom_by(0.0);
        assert!(matches!(cam, CameraMode::Orthographic { zoom, .. } if zoom == 0.05));
        cam.zoom_by(1.0e9);
        assert!(matches!(cam, CameraMode::Orthographic { zoom, .. } if zoom == 1.0e5));
    }

    #[test]
    fn fit_to_bounds_in_keeps_the_wide_axis() {
        let mut cam = Camera::default();
        // 20 x 2 on a 2:1 viewport: height 10 shows width 20.
        cam.fit_to_bounds_in(Vec2::new(0.0, 0.0), Vec2::new(20.0, 2.0), 0.0, 2.0);
        let CameraMode::Orthographic { zoom, .. } = cam.mode else { panic!() };
        assert!((zoom - 10.0).abs() < 1e-4, "zoom = {zoom}");
        // A degenerate aspect falls back to a square fit.
        cam.fit_to_bounds_in(Vec2::new(0.0, 0.0), Vec2::new(20.0, 2.0), 0.0, 0.0);
        let CameraMode::Orthographic { zoom, .. } = cam.mode else { panic!() };
        assert!((zoom - 20.0).abs() < 1e-4, "zoom = {zoom}");
    }

    #[test]
    fn fit_to_bounds() {
        let mut cam = Camera::default();
        cam.fit_to_bounds(Vec2::new(-5.0, -5.0), Vec2::new(5.0, 5.0), 1.0);
        match cam.mode {
            CameraMode::Orthographic { center, zoom, .. } => {
                assert!((center.x - 0.0).abs() < 0.01);
                assert!((center.y - 0.0).abs() < 0.01);
                // extent = (12, 12) after padding, zoom = max(12, 12) = 12
                assert!(zoom >= 12.0, "zoom = {}", zoom);
            }
            _ => panic!("expected Orthographic"),
        }
    }

    #[test]
    fn fit_to_bounds_asymmetric() {
        let mut cam = Camera::default();
        cam.fit_to_bounds(Vec2::new(0.0, 0.0), Vec2::new(10.0, 5.0), 0.0);
        match cam.mode {
            CameraMode::Orthographic { center, zoom, .. } => {
                assert!(
                    (center.x - 5.0).abs() < 0.01,
                    "center.x = {}",
                    center.x
                );
                assert!(
                    (center.y - 2.5).abs() < 0.01,
                    "center.y = {}",
                    center.y
                );
                assert!((zoom - 10.0).abs() < 0.01, "zoom = {}", zoom);
            }
            _ => panic!("expected Orthographic"),
        }
    }
}