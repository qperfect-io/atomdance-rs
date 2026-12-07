// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Off-screen rendering (RGBA buffers, ffmpeg video pipe, SVG export).

use std::ffi::CStr;
use std::os::raw::c_char;
use std::sync::{Mutex, OnceLock};

use atomdance_render::{RenderData, SceneRenderer, SvgOptions, OFFSCREEN_FORMAT};
use atomdance_scene::*;

use crate::common::{bytes_out, scene_lock, string_out, SceneHandle};
use crate::error::{set_last_error, try_lock_scene, AtomDanceStatus};

// Off-screen rendering

/// Cached headless GPU for [`atomdance_scene_render_to_buffer`].
struct OffscreenGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Mutex<SceneRenderer>,
    /// MSAA counts this GPU supports for the offscreen format (bitmask).
    msaa_mask: u32,
}

static OFFSCREEN_GPU: OnceLock<OffscreenGpu> = OnceLock::new();

/// Lazily initialise the cached off-screen GPU. Returns `None` and sets
/// [`AtomDanceStatus::GpuFailure`] on the thread-local error channel if
/// the host has no compatible adapter. A failed init leaves the OnceLock
/// unset so a later call can retry (e.g. after an external GPU is plugged
/// in) without restarting the process.
fn offscreen_gpu() -> Option<&'static OffscreenGpu> {
    if let Some(g) = OFFSCREEN_GPU.get() {
        return Some(g);
    }
    match atomdance_render::try_create_headless_device_caps() {
        Ok((device, queue, msaa_mask)) => {
            let renderer = SceneRenderer::with_caps(&device, OFFSCREEN_FORMAT, 1, msaa_mask);
            let gpu = OffscreenGpu {
                device,
                queue,
                renderer: Mutex::new(renderer),
                msaa_mask,
            };
            // Lose the race benignly: if another thread initialised first,
            // drop ours and return the winner.
            let _ = OFFSCREEN_GPU.set(gpu);
            OFFSCREEN_GPU.get()
        }
        Err(e) => {
            set_last_error(
                AtomDanceStatus::GpuFailure,
                format!("offscreen GPU init failed: {e}"),
            );
            None
        }
    }
}

/// Set the MSAA sample count for offscreen rendering (`1` = off; typical
/// values 2/4/8). Anti-aliases the polygon/line geometry in
/// [`atomdance_scene_render_to_buffer`] and SVG-free raster snapshots.
/// Recreates the cached renderer, so it takes effect on the next render.
/// Returns `false` if no GPU is available or the renderer is poisoned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_render_set_msaa(samples: u32) -> bool {
    let Some(gpu) = offscreen_gpu() else { return false };
    match gpu.renderer.lock() {
        Ok(mut r) => {
            *r = SceneRenderer::with_caps(&gpu.device, OFFSCREEN_FORMAT, samples.max(1), gpu.msaa_mask);
            true
        }
        Err(_) => {
            set_last_error(AtomDanceStatus::Locked, "offscreen renderer mutex poisoned");
            false
        }
    }
}

/// The current offscreen MSAA sample count (`1` = off).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_render_msaa() -> u32 {
    offscreen_gpu()
        .and_then(|gpu| gpu.renderer.lock().ok().map(|r| r.sample_count()))
        .unwrap_or(1)
}

/// Bitmask of MSAA sample counts this GPU supports for offscreen rendering:
/// distinct power-of-two bits, so `mask & n != 0` tests count `n` (always
/// includes `1` and `4`). Lets wrappers offer only usable levels. `0` if no GPU.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_render_msaa_mask() -> u32 {
    offscreen_gpu().map(|gpu| gpu.msaa_mask).unwrap_or(0)
}

/// Render the current scene to an RGBA pixel buffer.
///
/// `out_rgba` must point to a caller-allocated buffer of at least
/// `width * height * 4` bytes. A negative `clear_a` clears to the scene's own
/// background colour.  On success `*out_len` is set to the number
/// of bytes written and the function returns 1.  Returns 0 on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_render_to_buffer(
    handle: SceneHandle,
    width: u32,
    height: u32,
    clear_r: f64,
    clear_g: f64,
    clear_b: f64,
    clear_a: f64,
    out_rgba: *mut u8,
    out_len: *mut u32,
) -> u32 { unsafe {
    if out_rgba.is_null() || width == 0 || height == 0 {
        set_last_error(
            AtomDanceStatus::InvalidArg,
            "render_to_buffer: null out_rgba or zero dimensions",
        );
        return 0;
    }

    let Some(rgba) = render_rgba(handle, width, height, [clear_r, clear_g, clear_b, clear_a]) else {
        return 0;
    };

    let copy_len = rgba.len().min((width * height * 4) as usize);
    std::ptr::copy_nonoverlapping(rgba.as_ptr(), out_rgba, copy_len);
    if !out_len.is_null() {
        *out_len = copy_len as u32;
    }
    1
}}

/// Render the current scene to a PNG image of `width`×`height` pixels.
///
/// Renders as [`atomdance_scene_render_to_buffer`] does, then encodes the
/// pixels as a PNG file in memory. On success writes the buffer pointer to
/// `*out_data`, its length to `*out_len`, and returns 1; free it with
/// [`crate::common::atomdance_bytes_free`]. Returns 0 on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_render_png(
    handle: SceneHandle,
    width: u32,
    height: u32,
    clear_r: f64,
    clear_g: f64,
    clear_b: f64,
    clear_a: f64,
    out_data: *mut *mut u8,
    out_len: *mut usize,
) -> u32 {
    if width == 0 || height == 0 {
        set_last_error(AtomDanceStatus::InvalidArg, "render_png: zero dimensions");
        return 0;
    }
    let Some(rgba) = (unsafe { render_rgba(handle, width, height, [clear_r, clear_g, clear_b, clear_a]) }) else {
        return 0;
    };
    let make = || atomdance_render::encode_png(&rgba, width, height);
    unsafe { bytes_out(make, out_data, out_len, "atomdance_scene_render_png") }
}

/// Render the scene off-screen to RGBA bytes, or record the error and return
/// `None`.
unsafe fn render_rgba(handle: SceneHandle, width: u32, height: u32, clear: [f64; 4]) -> Option<Vec<u8>> {
    let (data, draw_mode, clear) = {
        let scene = unsafe { try_lock_scene(handle) }?;
        (
            RenderData::extract(&scene, width as f32, height as f32),
            scene.draw_mode().clone(),
            clear_color(&scene, clear[0], clear[1], clear[2], clear[3]),
        )
    };
    let gpu = offscreen_gpu()?;
    // A size past the texture limit would make wgpu panic, which aborts the
    // host process; a negative size from a wrapper wraps around to one.
    let max = gpu.device.limits().max_texture_dimension_2d;
    if width > max || height > max {
        set_last_error(
            AtomDanceStatus::InvalidArg,
            format!("{width}×{height} exceeds the GPU's {max}-pixel texture limit"),
        );
        return None;
    }
    let mut renderer = match gpu.renderer.lock() {
        Ok(g) => g,
        Err(_) => {
            set_last_error(AtomDanceStatus::Locked, "offscreen renderer mutex poisoned");
            return None;
        }
    };
    Some(renderer.render_to_rgba(&gpu.device, &gpu.queue, &data, &draw_mode, width, height, clear))
}

// The clear colour for an off-screen render; a negative alpha asks for the
// scene's background, as the live viewer uses.
fn clear_color(scene: &Scene, r: f64, g: f64, b: f64, a: f64) -> wgpu::Color {
    if a < 0.0 {
        let bg = scene.background();
        atomdance_render::clear_color(*bg)
    } else {
        wgpu::Color { r, g, b, a }
    }
}

// Video export

/// Render the active timeline to a video file via ffmpeg.
///
/// The whole render → encode loop runs in Rust, as
/// [`atomdance_render::export_video`]: playback advances from `t = 0`, so
/// trajectory trails draw as in the viewer, and frames use the scene's draw
/// mode with 4× MSAA. The video is made from a copy of the scene, so its
/// cursor, queued events and trails are untouched. A missing GPU sets
/// `GpuFailure`, an ffmpeg or file error `IoFailure`.
///
/// `path` is a null-terminated C string with the output file path.
/// `duration` overrides the timeline duration; pass 0 to use the
/// timeline's own duration. A negative `clear_a` clears to the scene's own
/// background colour. Returns 1 on success, 0 on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_export_video(
    handle: SceneHandle,
    path: *const c_char,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    speed: f64,
    clear_r: f64,
    clear_g: f64,
    clear_b: f64,
    clear_a: f64,
) -> u32 { unsafe {
    // A zero speed would ask for ~4e9 frames; an infinite one for none.
    if handle.is_null() || path.is_null() || width == 0 || height == 0 || fps == 0 || !speed.is_finite() || speed <= 0.0 {
        set_last_error(
            AtomDanceStatus::InvalidArg,
            "export_video: null handle/path, zero dimensions/fps, or speed not positive and finite",
        );
        return 0;
    }

    let path_str = match CStr::from_ptr(path).to_str() {
        Ok(s) => s.to_owned(),
        Err(_) => {
            set_last_error(AtomDanceStatus::InvalidArg, "export_video: path is not valid UTF-8");
            return 0;
        }
    };

    // Export a copy: the caller's scene keeps its cursor, queued events and
    // trails, and a viewer on it isn't blocked while the video encodes. The
    // draw mode can be set apart from the theme, so it is copied by hand.
    let mut scene = {
        let scene = scene_lock!(handle);
        let mut copy = Scene::from_document(scene.to_document());
        copy.set_draw_mode(scene.draw_mode().clone());
        copy.set_record_trajectories(scene.record_trajectories());
        copy
    };
    let total = if duration > 0.0 { duration } else { scene.timeline_duration() as f64 };
    if !total.is_finite() || total <= 0.0 {
        set_last_error(AtomDanceStatus::InvalidArg, "export_video: duration must be positive and finite, or the timeline empty");
        return 0;
    }
    let background = (clear_a >= 0.0).then(|| Color::rgba(clear_r as f32, clear_g as f32, clear_b as f32, clear_a as f32));
    let path = std::path::Path::new(&path_str);
    match atomdance_render::export_video_on(&mut scene, path, width, height, fps, total as f32, speed as f32, background, |_, _| {}) {
        Ok(()) => 1,
        Err(e) => {
            // The exporter's errors are ffmpeg or file I/O, apart from a missing GPU.
            let status = if e.starts_with(atomdance_render::NO_GPU) { AtomDanceStatus::GpuFailure } else { AtomDanceStatus::IoFailure };
            set_last_error(status, format!("export_video: {e}"));
            0
        }
    }
}}

// SVG export

/// Export the scene as an SVG string.
///
/// Returns a heap-allocated null-terminated string.  The caller must free
/// it with [`crate::common::atomdance_string_free`].
/// A negative `bg_a` uses the scene's own background colour.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_export_svg(
    handle: SceneHandle,
    width: f32,
    height: f32,
    bg_r: f32,
    bg_g: f32,
    bg_b: f32,
    bg_a: f32,
) -> *mut c_char {
    let scene = scene_lock!(handle);
    let opts = SvgOptions {
        width,
        height,
        background: if bg_a < 0.0 { *scene.background() } else { Color::rgba(bg_r, bg_g, bg_b, bg_a) },
    };
    string_out(Ok::<_, std::convert::Infallible>(atomdance_render::export_svg(&scene, &opts)), "export_svg")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::atomdance_last_status;
    use crate::scene::{atomdance_scene_destroy, atomdance_scene_new};

    #[test]
    fn render_png_matches_the_rgba_buffer() {
        if atomdance_render::try_create_headless_device_caps().is_err() {
            eprintln!("no GPU, skipping PNG render test");
            return;
        }
        let h = atomdance_scene_new();
        unsafe {
            (*h).scene.lock().unwrap().add_atom(Atom::new(glam::Vec3::ZERO));
            let (w, ht) = (32, 16);
            let mut rgba = vec![0u8; (w * ht * 4) as usize];
            let mut rgba_len = 0;
            assert_eq!(atomdance_scene_render_to_buffer(h, w, ht, 0.1, 0.2, 0.3, 1.0, rgba.as_mut_ptr(), &mut rgba_len), 1);

            let (mut data, mut len) = (std::ptr::null_mut(), 0);
            assert_eq!(atomdance_scene_render_png(h, w, ht, 0.1, 0.2, 0.3, 1.0, &mut data, &mut len), 1);
            let png = std::slice::from_raw_parts(data, len).to_vec();
            crate::common::atomdance_bytes_free(data, len);

            let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
            let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut decoded).unwrap();
            assert_eq!((info.width, info.height, info.color_type), (w, ht, png::ColorType::Rgba));
            assert_eq!(decoded, rgba);

            crate::error::atomdance_last_error_clear();
            assert_eq!(atomdance_scene_render_png(h, 0, ht, 0.0, 0.0, 0.0, 1.0, &mut data, &mut len), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            // A negative size from a wrapper arrives as a huge u32.
            for (w, ht) in [(u32::MAX, 16), (16, -1i32 as u32)] {
                crate::error::atomdance_last_error_clear();
                assert_eq!(atomdance_scene_render_png(h, w, ht, 0.0, 0.0, 0.0, 1.0, &mut data, &mut len), 0);
                assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
                assert_eq!(atomdance_scene_render_to_buffer(h, w, ht, 0.0, 0.0, 0.0, 1.0, rgba.as_mut_ptr(), &mut rgba_len), 0);
                assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            }
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn export_video_rejects_bad_speed_and_empty_timeline() {
        let h = atomdance_scene_new();
        let path = c"/nonexistent/out.mp4";
        unsafe {
            for speed in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                crate::error::atomdance_last_error_clear();
                let ok = atomdance_scene_export_video(h, path.as_ptr(), 64, 64, 30, 1.0, speed, 0.0, 0.0, 0.0, -1.0);
                assert_eq!(ok, 0, "speed {speed} must be rejected");
                assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            }
            crate::error::atomdance_last_error_clear();
            // No timeline and no explicit duration: nothing to render.
            let ok = atomdance_scene_export_video(h, path.as_ptr(), 64, 64, 30, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0);
            assert_eq!(ok, 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            // An infinite duration would ask for u32::MAX frames.
            crate::error::atomdance_last_error_clear();
            let ok = atomdance_scene_export_video(h, path.as_ptr(), 64, 64, 30, f64::INFINITY, 1.0, 0.0, 0.0, 0.0, -1.0);
            assert_eq!(ok, 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn export_video_leaves_the_scene_as_it_was() {
        let no_ffmpeg = std::process::Command::new("ffmpeg").arg("-version").output().is_err();
        if no_ffmpeg || atomdance_render::try_create_headless_device_caps().is_err() {
            eprintln!("no ffmpeg or GPU, skipping video export test");
            return;
        }
        let h = atomdance_scene_new();
        {
            let mut scene = unsafe { (*h).scene.lock().unwrap() };
            let a = scene.add_atom(Atom::new(glam::Vec3::ZERO));
            scene.move_atom_in(a, glam::Vec3::new(1.0, 0.0, 0.0), 0.5);
            scene.set_record_trajectories(true);
            let mut seq = Sequence::new(1.0);
            seq.marker("end");
            scene.append(&seq).unwrap();
            scene.seek(0.25);
        }
        let path = std::env::temp_dir().join(format!("atomdance-ffi-export-{}.mp4", std::process::id()));
        let cpath = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        let ok = unsafe { atomdance_scene_export_video(h, cpath.as_ptr(), 64, 64, 10, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0) };
        assert_eq!(ok, 1);
        // The video is made from a copy: the scene's cursor, events and trails
        // are as they were.
        let mut scene = unsafe { (*h).scene.lock().unwrap() };
        assert_eq!(scene.cursor(), 0.25);
        assert!(scene.drain_timeline_events().is_empty());
        assert!(scene.trajectories().is_empty());
        drop(scene);
        let _ = std::fs::remove_file(&path);
        unsafe { atomdance_scene_destroy(h) };
    }

    #[test]
    fn export_svg_reports_an_interior_nul() {
        let h = atomdance_scene_new();
        unsafe {
            (*h).scene.lock().unwrap().add_shape(Shape {
                kind: ShapeKind::Text {
                    position: glam::Vec3::ZERO,
                    text: "a\0b".into(),
                    anchor: Anchor::Center,
                    rotation: 0.0,
                    scale: 1.0,
                    font: None,
                    weight: DEFAULT_FONT_WEIGHT,
                },
                style: ShapeStyle::default(),
                visible: true,
            });
            let svg = atomdance_scene_export_svg(h, 64.0, 64.0, 0.0, 0.0, 0.0, -1.0);
            assert!(svg.is_null());
            assert_eq!(atomdance_last_status(), AtomDanceStatus::Internal as i32);
            atomdance_scene_destroy(h);
        }
    }
}
