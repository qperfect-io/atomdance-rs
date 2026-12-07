// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! The viewer's 3D camera and viewport guides, modelled on Blender's 3D
//! viewport and built on the same idea as the 2D [`FreeCamera`]:
//!
//! - By default the view follows the **scene camera**. A perspective scene
//!   camera is used as is. An orthographic (2D) one is turned into a tilted
//!   view over the same area: it looks at the 2D camera's centre, from far
//!   enough to show its `zoom` height, turned by its rotation. So a timeline
//!   that pans or zooms the 2D camera also steers the default 3D view.
//! - Navigating switches to a **free** orbit camera, seeded from the current
//!   view so nothing jumps. While free, the scene camera is drawn in the scene
//!   as a camera outline (a pyramid with a triangle marking its up side).
//!
//! Navigation, as in Blender: middle drag orbits, Shift + middle drag pans,
//! the wheel zooms. Left drag also orbits and right drag pans, for trackpads.
//! Views ([`View`]): numpad (or top-row) 1 front, 3 right, 7 top, with Ctrl
//! the opposite side; 5 switches perspective and orthographic; 0 returns to
//! the scene camera; Home frames the whole scene. The navigation gizmo in the
//! top-right corner shows the axes; click an axis to look along it, drag it to
//! orbit.
//!
//! A floor grid lies just under the scene, with the `y = 0` line in red (the x
//! axis) and the `x = 0` line in green (the y axis).
//!
//! [`FreeCamera`]: crate::FreeCamera

use std::f32::consts::{FRAC_PI_2, PI};

use atomdance_render::scene3d::{Camera3d, Vertex3d, RenderData3d};
use atomdance_scene::{CameraMode, Color, Scene};
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke};
use glam::camera::rh::proj::directx::{orthographic, perspective};
use glam::camera::rh::view::look_at_mat4;
use glam::{Mat4, Vec2, Vec3};

/// Vertical field of view of the orbit camera.
const FOV_Y: f32 = std::f32::consts::FRAC_PI_4;
/// Elevation of the default view over a 2D scene camera: tilted enough to show
/// height, close enough to top-down to read the layout.
const DEFAULT_PITCH: f32 = 0.9;
/// Lines drawn on each side of the grid's centre.
const GRID_HALF_LINES: i32 = 50;

const RED: Color32 = Color32::from_rgb(235, 85, 85);
const GREEN: Color32 = Color32::from_rgb(110, 200, 95);
const BLUE: Color32 = Color32::from_rgb(90, 145, 240);

/// A view straight along an axis, as on Blender's numpad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// From −y, looking towards +y (numpad 1).
    Front,
    /// From +y (Ctrl + numpad 1).
    Back,
    /// From +x (numpad 3).
    Right,
    /// From −x (Ctrl + numpad 3).
    Left,
    /// From +z, looking down with +y up on screen (numpad 7).
    Top,
    /// From −z (Ctrl + numpad 7).
    Bottom,
}

impl View {
    /// Orbit `(yaw, pitch)` that looks along this view.
    fn angles(self) -> (f32, f32) {
        match self {
            View::Front => (-FRAC_PI_2, 0.0),
            View::Back => (FRAC_PI_2, 0.0),
            View::Right => (0.0, 0.0),
            View::Left => (PI, 0.0),
            View::Top => (-FRAC_PI_2, FRAC_PI_2),
            View::Bottom => (-FRAC_PI_2, -FRAC_PI_2),
        }
    }
}

/// A camera circling `target` at `distance`, `yaw` around the z axis and
/// `pitch` above the xy plane. Scene z is up.
#[derive(Clone, Copy, Debug)]
struct Orbit {
    target: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
    ortho: bool,
}

impl Orbit {
    fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + self.distance * Vec3::new(cp * cy, cp * sy, sp)
    }

    /// Screen right and up in world space. Built from the yaw rather than a
    /// fixed z-up, so straight top and bottom views stay well defined.
    fn right_up(&self) -> (Vec3, Vec3) {
        let (sy, cy) = self.yaw.sin_cos();
        let right = Vec3::new(-sy, cy, 0.0);
        let forward = (self.target - self.eye()).normalize_or(Vec3::NEG_Z);
        (right, right.cross(forward))
    }

    fn camera(&self, aspect: f32) -> Camera3d {
        let (_, up) = self.right_up();
        let view = look_at_mat4(self.eye(), self.target, up);
        let proj = if self.ortho {
            // Same size at the target as the perspective view, so switching
            // keeps the framing.
            let h = self.distance * (FOV_Y * 0.5).tan();
            let far = self.distance * 100.0;
            orthographic(-h * aspect, h * aspect, -h, h, -far, far)
        } else {
            perspective(FOV_Y, aspect, self.distance * 0.01, self.distance * 100.0)
        };
        Camera3d { view, proj }
    }

    /// The orbit matching a camera at `eye` looking at `target`.
    fn looking(eye: Vec3, target: Vec3) -> Self {
        let d = eye - target;
        let distance = d.length().max(1e-3);
        Self {
            target,
            distance,
            yaw: d.y.atan2(d.x),
            pitch: (d.z / distance).clamp(-1.0, 1.0).asin(),
            ortho: false,
        }
    }

    fn rotate(&mut self, delta: egui::Vec2) {
        self.yaw -= delta.x * 0.01;
        self.pitch = (self.pitch + delta.y * 0.01).clamp(-FRAC_PI_2, FRAC_PI_2);
    }

    /// Move the target in the view plane so the scene follows the pointer.
    fn pan(&mut self, delta: egui::Vec2, viewport_h: f32) {
        let (right, up) = self.right_up();
        let per_point = 2.0 * self.distance * (FOV_Y * 0.5).tan() / viewport_h.max(1.0);
        self.target += (-right * delta.x + up * delta.y) * per_point;
    }
}

/// The viewer's 3D camera: the scene camera by default, a free orbit once the
/// user navigates.
#[derive(Default)]
pub struct OrbitCamera {
    free: Option<Orbit>,
    /// The scene camera's view this frame, and the orbit to seed free mode
    /// from. Refreshed by [`frame`](Self::frame).
    scene_view: Option<(Camera3d, Orbit)>,
    /// Content bounds this frame, for the floor and for framing.
    bounds: Option<(Vec3, Vec3)>,
    /// The button of the drag in progress, so a drag that leaves the canvas
    /// keeps going until released.
    dragging: Option<egui::PointerButton>,
}

impl OrbitCamera {
    /// Whether the free orbit is overriding the scene camera.
    pub fn active(&self) -> bool {
        self.free.is_some()
    }

    /// Update from this frame's scene and return the view to render: the free
    /// orbit if active, otherwise the scene camera.
    pub fn frame(&mut self, scene: &Scene, data: &RenderData3d, aspect: f32) -> Camera3d {
        self.bounds = data.bounds();
        let scene_view = match scene.camera().mode {
            CameraMode::Perspective { eye, target, up, fov_y } => (
                Camera3d { view: look_at_mat4(eye, target, up), proj: perspective(fov_y, aspect, 0.01, 1000.0) },
                Orbit::looking(eye, target),
            ),
            CameraMode::Orthographic { center, zoom, rotation } => {
                let orbit = from_2d(center, zoom, rotation, self.bounds);
                (orbit.camera(aspect), orbit)
            }
        };
        self.scene_view = Some(scene_view);
        match self.free {
            Some(orbit) => orbit.camera(aspect),
            None => scene_view.0,
        }
    }

    /// Apply mouse navigation over `rect` (see the module docs). The first
    /// movement enters free mode from the current view.
    pub fn input_egui(&mut self, ctx: &egui::Context, rect: Rect) {
        let (over, delta, scroll, shift) = ctx.input(|i| {
            let over = i.pointer.hover_pos().is_some_and(|p| rect.contains(p));
            (over, i.pointer.delta(), i.smooth_scroll_delta.y, i.modifiers.shift)
        });
        // A drag starts only with a press over the scene, so one begun on a
        // panel (the scrubber, say) never turns the view; once started it
        // keeps going until the button is released.
        let buttons = [egui::PointerButton::Middle, egui::PointerButton::Primary, egui::PointerButton::Secondary];
        self.dragging = match self.dragging {
            Some(d) if ctx.input(|i| i.pointer.button_down(d)) => Some(d),
            _ if over => buttons.into_iter().find(|&b| ctx.input(|i| i.pointer.button_pressed(b))),
            _ => None,
        };

        if let Some(button) = self.dragging.filter(|_| delta != egui::Vec2::ZERO) {
            let pan = match button {
                egui::PointerButton::Middle => shift,
                egui::PointerButton::Secondary => true,
                _ => false,
            };
            if let Some(orbit) = self.ensure() {
                if pan { orbit.pan(delta, rect.height()) } else { orbit.rotate(delta) }
            }
        }
        if over && scroll != 0.0
            && let Some(orbit) = self.ensure() {
                orbit.distance = (orbit.distance * (-scroll * 0.002).exp()).clamp(1e-3, 1e6);
            }
    }

    /// Look along an axis, keeping the target and distance.
    pub fn snap(&mut self, view: View) {
        if let Some(orbit) = self.ensure() {
            (orbit.yaw, orbit.pitch) = view.angles();
        }
    }

    /// Switch the free view between perspective and orthographic.
    pub fn toggle_ortho(&mut self) {
        if let Some(orbit) = self.ensure() {
            orbit.ortho = !orbit.ortho;
        }
    }

    /// Return to the scene camera.
    pub fn follow_scene(&mut self) {
        self.free = None;
    }

    /// Point at the middle of the scene, far enough back to see all of it.
    pub fn frame_all(&mut self) {
        let Some((min, max)) = self.bounds else { return };
        if let Some(orbit) = self.ensure() {
            orbit.target = (min + max) * 0.5;
            orbit.distance = ((max - min).length() * 1.2).max(1e-2);
        }
    }

    /// Lines to draw with the scene: the floor grid and, while the free orbit
    /// is active, the scene camera's outline. `aspect` shapes the outline;
    /// `background` picks a grid colour that reads on it.
    pub fn guides(&self, camera: &Camera3d, background: Color, aspect: f32) -> Vec<Vertex3d> {
        let mut lines = Vec::new();
        let eye = camera.view.inverse().w_axis.truncate();
        let floor = self.bounds.map_or(0.0, |(min, _)| min.z);
        let focus = self.free.or(self.scene_view.map(|(_, o)| o)).map_or(Vec3::ZERO, |o| o.target);
        floor_grid(&mut lines, focus, eye, floor, background);
        if let (Some(_), Some((scene_camera, _))) = (self.free, self.scene_view) {
            let size = 0.1 * (eye - focus).length().max(1e-3);
            camera_outline(&mut lines, &scene_camera, aspect, size, background);
        }
        lines
    }

    /// The navigation gizmo in the top-right corner of `rect`, with buttons
    /// under it for the scene camera and for perspective/orthographic.
    pub fn gizmo(&mut self, ctx: &egui::Context, rect: Rect, camera: &Camera3d) {
        const RADIUS: f32 = 38.0;
        const BALL: f32 = 9.0;
        let center = rect.right_top() + egui::vec2(-(RADIUS + 18.0), RADIUS + 18.0);
        let area = Rect::from_center_size(center, egui::Vec2::splat(2.0 * (RADIUS + BALL + 4.0)));

        // Each axis end in view space (x right, y up, z towards the viewer),
        // drawn back to front so the nearest ends sit on top.
        let mut ends: Vec<(Vec3, &str, Color32, View)> = [
            (Vec3::X, "X", RED, View::Right, View::Left),
            (Vec3::Y, "Y", GREEN, View::Back, View::Front),
            (Vec3::Z, "Z", BLUE, View::Top, View::Bottom),
        ]
        .into_iter()
        .flat_map(|(axis, name, color, pos, neg)| {
            [
                (camera.view.transform_vector3(axis), name, color, pos),
                (camera.view.transform_vector3(-axis), "", color, neg),
            ]
        })
        .collect();
        ends.sort_by(|a, b| a.0.z.total_cmp(&b.0.z));
        let at = |v: Vec3| center + egui::vec2(v.x, -v.y) * RADIUS;

        egui::Area::new(egui::Id::unique("ad_nav_gizmo"))
            .order(egui::Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                let response = ui.allocate_rect(area, Sense::click_and_drag());
                let painter = ui.painter();
                let hovered = response.hovered() || response.dragged();
                painter.circle_filled(center, RADIUS + BALL + 2.0, Color32::from_white_alpha(if hovered { 28 } else { 12 }));

                for &(v, name, color, _) in &ends {
                    let tip = at(v);
                    if name.is_empty() {
                        painter.circle_filled(tip, BALL, color.gamma_multiply(0.3));
                        painter.circle_stroke(tip, BALL, Stroke::new(1.5, color));
                    } else {
                        painter.line_segment([center, tip], Stroke::new(2.5, color));
                        painter.circle_filled(tip, BALL, color);
                        painter.text(tip, Align2::CENTER_CENTER, name, FontId::proportional(12.0), Color32::BLACK);
                    }
                }

                if response.dragged() {
                    if let Some(orbit) = self.ensure() {
                        orbit.rotate(response.drag_delta());
                    }
                } else if response.clicked() {
                    // The nearest end under the pointer wins, as drawn.
                    let hit = response.interact_pointer_pos().and_then(|p| {
                        ends.iter().rev().find(|(v, ..)| at(*v).distance(p) <= BALL + 2.0)
                    });
                    if let Some(&(.., view)) = hit {
                        self.snap(view);
                    }
                }
            });

        // Framed buttons under the gizmo, highlighted while their mode is on.
        let button = |text: &str, on: bool| {
            egui::Button::new(egui::RichText::new(text).size(13.0))
                .selected(on)
                .min_size(egui::vec2(62.0, 24.0))
                .corner_radius(4.0)
        };
        egui::Area::new(egui::Id::unique("ad_nav_buttons"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(egui::pos2(center.x, area.max.y + 6.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(button("\u{2316} camera", self.free.is_none()))
                        .on_hover_text("view through the scene camera (0)")
                        .clicked()
                    {
                        self.follow_scene();
                    }
                    let ortho = self.free.is_some_and(|o| o.ortho);
                    if ui
                        .add(button(if ortho { "ortho" } else { "persp" }, ortho))
                        .on_hover_text("switch perspective / orthographic (5)")
                        .clicked()
                    {
                        self.toggle_ortho();
                    }
                });
            });
    }

    /// Enter free mode seeded from the scene camera's view, so nothing jumps.
    /// `None` before the first [`frame`](Self::frame).
    fn ensure(&mut self) -> Option<&mut Orbit> {
        if self.free.is_none() {
            self.free = Some(self.scene_view?.1);
        }
        self.free.as_mut()
    }
}

/// The default 3D view for a 2D scene camera: looking at its centre (at the
/// middle of the content's height), tilted by [`DEFAULT_PITCH`], far enough to
/// show its `zoom` height, and turned so screen-right is the 2D camera's right.
fn from_2d(center: Vec2, zoom: f32, rotation: f32, bounds: Option<(Vec3, Vec3)>) -> Orbit {
    let z = bounds.map_or(0.0, |(min, max)| (min.z + max.z) * 0.5);
    Orbit {
        target: center.extend(z),
        // A little further back than the 2D height alone needs: tilted, the
        // near edge of the area comes closer and would be cut off.
        distance: (1.3 * zoom * 0.5 / (FOV_Y * 0.5).tan()).max(1e-3),
        yaw: rotation - FRAC_PI_2,
        pitch: DEFAULT_PITCH,
        ortho: false,
    }
}

/// A grid on the plane `z = floor` around `focus`, in four levels of power-of-
/// ten spacing (`s` to `1000 s`), each reaching `GRID_HALF_LINES` of its own
/// lines from the focus. `s` follows how far the eye is; the finest level
/// fades out and the coarsest fades in as it grows, so the levels just before
/// and after a step are the same and zooming never makes the grid pop or
/// shrink. Lines fade with distance from the focus in both directions, so
/// the grid has no hard edge. Coinciding lines of different levels add up,
/// which makes every tenth line stronger. The `y = 0` and `x = 0` lines are
/// the red x axis and green y axis.
fn floor_grid(lines: &mut Vec<Vertex3d>, focus: Vec3, eye: Vec3, floor: f32, background: Color) {
    let height = (eye.z - floor).abs().max((eye - focus).length() * 0.3).max(1e-3);
    let level = (height * 0.1).log10();
    let fine = level.floor();
    // How far through the current step: 0 just after it, 1 just before.
    let fading = level - fine;

    // Light lines on a dark background, dark ones on a light background.
    let luminance = 0.2126 * background.r + 0.7152 * background.g + 0.0722 * background.b;
    let ink = if luminance < 0.5 { 1.0 } else { 0.0 };
    let to_rgba = |c: Color32, alpha: f32| [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, alpha];

    // A line through `at` along `dir`, opaque level with the focus and fading
    // to nothing `half` away on either side.
    let mut faded = |at: Vec3, dir: Vec3, half: f32, color: [f32; 4]| {
        let clear = [color[0], color[1], color[2], 0.0];
        lines.extend([
            Vertex3d::new(at - dir * half, clear),
            Vertex3d::new(at, color),
            Vertex3d::new(at, color),
            Vertex3d::new(at + dir * half, clear),
        ]);
    };

    let n = GRID_HALF_LINES as f32;
    for (k, weight) in [(0.0, 1.0 - fading), (1.0, 1.0), (2.0, 1.0), (3.0, fading)] {
        let step = 10f32.powf(fine + k);
        let half = n * step;
        let first = (focus.truncate() / step).round() - Vec2::splat(n);
        for i in 0..=2 * GRID_HALF_LINES {
            let x = (first.x + i as f32) * step;
            let y = (first.y + i as f32) * step;
            // The axes are drawn on their own below.
            if (x / step).round() != 0.0 {
                let alpha = 0.07 * weight * (1.0 - (x - focus.x).abs() / half).max(0.0);
                faded(Vec3::new(x, focus.y, floor), Vec3::Y, half, [ink, ink, ink, alpha]);
            }
            if (y / step).round() != 0.0 {
                let alpha = 0.07 * weight * (1.0 - (y - focus.y).abs() / half).max(0.0);
                faded(Vec3::new(focus.x, y, floor), Vec3::X, half, [ink, ink, ink, alpha]);
            }
        }
    }

    // The axes reach about as far as the grid, fading the same way.
    let half = n * 10f32.powf(level + 2.0);
    let fade = |offset: f32| 0.85 * (1.0 - offset.abs() / half).max(0.0);
    faded(Vec3::new(focus.x, 0.0, floor), Vec3::X, half, to_rgba(RED, fade(focus.y)));
    faded(Vec3::new(0.0, focus.y, floor), Vec3::Y, half, to_rgba(GREEN, fade(focus.x)));
}

/// A camera outline in Blender's style: a pyramid from the eye to an image
/// rectangle `size` in front of it, and a triangle over the rectangle's top
/// edge marking which way is up.
fn camera_outline(lines: &mut Vec<Vertex3d>, camera: &Camera3d, aspect: f32, size: f32, background: Color) {
    let inverse = camera.view.inverse();
    let eye = inverse.w_axis.truncate();
    let (right, up, back) = (inverse.x_axis.truncate(), inverse.y_axis.truncate(), inverse.z_axis.truncate());
    // Half extents of the image at unit distance, from the projection.
    let (tx, ty) = half_extents(camera.proj, aspect);
    let center = eye - back * size;
    let corner = |sx: f32, sy: f32| center + right * (sx * tx * size) + up * (sy * ty * size);
    let corners = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];

    let luminance = 0.2126 * background.r + 0.7152 * background.g + 0.0722 * background.b;
    let ink = if luminance < 0.5 { 0.92 } else { 0.08 };
    let color = [ink, ink, ink, 0.95];
    let mut segment = |a: Vec3, b: Vec3| lines.extend([Vertex3d::new(a, color), Vertex3d::new(b, color)]);
    for i in 0..4 {
        segment(eye, corners[i]);
        segment(corners[i], corners[(i + 1) % 4]);
    }
    let base_left = corner(-0.6, 1.1);
    let base_right = corner(0.6, 1.1);
    let apex = corner(0.0, 1.1) + up * (0.7 * ty * size);
    segment(base_left, base_right);
    segment(base_right, apex);
    segment(apex, base_left);
}

/// Half width and height of the image at unit distance in front of the eye.
/// Orthographic projections have no such cone; they get a nominal one.
fn half_extents(proj: Mat4, aspect: f32) -> (f32, f32) {
    let perspective = proj.w_axis.w.abs() < 1e-6;
    if perspective && proj.y_axis.y != 0.0 && proj.x_axis.x != 0.0 {
        (1.0 / proj.x_axis.x, 1.0 / proj.y_axis.y)
    } else {
        let ty = (FOV_Y * 0.5).tan();
        (ty * aspect, ty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_round_trips_the_eye() {
        let orbit = Orbit { target: Vec3::new(1.0, 2.0, 3.0), distance: 7.0, yaw: 0.8, pitch: 0.4, ortho: false };
        let back = Orbit::looking(orbit.eye(), orbit.target);
        assert!((back.eye() - orbit.eye()).length() < 1e-4, "{:?} vs {:?}", back, orbit);
    }

    // The default view over a 2D camera keeps the 2D camera's right as screen
    // right, and looks at its centre.
    #[test]
    fn default_view_matches_2d_orientation() {
        let mut scene = Scene::new();
        scene.set_camera(CameraMode::Orthographic { center: Vec2::new(4.0, -2.0), zoom: 10.0, rotation: 0.0 });
        let camera = OrbitCamera::default().frame(&scene, &RenderData3d::default(), 1.0);
        let right = camera.view.transform_vector3(Vec3::X);
        assert!(right.x > 0.99, "world +x should point right, got {right}");
        let centre = camera.view.transform_point3(Vec3::new(4.0, -2.0, 0.0));
        assert!(centre.x.abs() < 1e-4 && centre.y.abs() < 1e-4, "centre off-axis: {centre}");
    }

    // Each numpad view looks along its axis with the expected screen axes,
    // including the straight-down top view.
    #[test]
    fn snapped_views_look_along_their_axis() {
        let mut orbit = OrbitCamera::default();
        orbit.frame(&Scene::new(), &RenderData3d::default(), 1.0);
        for (view, toward_viewer, screen_right, screen_up) in [
            (View::Front, Vec3::NEG_Y, Vec3::X, Vec3::Z),
            (View::Right, Vec3::X, Vec3::Y, Vec3::Z),
            (View::Top, Vec3::Z, Vec3::X, Vec3::Y),
            (View::Bottom, Vec3::NEG_Z, Vec3::X, Vec3::NEG_Y),
        ] {
            orbit.snap(view);
            let camera = orbit.frame(&Scene::new(), &RenderData3d::default(), 1.0);
            let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-4;
            assert!(near(camera.view.transform_vector3(toward_viewer), Vec3::Z), "{view:?}: wrong direction");
            assert!(near(camera.view.transform_vector3(screen_right), Vec3::X), "{view:?}: wrong right");
            assert!(near(camera.view.transform_vector3(screen_up), Vec3::Y), "{view:?}: wrong up");
        }
        assert!(orbit.active(), "snapping leaves the scene camera");
        orbit.follow_scene();
        assert!(!orbit.active());
    }

    // The grid's x = 0 line is green and its y = 0 line red, at floor height.
    #[test]
    fn grid_marks_the_axes_at_the_floor() {
        let mut lines = Vec::new();
        floor_grid(&mut lines, Vec3::ZERO, Vec3::new(0.0, -10.0, 10.0), -0.5, Color::BLACK);
        assert!(lines.iter().all(|l| l.position[2] == -0.5));
        let green = lines.iter().any(|l| l.position[0] == 0.0 && l.color[1] > l.color[0] && l.color[3] > 0.5);
        let red = lines.iter().any(|l| l.position[1] == 0.0 && l.color[0] > l.color[1] && l.color[3] > 0.5);
        assert!(green && red, "axis lines missing");
    }

    // Crossing a spacing step must not change how much floor the grid covers:
    // the reported bug was the grid shrinking tenfold at once.
    #[test]
    fn grid_coverage_is_continuous_across_spacing_steps() {
        let reach = |height: f32| {
            let mut lines = Vec::new();
            floor_grid(&mut lines, Vec3::ZERO, Vec3::new(0.0, 0.0, height), 0.0, Color::BLACK);
            // Each line is two halves sharing a visible middle vertex; how far
            // the visible lines reach.
            lines
                .chunks(4)
                .filter(|l| l[1].color[3] > 0.005)
                .flat_map(|l| [l[0].position, l[3].position])
                .map(|p| Vec2::new(p[0], p[1]).length())
                .fold(0.0f32, f32::max)
        };
        let (below, above) = (reach(9.99), reach(10.01));
        assert!((below / above - 1.0).abs() < 0.05, "grid reach jumps from {below} to {above}");
    }
}
