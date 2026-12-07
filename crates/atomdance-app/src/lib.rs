// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! A thin helper for drawing atomdance scenes inside an
//! [eframe](https://docs.rs/eframe)/egui application.
//!
//! The crate wires `atomdance-render` into egui's wgpu backend: the scene is
//! rendered off-screen (with MSAA) and composited into an egui panel. It is the
//! base of the composer and the demo games; for a standalone window with
//! playback controls, use `atomdance-viewer` instead.
//!
//! Three calls cover the common case:
//!
//! - [`run`] starts an eframe app on the wgpu backend.
//! - [`init_scene_renderer`] registers the scene renderer; call it once when
//!   the app is created.
//! - [`paint_scene`] draws a [`Scene`] into the current panel each frame
//!   ([`paint_scene_in`] draws into a given rectangle). [`to_world`] and
//!   [`to_screen`] convert between panel pixels and world coordinates for
//!   picking and overlays.
//!
//! The app owns the scene and drives its cursor (for example with
//! [`Scene::advance`] each frame).
//!
//! ```no_run
//! use atomdance_scene::{Atom, DrawMode, Scene};
//! use glam::Vec3;
//!
//! struct Demo {
//!     scene: Scene,
//! }
//!
//! impl eframe::App for Demo {
//!     fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
//!         egui::CentralPanel::default().show(ui, |ui| {
//!             atomdance_app::paint_scene(ui, &self.scene, &DrawMode::Default);
//!         });
//!     }
//! }
//!
//! atomdance_app::run("demo", |cc| {
//!     // Register the renderer before the first frame.
//!     atomdance_app::init_scene_renderer(cc);
//!     let mut scene = Scene::new();
//!     scene.add_atom(Atom::new(Vec3::ZERO));
//!     scene.fit_to_content(1.0);
//!     Box::new(Demo { scene })
//! });
//! ```

#![doc(
    html_logo_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg",
    html_favicon_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg"
)]

use std::sync::Arc;

use atomdance_render::{RenderData, SceneRenderer};
use atomdance_scene::{Anchor, Color, DrawMode, Scene, ShapeKind};


/// Default MSAA sample count for the live view (1 = off; 2/4/8 typical).
pub const LIVE_MSAA: u32 = 4;

// Live-view MSAA level. The scene is rendered off-screen at this sample count
// and composited into egui, so it can change at runtime (no egui restart).
static DESIRED_MSAA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(LIVE_MSAA);
// Bitmask of MSAA counts the live device supports (set by init_scene_renderer),
// so the UI can offer only usable levels. Defaults to the guaranteed {1, 4}.
static LIVE_MSAA_MASK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1 | 4);

/// Set the requested live-view MSAA sample count (1 = off; 2/4/8/16). Clamped to
/// what the GPU supports; takes effect on the next frame.
pub fn set_live_msaa(samples: u32) {
    DESIRED_MSAA.store(samples.max(1), std::sync::atomic::Ordering::Relaxed);
}

/// The current requested live-view MSAA sample count.
pub fn live_msaa() -> u32 {
    DESIRED_MSAA.load(std::sync::atomic::Ordering::Relaxed)
}

/// Bitmask of MSAA counts the live GPU supports (`mask & n != 0` tests count
/// `n`); use it to build an AA menu with only usable levels.
pub fn live_msaa_mask() -> u32 {
    LIVE_MSAA_MASK.load(std::sync::atomic::Ordering::Relaxed)
}

/// Initialize the wgpu scene renderer. Call once during [`eframe::CreationContext`].
pub fn init_scene_renderer(cc: &eframe::CreationContext) {
    let rs = cc
        .wgpu_render_state
        .as_ref()
        .expect("atomdance requires the wgpu eframe backend");
    let mask = atomdance_render::usable_msaa_mask(&rs.adapter, &rs.device, rs.target_format);
    LIVE_MSAA_MASK.store(mask, std::sync::atomic::Ordering::Relaxed);
    let renderer = SceneRenderer::with_caps(&rs.device, rs.target_format, live_msaa(), mask);
    rs.renderer.write().callback_resources.insert(renderer);
}

/// Paint the scene into the current egui panel using the given draw mode.
///
/// For schematic themes pass [`DrawMode::Default`]; for CCD pass
/// [`DrawMode::Ccd { .. }`]. The draw mode determines how atoms are rendered.
/// Traps and tweezers are always drawn schematically.
pub fn paint_scene(ui: &mut egui::Ui, scene: &Scene, draw_mode: &DrawMode) {
    let rect = ui.available_rect_before_wrap();
    paint_scene_in(ui, rect, scene, draw_mode);
    ui.allocate_rect(rect, egui::Sense::hover());
}

/// Paint the scene into an explicit `rect` (the projection takes that rect's
/// aspect), without reserving layout space. Use this to letterbox the scene to
/// a fixed output aspect ratio inside a larger panel.
pub fn paint_scene_in(ui: &mut egui::Ui, rect: egui::Rect, scene: &Scene, draw_mode: &DrawMode) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }

    let _ = draw_mode; // live view is always schematic (CCD is an export mode)
    // Render off-screen at physical pixels for a crisp, correctly-sized image.
    let ppp = ui.ctx().pixels_per_point();
    let render_data = RenderData::extract(scene, rect.width() * ppp, rect.height() * ppp);
    let bg = scene.background();

    let callback = egui_wgpu::Callback::new_paint_callback(
        rect,
        ScenePaintCallback {
            data: Arc::new(render_data),
            clear: atomdance_render::clear_color(*bg),
        },
    );
    ui.painter().add(callback);

    // The wgpu callback (circles/quads/tris) does not render text in egui's
    // render pass — glyphon's lifetimes don't fit the callback's. For the live
    // view we draw text with egui's own painter on top instead (the offscreen
    // video export still uses the wgpu text pipeline). Text shapes, then atom /
    // trap labels, matching the renderer's extraction.
    draw_scene_text(ui, rect, scene);
}

/// Project a screen point (egui coordinates) to a world position through the
/// scene camera, treating `rect` as the viewport. The point is taken relative to
/// `rect`'s top-left, then mapped by [`Scene::screen_to_world`].
pub fn to_world(scene: &Scene, rect: egui::Rect, p: egui::Pos2) -> glam::Vec2 {
    scene.screen_to_world(p.x - rect.left(), p.y - rect.top(), rect.width(), rect.height())
}

/// Project a world position to a screen point (egui coordinates) through the
/// scene camera, treating `rect` as the viewport. Inverse of [`to_world`].
pub fn to_screen(scene: &Scene, rect: egui::Rect, w: glam::Vec2) -> egui::Pos2 {
    let s = scene.world_to_screen(w, rect.width(), rect.height());
    egui::pos2(rect.left() + s.x, rect.top() + s.y)
}

// Draw the scene's text (text shapes, gate and entity labels, HUD) with the egui
// painter, projecting world → screen through the scene camera. Rotation is
// ignored (egui text is axis-aligned); for the schematic editor view that is
// acceptable.
fn draw_scene_text(ui: &egui::Ui, rect: egui::Rect, scene: &Scene) {
    let painter = ui.painter().with_clip_rect(rect);
    let to_screen = |w: glam::Vec2| to_screen(scene, rect, w);
    // Pixels per world unit (vertical), to turn a world text height into points.
    let ppu = (to_screen(glam::Vec2::new(0.0, 1.0)).y - to_screen(glam::Vec2::ZERO).y).abs().max(1e-3);
    // Rasterize label glyphs at an integer size (≤ RASTER_CAP) and stretch the
    // cached glyph mesh to the true on-screen size. This keeps zooming smooth
    // (no size-stepping "tremble"), lets labels keep growing with zoom (no
    // sudden shrink at a cap), and never rasterizes huge glyphs — the thing
    // that tanked the frame rate. (Video/PNG export uses the wgpu text pipeline,
    // not this path, so its text stays crisp at any size.)
    const RASTER_CAP: f32 = 256.0;
    let text = |pos: glam::Vec2, s: &str, anchor: Anchor, scale: f32, color: Color| {
        let sp = to_screen(pos);
        let desired = (scale * ppu).max(1.0);
        // Skip labels whose extent is entirely off-canvas — nothing to draw, and
        // it avoids stretching off-screen glyph meshes.
        let extent = (s.chars().count() as f32 * desired * 0.6).max(desired);
        if !rect.expand(extent).contains(sp) {
            return;
        }
        let c = color_to_egui(&color);
        // Integer raster size → egui caches a bounded set of glyph sizes.
        let raster = desired.min(RASTER_CAP).round().max(4.0);
        let galley = painter.layout_no_wrap(s.to_owned(), egui::FontId::proportional(raster), c);
        let tl = align_of(anchor).anchor_size(sp, galley.size()).min;
        // Scale the mesh to the exact desired size, about the anchor point.
        let k = desired / raster;
        let mut shape = egui::epaint::TextShape::new(tl, galley, c);
        shape.transform(egui::emath::TSTransform::new(sp.to_vec2() * (1.0 - k), k));
        painter.add(shape);
    };

    for (item, _) in atomdance_render::scene_labels(scene) {
        let [r, g, b, a] = item.color;
        text(glam::Vec2::new(item.x, item.y), &item.text, item.anchor, item.scale, Color::rgba(r, g, b, a));
    }
    // HUD text, at the physical size the wgpu pass laid the HUD out for, so the
    // text lines up with its panel and bar.
    let ppp = ui.ctx().pixels_per_point();
    for shape in scene.hud_overlays(rect.width() * ppp, rect.height() * ppp) {
        if let ShapeKind::Text { position, text: t, anchor, scale, .. } = &shape.kind {
            let color = shape.style.fill.unwrap_or(Color::WHITE);
            text(position.truncate(), t, *anchor, *scale, color);
        }
    }
}

fn align_of(anchor: Anchor) -> egui::Align2 {
    match anchor {
        Anchor::Center => egui::Align2::CENTER_CENTER,
        Anchor::TopLeft => egui::Align2::LEFT_TOP,
        Anchor::TopRight => egui::Align2::RIGHT_TOP,
        Anchor::BottomLeft => egui::Align2::LEFT_BOTTOM,
        Anchor::BottomRight => egui::Align2::RIGHT_BOTTOM,
    }
}

/// Render the scene's active timeline to a video file via `ffmpeg` (which must
/// be on `PATH`). See [`atomdance_render::export_video`]: the scene draws in its
/// own mode, the size is rounded down to even, `duration` of `0` uses the
/// timeline's length, and the cursor is restored afterwards. `on_progress` gets
/// `(frames_done, frames_total)` after each frame.
#[allow(clippy::too_many_arguments)]
pub fn export_video(
    scene: &mut Scene,
    path: &std::path::Path,
    width: u32,
    height: u32,
    fps: u32,
    duration: f32,
    speed: f32,
    on_progress: impl FnMut(u32, u32),
) -> Result<(), String> {
    atomdance_render::export_video(scene, path, width, height, fps, duration, speed, on_progress)
}

/// Convert an atomdance [`Color`] to an egui [`egui::Color32`].
pub fn color_to_egui(c: &Color) -> egui::Color32 {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    egui::Color32::from_rgba_unmultiplied(u(c.r), u(c.g), u(c.b), u(c.a))
}

/// Launch an eframe application with the wgpu backend enabled.
pub fn run(
    title: &str,
    app_creator: impl FnOnce(&eframe::CreationContext) -> Box<dyn eframe::App> + 'static,
) {
    run_with(title, |viewport| viewport, app_creator);
}

/// Like [`run`], with a hook to adjust the window before it opens: its icon,
/// its app id (which Wayland desktops use to find the icon), its size.
///
/// ```no_run
/// # use atomdance_app::run_with;
/// # fn creator(_: &eframe::CreationContext) -> Box<dyn eframe::App> { unimplemented!() }
/// run_with("demo", |viewport| viewport.with_app_id("demo").with_inner_size([1280.0, 800.0]), creator);
/// ```
pub fn run_with(
    title: &str,
    viewport: impl FnOnce(egui::ViewportBuilder) -> egui::ViewportBuilder,
    app_creator: impl FnOnce(&eframe::CreationContext) -> Box<dyn eframe::App> + 'static,
) {
    env_logger::init();

    // Enable the adapter-specific format feature (when available) so the scene
    // renderer can use MSAA levels beyond the guaranteed {1, 4}. Mirrors
    // egui_wgpu's default device_descriptor, adding only the feature.
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.device_descriptor = std::sync::Arc::new(|adapter: &wgpu::Adapter| {
            let base_limits = if adapter.get_info().backend == wgpu::Backend::Gl {
                wgpu::Limits::downlevel_webgl2_defaults()
            } else {
                wgpu::Limits::default()
            };
            wgpu::DeviceDescriptor {
                label: Some("atomdance wgpu device"),
                required_features: adapter.features()
                    & wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES,
                required_limits: wgpu::Limits { max_texture_dimension_2d: 8192, ..base_limits },
                ..Default::default()
            }
        });
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        // The scene is anti-aliased off-screen and composited, so egui itself
        // needs no (startup-fixed) multisampling.
        viewport: viewport(
            egui::ViewportBuilder::default()
                .with_inner_size([1024.0, 768.0])
                .with_min_inner_size([480.0, 360.0]),
        ),
        ..Default::default()
    };

    eframe::run_native(title, options, Box::new(|cc| Ok(app_creator(cc))))
        .expect("eframe::run_native failed");
}

// Paint callback

struct ScenePaintCallback {
    data: Arc<RenderData>,
    clear: wgpu::Color,
}

impl egui_wgpu::CallbackTrait for ScenePaintCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let renderer: &mut SceneRenderer = resources
            .get_mut()
            .expect("SceneRenderer missing from egui callback resources — call init_scene_renderer(cc) first");
        // Apply a runtime AA change (rebuilds pipelines only when it differs).
        renderer.rebuild_with_sample_count(device, live_msaa());
        // Render the scene into an off-screen (anti-aliased) texture now; paint()
        // composites it into egui's pass.
        renderer.render_to_internal(device, queue, &self.data, self.clear);
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let vp = info.viewport_in_pixels();
        render_pass.set_viewport(
            vp.left_px as f32,
            vp.top_px as f32,
            vp.width_px as f32,
            vp.height_px as f32,
            0.0,
            1.0,
        );

        let renderer: &SceneRenderer = resources
            .get()
            .expect("SceneRenderer missing from egui callback resources — call init_scene_renderer(cc) first");
        renderer.blit(render_pass);
    }
}
