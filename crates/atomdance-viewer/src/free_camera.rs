// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Free camera navigation over the scene, independent of the scripted
//! (timeline-driven) camera. Any pan or zoom enters free mode; while free, the
//! scripted camera keeps advancing under playback and its framing is drawn as a
//! rectangle, with a button to return control to it.
//!
//! Input and application are split so callers can drive it from either egui
//! pointer input ([`input_egui`](FreeCamera::input_egui)) or their own event
//! loop. Per frame, around the scene paint:
//! ```ignore
//! freecam.input_egui(ctx, rect, egui::PointerButton::Middle, scene);
//! let scripted = freecam.begin(scene);   // overrides the camera if free
//! // ... render the scene ...
//! freecam.end(ctx, rect, scene, scripted); // draw viewport rect, restore
//! freecam.floating_return(ctx, rect);      // "back to scripted" button
//! ```

use atomdance_scene::{CameraMode, Scene};
use egui::{Pos2, Rect, Stroke};
use glam::Vec2;

/// Free-navigation camera state. Inactive until the user pans or zooms.
#[derive(Default)]
pub struct FreeCamera {
    active: bool,
    /// The free view; always orthographic.
    view: CameraMode,
    /// A pan gesture in progress — set when the pan button goes down over the
    /// canvas, so the drag keeps panning even after the pointer leaves it.
    panning: bool,
}

impl FreeCamera {
    /// Whether the free camera is currently overriding the scripted one.
    pub fn active(&self) -> bool {
        self.active
    }

    /// The free camera's world-space centre — the middle of the visible canvas
    /// while free navigation is active.
    pub fn center(&self) -> Vec2 {
        match self.view {
            CameraMode::Orthographic { center, .. } => center,
            CameraMode::Perspective { .. } => Vec2::ZERO,
        }
    }

    /// Drag the world by a pixel delta (screen y is down, world y up), entering
    /// free mode on first use. `viewport_h` is the canvas height in the same
    /// units as the delta. See [`CameraMode::pan_pixels`].
    pub fn pan_pixels(&mut self, dx: f32, dy: f32, viewport_h: f32, scene: &Scene) {
        self.ensure(scene);
        self.view.pan_pixels(dx, dy, viewport_h);
    }

    /// Zoom by a scroll amount (positive zooms in), entering free mode.
    pub fn zoom_by(&mut self, scroll: f32, scene: &Scene) {
        self.ensure(scene);
        self.view.zoom_by(1.0 - scroll * 0.001);
    }

    /// Apply egui pan (`pan_button` drag) and wheel-zoom input over `rect`.
    pub fn input_egui(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        pan_button: egui::PointerButton,
        scene: &Scene,
    ) {
        let over = ctx
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| rect.contains(p));
        let (down, pressed) = ctx.input(|i| (i.pointer.button_down(pan_button), i.pointer.button_pressed(pan_button)));
        // A pan starts only with a press over the canvas, but continues
        // wherever the pointer goes until the button is released — so a drag
        // off-canvas keeps panning, and one begun on a panel never pans.
        self.panning = down && (self.panning || (over && pressed));
        if self.panning {
            let delta = ctx.input(|i| i.pointer.delta());
            if delta != egui::Vec2::ZERO {
                self.pan_pixels(delta.x, delta.y, rect.height(), scene);
            }
        }
        // Wheel-zoom stays gated to the canvas — no drag to carry off-rect.
        if over {
            let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.zoom_by(scroll, scene);
            }
        }
    }

    /// When active, override the scene camera so it renders the free view.
    /// Returns the scripted camera to restore in [`end`](Self::end).
    pub fn begin(&self, scene: &mut Scene) -> Option<CameraMode> {
        if !self.active {
            return None;
        }
        let scripted = scene.camera().mode;
        scene.set_camera(self.view);
        Some(scripted)
    }

    /// Draw the scripted camera's framing as a rectangle (mapped through the
    /// current free view) and restore the scripted camera. Pass the value
    /// returned by [`begin`](Self::begin).
    pub fn end(&self, ctx: &egui::Context, rect: Rect, scene: &mut Scene, scripted: Option<CameraMode>) {
        self.end_clipped(ctx, rect, rect, scene, scripted);
    }

    /// [`end`](Self::end) for a scene drawn under panels: `rect` is the area
    /// the scene is rendered into, `clip` the part of it left uncovered, so
    /// the outline never crosses the panels.
    pub fn end_clipped(
        &self,
        ctx: &egui::Context,
        rect: Rect,
        clip: Rect,
        scene: &mut Scene,
        scripted: Option<CameraMode>,
    ) {
        let Some(mode) = scripted else { return };
        if let CameraMode::Orthographic { center, zoom, rotation } = mode {
            let aspect = rect.width() / rect.height().max(1.0);
            let (hw, hh) = (zoom * 0.5 * aspect, zoom * 0.5);
            let (sin, cos) = rotation.sin_cos();
            let corner = |dx: f32, dy: f32| {
                let w = Vec2::new(center.x + dx * cos - dy * sin, center.y + dx * sin + dy * cos);
                let s = scene.world_to_screen(w, rect.width(), rect.height());
                Pos2::new(rect.left() + s.x, rect.top() + s.y)
            };
            let p = [corner(-hw, -hh), corner(hw, -hh), corner(hw, hh), corner(-hw, hh)];
            let painter = ctx
                .layer_painter(egui::LayerId::new(
                    egui::Order::Middle,
                    egui::Id::unique("ad_freecam_rect"),
                ))
                .with_clip_rect(clip);
            let stroke = Stroke::new(1.5, ctx.global_style().visuals.strong_text_color());
            for i in 0..4 {
                painter.line_segment([p[i], p[(i + 1) % 4]], stroke);
            }
        }
        scene.set_camera(mode);
    }

    /// A floating button at the top-right of `rect`, shown only while the free
    /// camera is active; clicking returns to the scripted camera.
    pub fn floating_return(&mut self, ctx: &egui::Context, rect: Rect) {
        if !self.active {
            return;
        }
        egui::Area::new(egui::Id::unique("ad_freecam_return"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(Pos2::new(rect.right() - 10.0, rect.top() + 10.0))
            .show(ctx, |ui| {
                if ui
                    .button("\u{2316} Scene camera")
                    .on_hover_text("Return to the scene's own camera")
                    .clicked()
                {
                    self.active = false;
                }
            });
    }

    // Enter free mode, seeding the free view from the current scripted camera so
    // the view doesn't jump.
    fn ensure(&mut self, scene: &Scene) {
        if self.active {
            return;
        }
        self.view = match scene.camera().mode {
            ortho @ CameraMode::Orthographic { .. } => ortho,
            CameraMode::Perspective { .. } => CameraMode::default(),
        };
        self.active = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_follows_the_pointer_on_a_rotated_camera() {
        let mut scene = Scene::new();
        scene.set_camera(CameraMode::Orthographic { center: Vec2::ZERO, zoom: 10.0, rotation: std::f32::consts::FRAC_PI_2 });
        let mut cam = FreeCamera::default();
        let p = Vec2::new(2.0, 1.0);
        let before = scene.world_to_screen(p, 100.0, 100.0);
        cam.pan_pixels(10.0, 0.0, 100.0, &scene);
        let scripted = cam.begin(&mut scene);
        let after = scene.world_to_screen(p, 100.0, 100.0);
        scene.set_camera(scripted.unwrap());
        assert!((after - before - Vec2::new(10.0, 0.0)).length() < 1e-3, "{before:?} -> {after:?}");
    }
}
