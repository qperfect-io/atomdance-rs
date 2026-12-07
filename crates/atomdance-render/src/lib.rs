// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! GPU rendering backend for atomdance scenes.
//!
//! This crate takes a [`Scene`](atomdance_scene::Scene) and draws it using
//! **wgpu** (Vulkan / Metal / DX12 / WebGPU).  It is decoupled from any
//! windowing system — you can render to a window surface, an off-screen
//! texture, or an RGBA pixel buffer.
//!
//! # Usage tiers
//!
//! | Tier | Use case | Entry point |
//! |------|----------|-------------|
//! | **Texture view** | Embed in any wgpu app | [`SceneRenderer::render_frame`] |
//! | **RGBA buffer** | Video export, thumbnails | [`SceneRenderer::render_to_rgba`] |
//! | **Raw draw calls** | Custom render passes | [`SceneRenderer::paint`] |
//! | **SVG** | Vector figures, no GPU | [`export_svg`] |
//! | **PNG / video** | One-call file export (`native` feature) | `render_png`, `encode_png`, `export_video` |
//!
//! The crate reads an `atomdance-scene` [`Scene`](atomdance_scene::Scene) and
//! does not change it, except that `export_video` moves the cursor to render
//! each frame and puts it back afterwards. Each frame, [`RenderData::extract`] turns the scene into
//! GPU instances (circles for traps and atoms, quads and triangles for shapes,
//! text items); [`SceneRenderer`] uploads and draws them. In
//! [`DrawMode::Ccd`](atomdance_scene::DrawMode::Ccd) the atoms are replaced by
//! a simulated camera image. The `3d` feature adds the `scene3d` module, which draws
//! entities at their real `z` from any camera.
//!
//! `atomdance-viewer` (a window) and `atomdance-app` (an egui widget) build
//! on this crate; `atomdance-ffi` exposes its off-screen exports.
//!
//! # Example
//!
//! SVG export needs no GPU:
//!
//! ```
//! use atomdance_render::{export_svg, SvgOptions};
//! use atomdance_scene::{Atom, Scene, Trap, TrapKind};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
//! scene.add_atom(Atom::new(Vec3::ZERO));
//! scene.fit_to_content(1.0);
//!
//! let svg = export_svg(&scene, &SvgOptions::default());
//! assert!(svg.starts_with("<svg"));
//! ```
//!
//! A PNG goes through the GPU (any wgpu backend, including a software one):
//!
//! ```no_run
//! # #[cfg(feature = "native")] {
//! use atomdance_scene::{Atom, Scene};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! scene.add_atom(Atom::new(Vec3::ZERO));
//! atomdance_render::render_png(&scene, std::path::Path::new("scene.png"), 800, 600).unwrap();
//! # }
//! ```
//!
//! For a ready-made interactive window, see the `atomdance-viewer` crate.
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg",
    html_favicon_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg"
)]

mod wgpu_backend;
pub mod svg;
#[cfg(feature = "native")]
mod export;
#[cfg(feature = "3d")]
pub mod scene3d;

pub use wgpu_backend::{
    clear_color, pick_surface_format, read_rgba, readback_buffer, scene_labels, CircleInstance, QuadInstance,
    RenderData, SceneRenderer, TextItem,
};
pub use svg::{export_svg, SvgOptions};
pub use wgpu_backend::register_font;
#[cfg(feature = "native")]
pub use export::{encode_png, even_size, export_video, export_video_on, render_png, FfmpegSink, NO_GPU};

/// Make the system's Vulkan drivers discoverable on distributions the loader
/// does not know about.
///
/// The Vulkan loader finds drivers through ICD manifests, which it looks for in
/// a fixed set of directories (`/etc/vulkan/icd.d`, `/usr/share/vulkan/icd.d`
/// and friends). NixOS has none of them: its manifests live under
/// `/run/opengl-driver`, and only the distribution's own patched loader knows
/// to look there. Any other loader — the one shipped in `AtomDance_jll`, for
/// instance — then enumerates zero drivers, and every adapter request fails
/// with "no suitable graphics adapter" on a machine with a perfectly good GPU.
///
/// `VK_ADD_DRIVER_FILES` *extends* the loader's search rather than replacing
/// it, so this never overrides a driver the loader would have found on its own,
/// and an explicit `VK_DRIVER_FILES` or `VK_ICD_FILENAMES` still wins. On every
/// other system the directory does not exist and this does nothing.
///
/// Called before the first `wgpu::Instance`; repeat calls are no-ops.
#[cfg(all(feature = "native", target_os = "linux"))]
pub fn add_platform_vulkan_icds() {
    use std::sync::Once;
    static ONCE: Once = Once::new();

    ONCE.call_once(|| {
        // Anything the user or the loader already has to go on takes precedence.
        for var in ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES"] {
            if std::env::var_os(var).is_some_and(|v| !v.is_empty()) {
                return;
            }
        }

        const ICD_DIR: &str = "/run/opengl-driver/share/vulkan/icd.d";
        let Some(joined) = icd_manifest_list(std::path::Path::new(ICD_DIR)) else {
            return;
        };

        // SAFETY: `set_var` is unsound only if another thread touches the
        // environment concurrently. This runs once, from the first call into
        // GPU initialisation and before any thread this library owns exists.
        // It is also the only lever available: the loader reads its search
        // path from the environment and wgpu exposes no way to pass one.
        unsafe { std::env::set_var("VK_ADD_DRIVER_FILES", &joined) };
    });
}

/// Collect the ICD manifests in `dir` as a `:`-separated list, or `None` when
/// the directory is absent or holds none.
///
/// Sorted, so which driver a machine ends up on does not depend on directory
/// order, which no filesystem guarantees.
#[cfg(all(feature = "native", target_os = "linux"))]
fn icd_manifest_list(dir: &std::path::Path) -> Option<std::ffi::OsString> {
    let mut manifests: Vec<std::ffi::OsString> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(std::path::PathBuf::into_os_string)
        .collect();
    manifests.sort();

    if manifests.is_empty() {
        return None;
    }
    Some(manifests.join(std::ffi::OsStr::new(":")))
}

/// No-op off Linux, where the Vulkan loader is not how the GPU is reached.
#[cfg(all(feature = "native", not(target_os = "linux")))]
pub fn add_platform_vulkan_icds() {}

/// The texture format used for off-screen rendering (RGBA readback).
///
/// Not sRGB: colours are stored as authored and blended in sRGB space, the
/// way SVG viewers and browsers blend, so a PNG matches the SVG export.
pub const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Error returned by [`try_create_headless_device`].
#[cfg(feature = "native")]
#[derive(Debug)]
pub enum HeadlessDeviceError {
    /// `wgpu::Instance::request_adapter` failed to find a suitable GPU adapter.
    RequestAdapter(wgpu::RequestAdapterError),
    /// Adapter found but `request_device` failed (driver bug, OOM, etc.).
    RequestDevice(wgpu::RequestDeviceError),
}

#[cfg(feature = "native")]
impl std::fmt::Display for HeadlessDeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RequestAdapter(e) => write!(f, "no suitable GPU adapter: {e}"),
            Self::RequestDevice(e) => write!(f, "failed to create GPU device: {e}"),
        }
    }
}

#[cfg(feature = "native")]
impl std::error::Error for HeadlessDeviceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RequestAdapter(e) => Some(e),
            Self::RequestDevice(e) => Some(e),
        }
    }
}

/// Fallibly create a wgpu device + queue without any window surface.
///
/// Returns [`HeadlessDeviceError`] when the host has no compatible GPU or
/// the driver refuses the device — callers can surface the error instead
/// of panicking. Only available with the `native` feature.
#[cfg(feature = "native")]
pub fn try_create_headless_device(
) -> Result<(wgpu::Device, wgpu::Queue), HeadlessDeviceError> {
    try_create_headless_device_caps().map(|(d, q, _)| (d, q))
}

/// Like [`try_create_headless_device`] but also enables the adapter-specific
/// format feature (when available) and returns the MSAA-support bitmask for
/// [`OFFSCREEN_FORMAT`] — pass it to [`SceneRenderer::with_caps`] so the renderer
/// clamps requested sample counts to what this GPU actually supports.
#[cfg(feature = "native")]
pub fn try_create_headless_device_caps(
) -> Result<(wgpu::Device, wgpu::Queue, u32), HeadlessDeviceError> {
    add_platform_vulkan_icds();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let (adapter, device, queue) = pollster::block_on(request_gpu(&instance, None))?;
    let mask = usable_msaa_mask(&adapter, &device, OFFSCREEN_FORMAT);
    Ok((device, queue, mask))
}

/// Request a high-performance adapter, one that can present to `surface` when
/// given, and a device on it. The device enables the adapter-specific format
/// features where available, which unlock MSAA levels beyond the
/// WebGPU-guaranteed {1, 4} (see [`usable_msaa_mask`]). Returns an error
/// instead of panicking when there is no suitable GPU. Only available with
/// the `native` feature.
///
/// ```no_run
/// let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
/// match pollster::block_on(atomdance_render::request_gpu(&instance, None)) {
///     Ok((_adapter, _device, _queue)) => { /* render */ }
///     Err(e) => eprintln!("no GPU: {e}"),
/// }
/// ```
#[cfg(feature = "native")]
pub async fn request_gpu(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), HeadlessDeviceError> {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .map_err(HeadlessDeviceError::RequestAdapter)?;
    let features = adapter.features() & wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor { required_features: features, ..Default::default() })
        .await
        .map_err(HeadlessDeviceError::RequestDevice)?;
    Ok((adapter, device, queue))
}

/// Create a wgpu device + queue without any window surface (headless).
///
/// Panics if no adapter is available. Prefer [`try_create_headless_device`]
/// in code that must degrade gracefully on machines without a GPU.
/// Only available with the `native` feature.
#[cfg(feature = "native")]
pub fn create_headless_device() -> (wgpu::Device, wgpu::Queue) {
    try_create_headless_device().expect("create_headless_device failed")
}

/// Bitmask of MSAA sample counts usable for `format` on this device. Counts are
/// distinct power-of-two bits (`1|2|4|8|16`), so `mask & n != 0` tests support.
///
/// Above the WebGPU-guaranteed `{1, 4}`, a count is only usable when the device
/// enabled [`Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`](wgpu::Features);
/// otherwise the mask is just `{1, 4}` regardless of adapter capability.
#[cfg(feature = "native")]
pub fn usable_msaa_mask(
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> u32 {
    if device
        .features()
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    {
        let flags = adapter.get_texture_format_features(format).flags;
        [1u32, 2, 4, 8, 16]
            .into_iter()
            .filter(|&n| n == 1 || flags.sample_count_supported(n))
            .fold(0, |m, n| m | n)
    } else {
        1 | 4
    }
}

pub use wgpu;

#[cfg(all(test, feature = "native", target_os = "linux"))]
mod icd_tests {
    use super::icd_manifest_list;

    #[test]
    fn lists_json_manifests_sorted_and_ignores_the_rest() {
        let dir = std::env::temp_dir().join(format!("atomdance-icd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        for name in ["radeon_icd.json", "intel_icd.json", "notes.txt"] {
            std::fs::write(dir.join(name), b"{}").expect("write manifest");
        }

        let listed = icd_manifest_list(&dir).expect("manifests found");
        let listed = listed.to_string_lossy();
        let parts: Vec<&str> = listed.split(':').collect();

        assert_eq!(parts.len(), 2, "only .json manifests are listed: {listed}");
        assert!(parts[0].ends_with("intel_icd.json"), "sorted: {listed}");
        assert!(parts[1].ends_with("radeon_icd.json"), "sorted: {listed}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn absent_or_empty_directory_yields_nothing() {
        let empty = std::env::temp_dir().join(format!("atomdance-icd-empty-{}", std::process::id()));
        std::fs::create_dir_all(&empty).expect("create temp dir");
        assert!(icd_manifest_list(&empty).is_none(), "empty directory");
        std::fs::remove_dir_all(&empty).ok();

        assert!(
            icd_manifest_list(std::path::Path::new("/nonexistent/vulkan/icd.d")).is_none(),
            "absent directory"
        );
    }
}
