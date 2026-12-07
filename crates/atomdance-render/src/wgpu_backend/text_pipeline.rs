// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! GPU text rendering via glyphon (cosmic-text layout + dynamic glyph atlas).

use atomdance_scene::Anchor;
use glyphon::{
    Attrs, Buffer, Cache, Color as GColor, Family, FontSystem, Metrics, Resolution, Shaping,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Weight,
};
use std::sync::{Mutex, PoisonError};

type FontBytes = std::sync::Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Fonts registered with [`register_font`], in registration order. Every
/// renderer's font system loads the ones it has not seen yet before shaping.
static REGISTERED_FONTS: Mutex<Vec<FontBytes>> = Mutex::new(Vec::new());

/// Make a font (TrueType or OpenType bytes, or a collection) available to
/// every renderer in this process. Text shapes then select it by its family
/// name. Returns `false`, and registers nothing, when the bytes hold no font.
///
/// ```no_run
/// let bytes = std::fs::read("Rajdhani-SemiBold.ttf").unwrap();
/// assert!(atomdance_render::register_font(bytes));
/// // Text shapes with `font: Some("Rajdhani".into())` now use it.
/// ```
pub fn register_font(bytes: Vec<u8>) -> bool {
    let font: FontBytes = std::sync::Arc::new(bytes);
    let faces = glyphon::fontdb::Database::new().load_font_source(glyphon::fontdb::Source::Binary(font.clone()));
    if faces.is_empty() {
        return false;
    }
    REGISTERED_FONTS.lock().unwrap_or_else(PoisonError::into_inner).push(font);
    true
}

/// Load into `fs` the registered fonts past the first `loaded`, and return the
/// new count.
pub(super) fn sync_fonts(fs: &mut FontSystem, loaded: usize) -> usize {
    let fonts = REGISTERED_FONTS.lock().unwrap_or_else(PoisonError::into_inner);
    for font in fonts.iter().skip(loaded) {
        fs.db_mut().load_font_source(glyphon::fontdb::Source::Binary(font.clone()));
    }
    fonts.len()
}
use glyphon::ColorMode;

/// A glyph atlas whose colour handling matches `format`. Text colours are
/// sRGB: an sRGB target needs them decoded to linear first, any other target
/// takes them as they are.
pub(crate) fn text_atlas(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &Cache,
    format: wgpu::TextureFormat,
) -> TextAtlas {
    let mode = if format.is_srgb() { ColorMode::Accurate } else { ColorMode::Web };
    TextAtlas::with_color_mode(device, queue, cache, format, mode)
}

/// Base font size in logical units for text buffers.
/// Actual screen size is controlled by `TextArea.scale`.
pub(super) const BASE_FONT_SIZE: f32 = 32.0;

/// Line height of a label buffer, in the same units as [`BASE_FONT_SIZE`].
pub(super) const LINE_HEIGHT: f32 = BASE_FONT_SIZE * 1.2;

/// Shape `text` into a fresh label buffer and measure it. Returns the buffer
/// and its width and height in unscaled font units; multiply by the draw
/// scale for pixels. An empty label still measures one line tall.
pub(super) fn shape_label(
    font_system: &mut FontSystem,
    text: &str,
    font: Option<&str>,
    weight: u16,
) -> (Buffer, f32, f32) {
    let mut buffer = Buffer::new(font_system, Metrics::new(BASE_FONT_SIZE, LINE_HEIGHT));
    buffer.set_size(Some(f32::MAX), Some(f32::MAX));
    let attrs = label_attrs().family(Family::Name(font.unwrap_or(FONT_FAMILY))).weight(Weight(weight));
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);
    let (max_w, line_count) = buffer
        .layout_runs()
        .fold((0.0_f32, 0_u32), |acc, r| (acc.0.max(r.line_w), acc.1 + 1));
    (buffer, max_w, line_count.max(1) as f32 * LINE_HEIGHT)
}

/// Glyph colour for an RGBA colour with `0..=1` channels.
pub(super) fn glyph_color(c: [f32; 4]) -> GColor {
    let [r, g, b, a] = c.map(|v| (v * 255.0).round() as u8);
    GColor::rgba(r, g, b, a)
}

/// Bundled UI font. Requested for every label (see [`label_attrs`]) so text
/// renders identically across platforms, independent of host fonts. Bundled
/// is Inter (regular, ~590 KB, SIL OFL 1.1 — see `assets/OFL.txt`); its Latin +
/// Greek coverage renders `µ` in length-unit labels.
pub(super) const FONT_FAMILY: &str = "Inter";

/// Text attributes for all labels: the bundled [`FONT_FAMILY`], with the
/// font system's other fonts (system fonts on native) used as glyph fallback.
pub(super) fn label_attrs() -> Attrs<'static> {
    Attrs::new().family(Family::Name(FONT_FAMILY))
}

/// Build the font system with the bundled font loaded.
///
/// Native builds also scan system fonts, which serve as fallback for glyphs
/// Inter lacks (e.g. CJK). WASM has no system fonts to scan — sandbox isolation
/// hides them, and cosmic-text would panic shaping the first label — so the
/// bundled font is the only one available there.
pub(super) fn create_font_system() -> FontSystem {
    static FONT_BYTES: &[u8] = include_bytes!("../../assets/Inter-Regular.otf");

    #[cfg(not(target_arch = "wasm32"))]
    let mut fs = FontSystem::new();
    #[cfg(target_arch = "wasm32")]
    let mut fs = {
        use glyphon::fontdb;
        FontSystem::new_with_locale_and_db("en-US".into(), fontdb::Database::new())
    };

    fs.db_mut().load_font_data(FONT_BYTES.to_vec());
    fs
}

/// Quantize a scale factor to discrete steps to limit atlas churn during zoom.
/// Uses ~64 steps per octave (power-of-two doubling).
fn quantize_scale(scale: f32) -> f32 {
    if scale <= 0.0 {
        return 1.0;
    }
    let steps_per_octave = 64.0_f32;
    let log2 = scale.log2();
    let quantized = (log2 * steps_per_octave).round() / steps_per_octave;
    quantized.exp2()
}

/// Manages text rendering via glyphon.
pub struct GlyphonTextRenderer {
    font_system: FontSystem,
    /// How many [`register_font`] fonts `font_system` has loaded.
    fonts_loaded: usize,
    swash_cache: SwashCache,
    /// Must stay alive — holds shared GPU pipelines/layouts used by atlas + renderer.
    #[allow(dead_code)]
    cache: Cache,
    atlas: TextAtlas,
    viewport: Viewport,
    renderer: TextRenderer,
}

/// A text item positioned in screen-pixel coordinates, ready for glyphon.
pub struct ScreenTextItem {
    pub text: String,
    pub screen_x: f32,
    pub screen_y: f32,
    pub scale: f32,
    pub color: [f32; 4],
    /// Counter-clockwise rotation in radians around `(screen_x, screen_y)` in
    /// screen space. Glyphon itself does not apply this — rotated items are
    /// rendered separately via `rotated_text_pipeline`.
    pub rotation: f32,
    /// Where `(screen_x, screen_y)` sits on the glyph box. Glyphon positions
    /// text by its top-left corner; we translate other anchors to that
    /// origin after measuring the shaped buffer.
    pub anchor: Anchor,
    /// Font family; `None` is the bundled Inter.
    pub font: Option<String>,
    /// CSS-style font weight.
    pub weight: u16,
}

impl GlyphonTextRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let font_system = create_font_system();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let mut atlas = text_atlas(device, queue, &cache, target_format);
        let renderer = TextRenderer::new(
            &mut atlas,
            device,
            wgpu::MultisampleState::default(),
            None,
        );

        Self {
            font_system,
            fonts_loaded: 0,
            swash_cache,
            cache,
            atlas,
            viewport,
            renderer,
        }
    }

    /// Prepare text for rendering. Call once per frame before `render()`.
    ///
    /// `items` are screen-space text items (already projected from world space).
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        viewport_width: u32,
        viewport_height: u32,
        items: &[ScreenTextItem],
    ) {
        self.viewport.update(
            queue,
            Resolution {
                width: viewport_width,
                height: viewport_height,
            },
        );

        if items.is_empty() {
            let _ = self.renderer.prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                std::iter::empty::<TextArea>(),
                &mut self.swash_cache,
            );
            self.atlas.trim();
            return;
        }

        // Build a Buffer for each text item and collect TextAreas. We also
        // measure each shaped buffer so non-top-left anchors can be honored
        // — glyphon positions text by its top-left corner, so other anchors
        // are mapped onto that origin by subtracting a fraction of the
        // measured width/height.
        self.fonts_loaded = sync_fonts(&mut self.font_system, self.fonts_loaded);
        let mut buffers: Vec<Buffer> = Vec::with_capacity(items.len());
        let mut pixel_sizes: Vec<(f32, f32)> = Vec::with_capacity(items.len());
        for item in items {
            let q_scale = quantize_scale(item.scale);
            let (buffer, w, h) = shape_label(&mut self.font_system, &item.text, item.font.as_deref(), item.weight);
            pixel_sizes.push((w * q_scale, h * q_scale));
            buffers.push(buffer);
        }

        let text_areas: Vec<TextArea<'_>> = items
            .iter()
            .zip(buffers.iter())
            .zip(pixel_sizes.iter())
            .map(|((item, buffer), &(pw, ph))| {
                let q_scale = quantize_scale(item.scale);
                let (ax, ay) = anchor_offset(item.anchor, pw, ph);
                TextArea {
                    buffer,
                    left: item.screen_x + ax,
                    top: item.screen_y + ay,
                    scale: q_scale,
                    bounds: TextBounds {
                        left: 0,
                        top: 0,
                        right: viewport_width as i32,
                        bottom: viewport_height as i32,
                    },
                    default_color: glyph_color(item.color),
                    custom_glyphs: &[],
                }
            })
            .collect();

        if let Err(err) = self.renderer.prepare(
            device,
            queue,
            &mut self.font_system,
            &mut self.atlas,
            &self.viewport,
            text_areas,
            &mut self.swash_cache,
        ) {
            // Hit when too many large glyphs demand more atlas pages than we
            // can allocate. Skip the frame's text rather than crashing — the
            // scale clamp in `project_text_items` should keep us out of here.
            log::error!("glyphon prepare failed, skipping text this frame: {err:?}");
        }

        self.atlas.trim();
    }

    /// Issue draw calls into the given render pass.
    pub fn render<'pass>(
        &'pass self,
        render_pass: &mut wgpu::RenderPass<'pass>,
    ) {
        self.renderer
            .render(&self.atlas, &self.viewport, render_pass)
            .expect("glyphon render failed");
    }
}

/// Project world-space text items to screen-pixel coordinates.
///
/// The projection matrix maps world → NDC (-1..1). We convert to screen pixels:
///   screen_x = (ndc_x + 1) / 2 * width
///   screen_y = (1 - ndc_y) / 2 * height   (Y flipped for screen coords)
///
/// The scale is computed from the projection matrix: pixels_per_world_unit = height * m[1][1] / 2.
/// Then effective_scale = text_item.scale * pixels_per_world_unit / BASE_FONT_SIZE.
///
/// Items whose conservative pixel bbox lies entirely outside the viewport are
/// dropped — they would still cost an atlas allocation, and at extreme zoom
/// most labels fall in this case.
///
/// `max_texture_dim` is the GPU's `max_texture_dimension_2d`. Two zoom-related
/// safeguards live here, both anchored to that limit:
///   * Items whose required rasterization scale would exceed `scale_cap` are
///     dropped — beyond that point, a single glyph would no longer fit in the
///     atlas, and rendering at a clamped scale decouples on-screen size from
///     world coords (text would appear to drift as zoom changes).
///   * In a fade window just below the cap, alpha is smoothly attenuated so
///     labels disappear gracefully instead of popping out at the threshold.
pub fn project_text_items(
    items: &[super::TextItem],
    projection: &glam::Mat4,
    viewport_width: f32,
    viewport_height: f32,
    max_texture_dim: u32,
) -> Vec<ScreenTextItem> {
    let m = projection.to_cols_array_2d();
    // pixels per world unit along Y axis (from orthographic projection m[1][1] = 2/zoom)
    let ppwu = viewport_height * m[1][1].abs() / 2.0;
    place_text_items(items.iter(), viewport_width, viewport_height, max_texture_dim, |_, item| {
        let ndc = *projection * glam::Vec4::new(item.x, item.y, 0.0, 1.0);
        let screen_x = (ndc.x / ndc.w + 1.0) / 2.0 * viewport_width;
        let screen_y = (1.0 - ndc.y / ndc.w) / 2.0 * viewport_height;
        Some((screen_x, screen_y, ppwu))
    })
}

/// [`project_text_items`] with the projection left to `place`, which maps
/// each item (and its index) to its screen position and pixels per world unit
/// there, or `None` to drop it. The 3D renderer uses it with a perspective
/// projection, where the scale changes with depth.
pub(crate) fn place_text_items<'a>(
    items: impl Iterator<Item = &'a super::TextItem>,
    viewport_width: f32,
    viewport_height: f32,
    max_texture_dim: u32,
    place: impl Fn(usize, &super::TextItem) -> Option<(f32, f32, f32)>,
) -> Vec<ScreenTextItem> {
    // Half the device texture limit leaves headroom for atlas packing of
    // multiple labels and for the rotated-text scratch which stacks items.
    let scale_cap = (max_texture_dim.max(1) as f32 * 0.5) / LINE_HEIGHT;
    // Begin fading at 70% of cap; gives a perceptible-but-quick smooth fade.
    let fade_start = scale_cap * 0.7;

    items
        .enumerate()
        .filter(|(_, item)| !item.text.is_empty())
        .filter_map(|(i, item)| {
            let (screen_x, screen_y, ppwu) = place(i, item)?;
            if !(screen_x.is_finite() && screen_y.is_finite()) {
                return None;
            }
            let scale = item.scale * ppwu / BASE_FONT_SIZE;
            // Past the cap, the label can't be rasterized at world scale and
            // a clamped render would appear to drift relative to the scene.
            // Drop it.
            if scale >= scale_cap {
                return None;
            }
            // Smoothstep alpha multiplier across [fade_start, scale_cap].
            let alpha_mul = if scale <= fade_start {
                1.0
            } else {
                let t = (scale - fade_start) / (scale_cap - fade_start);
                1.0 - t * t * (3.0 - 2.0 * t)
            };
            let mut color = item.color;
            color[3] *= alpha_mul;
            if color[3] <= 1e-3 {
                return None;
            }

            // Conservative pixel bbox: assume each character is one em wide.
            // Real fonts are narrower, so we over-estimate the on-screen
            // extent — fine, we only need the cull to be sound, not tight.
            let chars = item.text.chars().count() as f32;
            let w = chars * BASE_FONT_SIZE * scale;
            let h = LINE_HEIGHT * scale;
            let (ax, ay) = anchor_offset(item.anchor, w, h);
            // Rotate the rectangle's four corners around the anchor and take
            // the AABB of the result.
            let (sin_r, cos_r) = item.rotation.sin_cos();
            let corners = [(ax, ay), (ax + w, ay), (ax + w, ay + h), (ax, ay + h)];
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for (lx, ly) in corners {
                let rx = lx * cos_r - ly * sin_r;
                let ry = lx * sin_r + ly * cos_r;
                min_x = min_x.min(rx);
                max_x = max_x.max(rx);
                min_y = min_y.min(ry);
                max_y = max_y.max(ry);
            }
            if screen_x + max_x < 0.0
                || screen_x + min_x > viewport_width
                || screen_y + max_y < 0.0
                || screen_y + min_y > viewport_height
            {
                return None;
            }

            Some(ScreenTextItem {
                text: item.text.clone(),
                screen_x,
                screen_y,
                scale,
                color,
                rotation: item.rotation,
                anchor: item.anchor,
                font: item.font.clone(),
                weight: item.weight,
            })
        })
        .collect()
}

/// Pixel offset to add to the target `(screen_x, screen_y)` so that the anchor
/// lands where the scene asked. Glyphon's native anchor is the top-left of the
/// shaped buffer, so `TopLeft` needs no offset, `Center` shifts by `(-w/2, -h/2)`,
/// and so on.
fn anchor_offset(anchor: Anchor, pixel_w: f32, pixel_h: f32) -> (f32, f32) {
    match anchor {
        Anchor::TopLeft => (0.0, 0.0),
        Anchor::TopRight => (-pixel_w, 0.0),
        Anchor::BottomLeft => (0.0, -pixel_h),
        Anchor::BottomRight => (-pixel_w, -pixel_h),
        Anchor::Center => (-pixel_w * 0.5, -pixel_h * 0.5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::TextItem;

    // Guards the contract between the bundled font's family name and the name
    // requested in `label_attrs` — a mismatch would silently fall back to a
    // system font (or tofu on WASM).
    #[test]
    fn bundled_font_matches_requested_family() {
        use glyphon::fontdb;
        let fs = create_font_system();
        let matched = fs.db().query(&fontdb::Query {
            families: &[fontdb::Family::Name(FONT_FAMILY)],
            ..Default::default()
        });
        assert!(matched.is_some(), "bundled font not matchable as {FONT_FAMILY:?}");
    }

    #[test]
    fn registered_font_is_loaded_and_unknown_family_still_renders() {
        let mut fs = create_font_system();
        let before = fs.db().len();
        assert!(!register_font(b"not a font".to_vec()));
        assert!(register_font(include_bytes!("../../assets/Inter-Regular.otf").to_vec()));
        let loaded = sync_fonts(&mut fs, 0);
        assert!(loaded >= 1 && fs.db().len() > before);
        // Already-loaded fonts are not loaded twice.
        assert_eq!(sync_fonts(&mut fs, loaded), loaded);
        let (_, w, _) = shape_label(&mut fs, "zone", Some("No Such Family"), 700);
        assert!(w > 0.0);
    }

    fn ortho_projection(zoom: f32, vw: f32, vh: f32) -> glam::Mat4 {
        let aspect = vw / vh;
        let half_h = zoom * 0.5;
        let half_w = half_h * aspect;
        glam::camera::rh::proj::directx::orthographic(-half_w, half_w, -half_h, half_h, -100.0, 100.0)
    }

    fn item(text: &str, x: f32, y: f32) -> TextItem {
        TextItem {
            text: text.into(),
            x,
            y,
            color: [1.0; 4],
            scale: 1.0,
            rotation: 0.0,
            anchor: Anchor::Center,
            font: None,
            weight: 400,
        }
    }

    #[test]
    fn extreme_zoom_drops_labels_past_cap() {
        // At zoom = 0.001 with vh=800, ppwu = 400000 → effective_scale = 12500
        // for an item.scale=1.0 label. That's far past the cap (~107 for
        // max_dim=8192), so the projector should drop the item rather than
        // clamp-and-drift.
        let proj = ortho_projection(0.001, 800.0, 800.0);
        let items = [item("99", 0.0, 0.0)];
        let out = project_text_items(&items, &proj, 800.0, 800.0, 8192);
        assert!(out.is_empty(), "expected past-cap label to be skipped");
    }

    #[test]
    fn fade_window_attenuates_alpha_smoothly() {
        // Pick a zoom that lands inside the fade window: scale_cap ≈ 106.7,
        // fade_start = 0.7 * cap ≈ 74.7. We want effective_scale ≈ 90.
        // ppwu = vh / zoom (since item.scale=1, BASE_FONT_SIZE=32):
        //   effective = ppwu / 32 → ppwu = 32 * 90 = 2880 → zoom = 800/2880 ≈ 0.2778.
        let proj = ortho_projection(800.0 / 2880.0, 800.0, 800.0);
        let items = [item("hi", 0.0, 0.0)];
        let out = project_text_items(&items, &proj, 800.0, 800.0, 8192);
        assert_eq!(out.len(), 1);
        let alpha = out[0].color[3];
        assert!(alpha > 0.0 && alpha < 1.0, "expected fade alpha, got {alpha}");
    }

    #[test]
    fn moderate_zoom_keeps_full_alpha() {
        let proj = ortho_projection(10.0, 800.0, 800.0);
        let items = [item("hi", 0.0, 0.0)];
        let out = project_text_items(&items, &proj, 800.0, 800.0, 8192);
        assert_eq!(out.len(), 1);
        assert!((out[0].color[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn off_screen_label_is_culled() {
        // Label far outside the viewport — its bbox should not intersect.
        let proj = ortho_projection(10.0, 800.0, 800.0);
        // World x = 1000 → screen_x ≈ 80000, far past viewport_w = 800.
        let items = [item("hi", 1000.0, 0.0)];
        let out = project_text_items(&items, &proj, 800.0, 800.0, 8192);
        assert!(out.is_empty(), "expected off-screen label to be culled");
    }
}
