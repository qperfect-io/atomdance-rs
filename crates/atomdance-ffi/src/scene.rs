// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Scene lifecycle and per-entity (trap, atom, shape) operations including
//! theme management and shape constructors.

use std::os::raw::c_char;
use std::sync::{Arc, Mutex};

use atomdance_scene::*;

use crate::common::{
    atom_ref_from_ffi, atom_template, checked, circle_template, cstr_or_empty, fade_from_f32, json_from_c_str,
    json_to_c_string, key, key_to_u64, make_shape_style, opt_cstr, rect_template, scene_lock, shape_ref_from_ffi, str_arg,
    string_out, template_atom, template_shape, template_trap, trap_ref_from_ffi, trap_template,
    xyz_points, SceneHandle,
    SharedScene,
};
use crate::error::{self, set_last_error, AtomDanceStatus};

// Scene lifecycle

#[unsafe(no_mangle)]
pub extern "C" fn atomdance_scene_new() -> SceneHandle {
    let shared = SharedScene {
        scene: Arc::new(Mutex::new(Scene::new())),
    };
    Box::into_raw(Box::new(shared))
}

/// # Safety
/// `handle` must be a pointer returned by [`atomdance_scene_new`] and must not
/// be used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_destroy(handle: SceneHandle) { unsafe {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_clear(handle: SceneHandle) {
    scene_lock!(handle).clear();
}

/// Clear the scene mutex's poison flag so the scene can be locked again.
///
/// A previous FFI call that panicked while holding the scene lock leaves
/// the mutex poisoned; afterwards every call records `AtomDanceStatus::Locked`
/// until this function runs. The scene has no cross-call invariants, so
/// resuming after poison is safe as long as the caller knows a panic
/// happened — typically the wrapper catches a thrown exception, calls
/// this, and retries.
///
/// Returns `true` if the handle was valid (regardless of whether the mutex
/// was actually poisoned), `false` on null handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_clear_poison(handle: SceneHandle) -> bool { unsafe {
    let Some(shared) = handle.as_ref() else {
        set_last_error(AtomDanceStatus::InvalidHandle, "null scene handle");
        return false;
    };
    shared.scene.clear_poison();
    error::clear_last_error();
    true
}}

// Trap operations

/// Add a trap.  `kind`: 0 = Static, 1 = Dynamic.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_trap(
    handle: SceneHandle,
    x: f32,
    y: f32,
    z: f32,
    kind: u32,
) -> u64 {
    let k = TrapKind::from(kind);
    let id = scene_lock!(handle).add_trap(Trap::new(glam::Vec3::new(x, y, z), k));
    key_to_u64(id)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_trap(handle: SceneHandle, id: u64) {
    checked!(scene_lock!(handle).remove_trap(key(id)).is_some(), "remove_trap");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_trap_position(
    handle: SceneHandle,
    id: u64,
    x: f32,
    y: f32,
    z: f32,
) {
    checked!(scene_lock!(handle).set_trap_position(key(id), glam::Vec3::new(x, y, z)), "set_trap_position");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_trap_visible(
    handle: SceneHandle,
    id: u64,
    visible: u32,
) {
    checked!(scene_lock!(handle).set_trap_visible(key(id), visible != 0), "set_trap_visible");
}

/// Set trap style. `shape`: 0=Circle,1=Square,2=Diamond,3=Cross,4=Ring.
/// `glow_core` < 0 means keep current. `stroke_width` < 0 means keep current.
/// `opacity` < 0 means keep current. `label` null means no change, empty string clears.
///
/// Deprecated: the long positional float-tuple ABI is fragile. Build a
/// [`TrapStyle`](crate::style) via `atomdance_trap_style_new` + setters and
/// apply it with `atomdance_scene_apply_trap_style`. Kept until the next ABI
/// cut so existing wrapper `argtypes` keep linking.
#[deprecated(note = "use atomdance_trap_style_new + atomdance_scene_apply_trap_style")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_trap_style(
    handle: SceneHandle,
    id: u64,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    radius: f32,
    glow: f32,
    glow_radius: f32,
    glow_core: f32,
    stroke_width: f32,
    opacity: f32,
    shape: u32,
    label: *const c_char,
) { unsafe {
    let mut scene = scene_lock!(handle);
    if let Some(trap) = scene.trap_mut(key(id)) {
        trap.style.color = Some(Color::rgba(r, g, b, a));
        trap.style.radius = Some(radius);
        trap.style.glow = Some(glow);
        trap.style.glow_radius = Some(glow_radius);
        if glow_core >= 0.0 { trap.style.glow_core = Some(glow_core); }
        if stroke_width >= 0.0 { trap.style.stroke_width = Some(stroke_width); }
        if opacity >= 0.0 { trap.style.opacity = Some(opacity); }
        trap.style.shape = Some(MarkerShape::from(shape));
        if let Some(s) = opt_cstr(label) {
            trap.style.label = (!s.is_empty()).then(|| EntityLabel::new(s));
        }
    }
}}

// Atom operations

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_atom(
    handle: SceneHandle,
    x: f32,
    y: f32,
    z: f32,
) -> u64 {
    let id = scene_lock!(handle).add_atom(Atom::new(glam::Vec3::new(x, y, z)));
    key_to_u64(id)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_atom(handle: SceneHandle, id: u64) {
    checked!(scene_lock!(handle).remove_atom(key(id)).is_some(), "remove_atom");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_atom_position(
    handle: SceneHandle,
    id: u64,
    x: f32,
    y: f32,
    z: f32,
) {
    checked!(scene_lock!(handle).set_atom_position(key(id), glam::Vec3::new(x, y, z)), "set_atom_position");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_atom_color(
    handle: SceneHandle,
    id: u64,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    checked!(scene_lock!(handle).set_atom_color(key(id), Color::rgba(r, g, b, a)), "set_atom_color");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_atom_visible(
    handle: SceneHandle,
    id: u64,
    visible: u32,
) {
    checked!(scene_lock!(handle).set_atom_visible(key(id), visible != 0), "set_atom_visible");
}

/// Set atom style. `shape`: 0=Circle,1=Square,2=Diamond,3=Cross,4=Ring.
/// Border: `border_width` ≤ 0 means no border. `opacity` < 0 means keep current.
/// `label` null means no change, empty string clears.
///
/// Deprecated: the long positional float-tuple ABI is fragile. Build an
/// [`AtomStyle`](crate::style) via `atomdance_atom_style_new` + setters and
/// apply it with `atomdance_scene_apply_atom_style`. Kept until the next ABI
/// cut so existing wrapper `argtypes` keep linking.
#[deprecated(note = "use atomdance_atom_style_new + atomdance_scene_apply_atom_style")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_atom_style(
    handle: SceneHandle,
    id: u64,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    radius: f32,
    glow: f32,
    glow_radius: f32,
    glow_core: f32,
    opacity: f32,
    shape: u32,
    border_r: f32,
    border_g: f32,
    border_b: f32,
    border_a: f32,
    border_width: f32,
    label: *const c_char,
) { unsafe {
    let mut scene = scene_lock!(handle);
    if let Some(atom) = scene.atom_mut(key(id)) {
        atom.style.color = Some(Color::rgba(r, g, b, a));
        atom.style.radius = Some(radius);
        atom.style.glow = Some(glow);
        atom.style.glow_radius = Some(glow_radius);
        atom.style.glow_core = Some(glow_core);
        if opacity >= 0.0 { atom.style.opacity = Some(opacity); }
        atom.style.shape = Some(MarkerShape::from(shape));
        atom.style.border = if border_width > 0.0 {
            Some(Border::new(Color::rgba(border_r, border_g, border_b, border_a), border_width))
        } else {
            None
        };
        if let Some(s) = opt_cstr(label) {
            atom.style.label = (!s.is_empty()).then(|| EntityLabel::new(s));
        }
    }
}}

// Shape operations

/// Add a rectangular shape. Returns the shape id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_rect(
    handle: SceneHandle,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    fill_r: f32,
    fill_g: f32,
    fill_b: f32,
    fill_a: f32,
) -> u64 {
    let style = ShapeStyle::filled(Color::rgba(fill_r, fill_g, fill_b, fill_a))
        .with_layer(Layer::Background);
    let shape = Shape::rect(
        glam::Vec3::new(min_x, min_y, -0.5),
        glam::Vec3::new(max_x, max_y, -0.5),
        style,
    );
    key_to_u64(scene_lock!(handle).add_shape(shape))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_shape(handle: SceneHandle, id: u64) {
    checked!(scene_lock!(handle).remove_shape(key(id)).is_some(), "remove_shape");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_shape_visible(
    handle: SceneHandle,
    id: u64,
    visible: u32,
) {
    checked!(scene_lock!(handle).set_shape_visible(key(id), visible != 0), "set_shape_visible");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_shape_fill(
    handle: SceneHandle,
    id: u64,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    // All-zero rgba clears the fill.
    let fill = if r == 0.0 && g == 0.0 && b == 0.0 && a == 0.0 {
        None
    } else {
        Some(Color::rgba(r, g, b, a))
    };
    checked!(scene_lock!(handle).set_shape_fill(key(id), fill), "set_shape_fill");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_shape_stroke(
    handle: SceneHandle,
    id: u64,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    width: f32,
) {
    let stroke = if width <= 0.0 {
        None
    } else {
        Some(Stroke::new(Color::rgba(r, g, b, a), width))
    };
    checked!(scene_lock!(handle).set_shape_stroke(key(id), stroke), "set_shape_stroke");
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_shape_opacity(
    handle: SceneHandle,
    id: u64,
    opacity: f32,
) {
    checked!(scene_lock!(handle).set_shape_opacity(key(id), opacity), "set_shape_opacity");
}

/// Dash a shape's stroke: `dash` on, `gap` off, in world units. `dash <= 0`
/// makes it solid again. A shape without a stroke is left unchanged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_shape_dash(handle: SceneHandle, id: u64, dash: f32, gap: f32) {
    let mut scene = scene_lock!(handle);
    let found = scene.shape_mut(key(id)).map(|s| {
        if let Some(stroke) = &mut s.style.stroke {
            stroke.dash = (dash > 0.0).then(|| DashPattern::new(dash, gap.max(0.0)));
        }
    });
    checked!(found.is_some(), "set_shape_dash");
}

/// Round a rect shape's corners, in world units (0 = square).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_shape_corner_radius(handle: SceneHandle, id: u64, radius: f32) {
    let mut scene = scene_lock!(handle);
    match scene.shape_mut(key(id)).map(|s| &mut s.kind) {
        Some(ShapeKind::Rect { corner_radius, .. }) => {
            *corner_radius = radius.max(0.0);
            error::clear_last_error();
        }
        Some(_) => set_last_error(AtomDanceStatus::InvalidArg, "set_shape_corner_radius: shape is not a rect"),
        None => set_last_error(AtomDanceStatus::InvalidId, "set_shape_corner_radius: invalid entity id"),
    }
}

/// Set a text shape's font family (null = the bundled Inter) and CSS-style
/// weight (400 regular, 700 bold).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_shape_font(
    handle: SceneHandle,
    id: u64,
    family: *const c_char,
    weight: u32,
) {
    let family = unsafe { opt_cstr(family) };
    let mut scene = scene_lock!(handle);
    match scene.shape_mut(key(id)).map(|s| &mut s.kind) {
        Some(ShapeKind::Text { font, weight: w, .. }) => {
            *font = family;
            *w = weight.clamp(1, 1000) as u16;
            error::clear_last_error();
        }
        Some(_) => set_last_error(AtomDanceStatus::InvalidArg, "set_shape_font: shape is not text"),
        None => set_last_error(AtomDanceStatus::InvalidId, "set_shape_font: invalid entity id"),
    }
}

/// Make a font file (.ttf/.otf) available to every renderer in this process,
/// so text shapes can select it by family name. Returns `false` and sets the
/// last error if the file cannot be read or holds no font.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_register_font_file(path: *const c_char) -> bool {
    if path.is_null() {
        set_last_error(AtomDanceStatus::InvalidArg, "register_font_file: null path");
        return false;
    }
    let path = unsafe { cstr_or_empty(path) };
    match std::fs::read(&path).map(atomdance_render::register_font) {
        Ok(true) => {
            error::clear_last_error();
            true
        }
        Ok(false) => {
            set_last_error(AtomDanceStatus::InvalidArg, format!("register_font_file: {path}: not a font file"));
            false
        }
        Err(e) => {
            set_last_error(AtomDanceStatus::InvalidArg, format!("register_font_file: {path}: {e}"));
            false
        }
    }
}

// Theme

fn theme_from_id(theme_id: u32) -> Theme {
    match theme_id {
        0 => Theme::dark(),
        1 => Theme::light(),
        2 => Theme::tight_dark(),
        3 => Theme::tight_light(),
        // IDs keep their meaning across versions: this is the stable contract
        // for FFI callers. The string-keyed wrapper aliases `"ccd_dark"`/
        // `"ccd_light"` may rebind their visual look between versions, but
        // numeric IDs do not. ID 5 (absorption imaging) is retired and falls
        // back to dark.
        4 => Theme::ccd_fluorescence(),
        6 => Theme::ccd_fluorescence_on_white(),
        7 => Theme::ccd_fluorescence_negative(),
        8 => Theme::high_contrast(),
        9 => Theme::high_contrast_light(),
        10 => Theme::ccd_emccd(),
        11 => Theme::ccd_emccd_on_white(),
        12 => Theme::ccd_emccd_negative(),
        _ => Theme::dark(),
    }
}

/// Apply a preset theme to the scene and clear every entity's per-field
/// style overrides — entities reset to the theme's defaults.
///
/// Theme IDs: 0 = dark, 1 = light, 2 = tight_dark, 3 = tight_light,
///            4 = ccd_fluorescence, 5 = retired (falls back to dark),
///            6 = ccd_fluorescence_inverted, 7 = ccd_fluorescence_negative,
///            8 = high_contrast, 9 = high_contrast_light, 10 = ccd_emccd,
///            11 = ccd_emccd_on_white, 12 = ccd_emccd_negative.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_apply_theme(handle: SceneHandle, theme_id: u32) {
    let theme = theme_from_id(theme_id);
    scene_lock!(handle).apply_theme(theme);
}

/// Swap the scene's active theme without touching per-entity overrides.
///
/// Entity fields left as `None` (theme-driven) pick up the new theme;
/// fields explicitly set via style setters keep their values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_theme(handle: SceneHandle, theme_id: u32) {
    let theme = theme_from_id(theme_id);
    scene_lock!(handle).set_theme(theme);
}

/// The scene's active theme as a JSON object, one key per [`Theme`] field.
/// Edit it and pass it back to [`atomdance_scene_set_theme_json`] or
/// [`atomdance_scene_apply_theme_json`]. Free with
/// [`crate::common::atomdance_string_free`]. Returns null on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_theme_json(handle: SceneHandle) -> *mut c_char {
    json_to_c_string(scene_lock!(handle).theme(), "theme_json")
}

/// Swap the active theme for one given as JSON (the shape of
/// [`atomdance_scene_theme_json`]), keeping per-entity overrides like
/// [`atomdance_scene_set_theme`]. Returns 1 on success, 0 (`InvalidArg`) on a
/// null, non-UTF-8 or malformed document; the theme is then unchanged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_theme_json(handle: SceneHandle, json: *const c_char) -> u32 {
    let Some(theme) = (unsafe { json_from_c_str::<Theme>(json, "set_theme_json") }) else { return 0 };
    scene_lock!(handle).set_theme(theme);
    1
}

/// Like [`atomdance_scene_set_theme_json`], but also clears every entity's
/// per-field style overrides, like [`atomdance_scene_apply_theme`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_apply_theme_json(handle: SceneHandle, json: *const c_char) -> u32 {
    let Some(theme) = (unsafe { json_from_c_str::<Theme>(json, "apply_theme_json") }) else { return 0 };
    scene_lock!(handle).apply_theme(theme);
    1
}

/// Look up a preset with [`Theme::by_name`]; records `InvalidArg` on a null,
/// non-UTF-8 or unknown name.
unsafe fn theme_by_name(name: *const c_char, what: &str) -> Option<Theme> {
    let name = unsafe { str_arg(name, what) }?;
    let theme = Theme::by_name(name);
    if theme.is_none() {
        let valid: Vec<&str> = Theme::PRESETS.iter().map(|p| p.name).collect();
        set_last_error(
            AtomDanceStatus::InvalidArg,
            format!("{what}: unknown theme {name:?}; valid themes: {}", valid.join(", ")),
        );
    }
    theme
}

/// Swap the active theme for a preset given by name, keeping per-entity
/// overrides like [`atomdance_scene_set_theme`]. Accepts every
/// [`Theme::by_name`] name and alias (case-insensitive, `-` or `_`). Returns
/// 1 on success, 0 (`InvalidArg`) on a null or unknown name; the theme is then
/// unchanged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_theme_name(handle: SceneHandle, name: *const c_char) -> u32 {
    let Some(theme) = (unsafe { theme_by_name(name, "set_theme_name") }) else { return 0 };
    scene_lock!(handle).set_theme(theme);
    1
}

/// Like [`atomdance_scene_set_theme_name`], but also clears every entity's
/// per-field style overrides, like [`atomdance_scene_apply_theme`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_apply_theme_name(handle: SceneHandle, name: *const c_char) -> u32 {
    let Some(theme) = (unsafe { theme_by_name(name, "apply_theme_name") }) else { return 0 };
    scene_lock!(handle).apply_theme(theme);
    1
}

/// Set the scene's background (clear) colour. A later theme change replaces it
/// with the theme's background.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_background(handle: SceneHandle, r: f32, g: f32, b: f32, a: f32) {
    scene_lock!(handle).set_background(Color::rgba(r, g, b, a));
}

/// Read the scene's background colour into the non-null out pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_background(
    handle: SceneHandle,
    out_r: *mut f32, out_g: *mut f32, out_b: *mut f32, out_a: *mut f32,
) { unsafe {
    let c = *scene_lock!(handle).background();
    for (out, v) in [(out_r, c.r), (out_g, c.g), (out_b, c.b), (out_a, c.a)] {
        if !out.is_null() { std::ptr::write(out, v); }
    }
}}

/// Advance the theme's zone colour cycle and write the next RGB into the out
/// pointers. Used by wrappers to colour zones created without an explicit hue.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_next_zone_color(
    handle: SceneHandle,
    out_r: *mut f32, out_g: *mut f32, out_b: *mut f32,
) { unsafe {
    let c = scene_lock!(handle).next_zone_color();
    std::ptr::write(out_r, c.r);
    std::ptr::write(out_g, c.g);
    std::ptr::write(out_b, c.b);
}}

// Draw mode (independent of theme).

/// Switch the scene to schematic [`DrawMode::Default`] without changing the theme.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_draw_mode_default(handle: SceneHandle) {
    scene_lock!(handle).set_draw_mode(DrawMode::Default);
}

/// Switch the scene to [`DrawMode::Ccd`] with explicit [`CcdParams`].
///
/// Arguments follow the field order of [`CcdParams`]:
/// - optics: `wavelength`, `numerical_aperture`, `magnification`,
///   `transmission`, `psf_id` (0 = diffraction, 1 = Gaussian) with
///   `psf_sigma` (Gaussian σ, ignored for diffraction), `aberrations`
///   (8 Zernike coefficients, Noll 4–11, in waves RMS; null = none),
///   `focus_z`;
/// - emission: `scattering_rate` (photons/s), `exposure` (s);
/// - sensor: `sensor_id` (0 = CMOS, 1 = EMCCD) with `em_gain` (ignored for
///   CMOS), `pixel_pitch` (µm), `quantum_efficiency`, `read_noise`,
///   `background_level`, `well_depth`;
/// - display: `white_level` (0 = auto), `seed` (0 = animated),
///   `background_id` (0 = black, 1 = white), `foreground_id` 0..=7 → Red,
///   Green, Blue, Yellow, Cyan, Magenta, Black, White, `show_traps` and
///   `invert_colors` (≠ 0 = on).
///
/// The long argument list matches the style ABI (`set_atom_style`,
/// `set_trap_style`); wrappers must change in lockstep with it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_draw_mode_ccd(
    handle: SceneHandle,
    wavelength: f32,
    numerical_aperture: f32,
    magnification: f32,
    transmission: f32,
    psf_id: u32,
    psf_sigma: f32,
    aberrations: *const f32,
    focus_z: f32,
    scattering_rate: f32,
    exposure: f32,
    sensor_id: u32,
    em_gain: f32,
    pixel_pitch: f32,
    quantum_efficiency: f32,
    read_noise: f32,
    background_level: f32,
    well_depth: f32,
    white_level: f32,
    seed: u32,
    background_id: u32,
    foreground_id: u32,
    show_traps: u32,
    invert_colors: u32,
) {
    let psf = match psf_id {
        1 => Psf::Gaussian { sigma: psf_sigma },
        _ => Psf::Diffraction,
    };
    // Wire values: `Sensor` in enums.toml.
    let sensor = match sensor_id {
        1 => Sensor::Emccd { em_gain },
        _ => Sensor::Cmos,
    };
    let mut ab = [0.0f32; 8];
    if !aberrations.is_null() {
        // SAFETY: the caller passes 8 readable floats when non-null.
        ab.copy_from_slice(unsafe { std::slice::from_raw_parts(aberrations, 8) });
    }
    let background = CcdBackground::from(background_id);
    let foreground = CcdForeground::from(foreground_id);
    let params = CcdParams {
        wavelength,
        numerical_aperture,
        magnification,
        transmission,
        psf,
        aberrations: ab,
        focus_z,
        scattering_rate,
        exposure,
        sensor,
        pixel_pitch,
        quantum_efficiency,
        read_noise,
        background_level,
        well_depth,
        white_level,
        seed,
        background,
        foreground,
        show_traps: show_traps != 0,
        invert_colors: invert_colors != 0,
    };
    scene_lock!(handle).set_draw_mode(DrawMode::Ccd(params));
}

// HUD. Colours follow the shape convention: all-zero rgba means "auto"
// (contrast with the background).

fn hud_color(r: f32, g: f32, b: f32, a: f32) -> Option<Color> {
    (r != 0.0 || g != 0.0 || b != 0.0 || a != 0.0).then(|| Color::rgba(r, g, b, a))
}

/// Show (`enabled` ≠ 0) or hide the HUD clock. `corner` is a `HudCorner`,
/// `size` the text height in pixels, `decimals` the digits after the point,
/// `show_total` (≠ 0) appends the total duration. All-zero rgba picks a colour
/// that contrasts with the background.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_hud_clock(
    handle: SceneHandle,
    enabled: u32,
    corner: u32,
    size: f32,
    decimals: u32,
    show_total: u32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    let mut scene = scene_lock!(handle);
    let mut hud = scene.hud().clone();
    hud.clock = (enabled != 0).then(|| HudClock {
        corner: HudCorner::from(corner),
        size,
        decimals,
        show_total: show_total != 0,
        color: hud_color(r, g, b, a),
    });
    scene.set_hud(hud);
}

/// Show (`enabled` ≠ 0) or hide the HUD progress bar, along the top edge when
/// `top` ≠ 0, else the bottom. `thickness` is in pixels. All-zero rgba picks a
/// colour that contrasts with the background.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_hud_progress(
    handle: SceneHandle,
    enabled: u32,
    top: u32,
    thickness: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    let mut scene = scene_lock!(handle);
    let mut hud = scene.hud().clone();
    hud.progress = (enabled != 0).then(|| HudProgress { top: top != 0, thickness, color: hud_color(r, g, b, a) });
    scene.set_hud(hud);
}

/// Show (`enabled` ≠ 0) or hide the HUD minimap. `corner` is a `HudCorner`,
/// `size` the panel's longer side in pixels; rgba colours the camera-view
/// outline (all-zero = contrast with the background). `min_x`..`max_y` is the
/// world rectangle the map shows; an empty one (`max` ≤ `min`) frames the
/// authored figure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_hud_minimap(
    handle: SceneHandle,
    enabled: u32,
    corner: u32,
    size: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
) {
    let (lo, hi) = (glam::Vec2::new(min_x, min_y), glam::Vec2::new(max_x, max_y));
    let region = (hi.x > lo.x && hi.y > lo.y).then_some((lo, hi));
    let mut scene = scene_lock!(handle);
    let mut hud = scene.hud().clone();
    hud.minimap = (enabled != 0).then(|| HudMinimap {
        corner: HudCorner::from(corner),
        size,
        color: hud_color(r, g, b, a),
        region,
    });
    scene.set_hud(hud);
}

/// Show (`enabled` ≠ 0) or hide the HUD Gantt strip, along the top edge when
/// `top` ≠ 0, else the bottom. `height` is in pixels; `window` is the span of
/// scene time shown at once, scrolling with the cursor (≤ 0 fits the whole
/// program). Draws nothing until a chart is set with
/// [`atomdance_scene_set_gantt_json`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_hud_gantt(
    handle: SceneHandle,
    enabled: u32,
    top: u32,
    height: f32,
    window: f32,
) {
    let mut scene = scene_lock!(handle);
    let mut hud = scene.hud().clone();
    hud.gantt = (enabled != 0).then(|| HudGantt { top: top != 0, height, window: (window > 0.0).then_some(window) });
    scene.set_hud(hud);
}

// Move-path previews

/// Choose which entities show a dashed path along the move they are making:
/// atoms (including moves made while carried), tweezers, and AOD spots (each
/// ≠ 0 to show). All three zero turns the preview off. All-zero rgba draws the
/// default line, which contrasts with the background; otherwise the line is
/// drawn in that colour, `width` world units wide, dashed `dash` on / `gap`
/// off (world units; `dash` ≤ 0 draws a solid line).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_path_preview(
    handle: SceneHandle,
    atoms: u32,
    tweezers: u32,
    aods: u32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    width: f32,
    dash: f32,
    gap: f32,
) {
    let stroke = hud_color(r, g, b, a).map(|color| Stroke {
        color,
        width,
        dash: (dash > 0.0).then(|| DashPattern::new(dash, gap)),
    });
    scene_lock!(handle).set_path_preview(PathPreview { atoms: atoms != 0, tweezers: tweezers != 0, aods: aods != 0, stroke });
}

// Gantt chart

/// Replace the scene's Gantt chart with one given as JSON (see
/// [`Gantt::from_json`]); `{"lanes": []}` removes it. Returns 1 on success, 0
/// on a parse error or an operation with `start > end` or a non-finite time,
/// leaving the current chart in place.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_gantt_json(handle: SceneHandle, json: *const c_char) -> u32 {
    let Some(s) = (unsafe { str_arg(json, "set_gantt_json") }) else { return 0 };
    let result = match Gantt::from_json(s) {
        Ok(gantt) => scene_lock!(handle).set_gantt(gantt).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match result {
        Ok(()) => { error::clear_last_error(); 1 }
        Err(e) => { set_last_error(AtomDanceStatus::InvalidArg, format!("set_gantt_json: {e}")); 0 }
    }
}

/// The scene's Gantt chart as JSON. Free with
/// [`crate::common::atomdance_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_gantt_json(handle: SceneHandle) -> *mut c_char {
    string_out(scene_lock!(handle).gantt().to_json(), "gantt_json")
}

/// Read the active [`DrawMode`] kind: returns 0 for `Default`, 1 for `Ccd`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_draw_mode_kind(handle: SceneHandle) -> u32 {
    match scene_lock!(handle).draw_mode() {
        DrawMode::Default => 0,
        DrawMode::Ccd(_) => 1,
    }
}

/// Read the active [`CcdParams`] into out-pointers, in the argument order
/// of [`atomdance_scene_set_draw_mode_ccd`]. Each non-null pointer is
/// filled; `out_aberrations` receives 8 floats. Returns 1 if the scene is in
/// CCD mode, 0 otherwise (outputs untouched).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_ccd_params(
    handle: SceneHandle,
    out_wavelength: *mut f32,
    out_numerical_aperture: *mut f32,
    out_magnification: *mut f32,
    out_transmission: *mut f32,
    out_psf_id: *mut u32,
    out_psf_sigma: *mut f32,
    out_aberrations: *mut f32,
    out_focus_z: *mut f32,
    out_scattering_rate: *mut f32,
    out_exposure: *mut f32,
    out_sensor_id: *mut u32,
    out_em_gain: *mut f32,
    out_pixel_pitch: *mut f32,
    out_quantum_efficiency: *mut f32,
    out_read_noise: *mut f32,
    out_background_level: *mut f32,
    out_well_depth: *mut f32,
    out_white_level: *mut f32,
    out_seed: *mut u32,
    out_background_id: *mut u32,
    out_foreground_id: *mut u32,
    out_show_traps: *mut u32,
    out_invert_colors: *mut u32,
) -> u32 {
    let scene = scene_lock!(handle);
    let DrawMode::Ccd(p) = scene.draw_mode() else {
        return 0;
    };
    let (psf_id, psf_sigma) = match p.psf {
        Psf::Diffraction => (0, p.psf_sigma()),
        Psf::Gaussian { sigma } => (1, sigma),
    };
    let (sensor_id, em_gain) = match p.sensor {
        Sensor::Cmos => (0, 1.0),
        Sensor::Emccd { em_gain } => (1, em_gain),
    };
    let bg_id = p.background as u32;
    let fg_id = p.foreground as u32;
    // SAFETY: each pointer is either null or valid for one write (8 floats
    // for `out_aberrations`), per the documented contract.
    unsafe {
        fn put<T>(ptr: *mut T, v: T) {
            if !ptr.is_null() {
                unsafe { *ptr = v };
            }
        }
        put(out_wavelength, p.wavelength);
        put(out_numerical_aperture, p.numerical_aperture);
        put(out_magnification, p.magnification);
        put(out_transmission, p.transmission);
        put(out_psf_id, psf_id);
        put(out_psf_sigma, psf_sigma);
        if !out_aberrations.is_null() {
            std::slice::from_raw_parts_mut(out_aberrations, 8).copy_from_slice(&p.aberrations);
        }
        put(out_focus_z, p.focus_z);
        put(out_scattering_rate, p.scattering_rate);
        put(out_exposure, p.exposure);
        put(out_sensor_id, sensor_id);
        put(out_em_gain, em_gain);
        put(out_pixel_pitch, p.pixel_pitch);
        put(out_quantum_efficiency, p.quantum_efficiency);
        put(out_read_noise, p.read_noise);
        put(out_background_level, p.background_level);
        put(out_well_depth, p.well_depth);
        put(out_white_level, p.white_level);
        put(out_seed, p.seed);
        put(out_background_id, bg_id);
        put(out_foreground_id, fg_id);
        put(out_show_traps, p.show_traps as u32);
        put(out_invert_colors, p.invert_colors as u32);
    }
    1
}

// Shape constructors

/// Add a rectangle with full style params. Returns shape id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_rect_styled(
    handle: SceneHandle,
    min_x: f32, min_y: f32, max_x: f32, max_y: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32, opacity: f32, layer: u32,
) -> u64 {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width, opacity, layer,
    );
    let shape = Shape::rect(
        glam::Vec3::new(min_x, min_y, -0.5),
        glam::Vec3::new(max_x, max_y, -0.5),
        style,
    );
    key_to_u64(scene_lock!(handle).add_shape(shape))
}

/// Add a circle. Returns shape id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_circle(
    handle: SceneHandle,
    cx: f32, cy: f32, cz: f32, radius: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32, opacity: f32, layer: u32,
) -> u64 {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width, opacity, layer,
    );
    let shape = Shape::circle(glam::Vec3::new(cx, cy, cz), radius, style);
    key_to_u64(scene_lock!(handle).add_shape(shape))
}

/// Add a polyline from flat [x0,y0,z0,x1,y1,z1,...]. Returns shape id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_line(
    handle: SceneHandle,
    points: *const f32, num_points: u32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32, opacity: f32, layer: u32,
) -> u64 { unsafe {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width, opacity, layer,
    );
    let pts = xyz_points(points, num_points);
    let shape = Shape::line(pts, style);
    key_to_u64(scene_lock!(handle).add_shape(shape))
}}

/// Add a text shape. `anchor`: 0=Center,1=TL,2=TR,3=BL,4=BR. `rotation` is in
/// radians counter-clockwise around the text position; 0 = horizontal. `scale`
/// is the text height in world units (≤ 0 uses the default). Returns shape id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_text(
    handle: SceneHandle,
    x: f32, y: f32, z: f32,
    text: *const c_char, anchor: u32, rotation: f32, scale: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32, opacity: f32, layer: u32,
) -> u64 { unsafe {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width, opacity, layer,
    );
    let txt = cstr_or_empty(text);
    let shape = Shape {
        kind: ShapeKind::Text {
            position: glam::Vec3::new(x, y, z),
            text: txt,
            anchor: Anchor::from(anchor),
            rotation,
            scale: if scale > 0.0 { scale } else { atomdance_scene::DEFAULT_TEXT_SCALE },
            font: None,
            weight: atomdance_scene::DEFAULT_FONT_WEIGHT,
        },
        style,
        visible: true,
    };
    key_to_u64(scene_lock!(handle).add_shape(shape))
}}

/// Add a filled polygon shape. `points` is a flat array [x0,y0,z0, x1,y1,z1, ...]. Returns shape id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_polygon(
    handle: SceneHandle,
    points: *const f32, num_points: u32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32, opacity: f32, layer: u32,
) -> u64 { unsafe {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width, opacity, layer,
    );
    let vertices = xyz_points(points, num_points);
    let shape = Shape {
        kind: ShapeKind::Polygon { vertices },
        style,
        visible: true,
    };
    key_to_u64(scene_lock!(handle).add_shape(shape))
}}

/// Add an arrow from (fx,fy,fz) to (tx,ty,tz). Returns shape id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_arrow(
    handle: SceneHandle,
    from_x: f32, from_y: f32, from_z: f32,
    to_x: f32, to_y: f32, to_z: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32, opacity: f32, layer: u32,
) -> u64 {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width, opacity, layer,
    );
    let shape = Shape {
        kind: ShapeKind::Arrow {
            from: glam::Vec3::new(from_x, from_y, from_z),
            to: glam::Vec3::new(to_x, to_y, to_z),
        },
        style,
        visible: true,
    };
    key_to_u64(scene_lock!(handle).add_shape(shape))
}

// Binding (Animate-mode instant ops at the cursor). `bind`/`unbind` name an atom
// explicitly; `pickup`/`release` are smart carrier commands resolved at playback.

/// Bind a scene atom to a carrier at the cursor. `carrier_kind`: 0 = trap/tweezer
/// (`target_id` is a trap), 1 = AOD tone (`target_id` is an AOD, `xi`/`yi` the tone).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_bind_atom(
    handle: SceneHandle, atom_id: u64, carrier_kind: u32, target_id: u64, xi: u32, yi: u32,
) { unsafe {
    let carrier = match carrier_kind {
        1 => Carrier::AodTone { aod: crate::common::key(target_id), xi: xi as usize, yi: yi as usize },
        _ => Carrier::Trap(key(target_id)),
    };
    scene_lock!(handle).bind_atom_at(key(atom_id), carrier);
}}

/// Release a scene atom's binding at the cursor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_unbind_atom(handle: SceneHandle, atom_id: u64) { unsafe {
    scene_lock!(handle).unbind_atom_at(key(atom_id));
}}

/// Smart pickup at the cursor: the tweezer grabs the atom within `tol` of it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_trap_pickup(handle: SceneHandle, trap_id: u64, tol: f32) { unsafe {
    scene_lock!(handle).trap_pickup_at(key(trap_id), tol);
}}

/// Release whatever the tweezer holds, at the cursor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_trap_release(handle: SceneHandle, trap_id: u64) { unsafe {
    scene_lock!(handle).trap_release_at(key(trap_id));
}}

/// Smart pickup at the cursor on an AOD: grab one atom per occupied tone within `tol`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_pickup(handle: SceneHandle, aod_id: u64, tol: f32) { unsafe {
    scene_lock!(handle).aod_pickup_at(crate::common::key(aod_id), tol);
}}

/// Release every atom the AOD holds, at the cursor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_release(handle: SceneHandle, aod_id: u64) { unsafe {
    scene_lock!(handle).aod_release_at(crate::common::key(aod_id));
}}

// Lifecycle: spawn/despawn at the cursor (Animate-mode). Spawned entities are
// sequence-owned — their `SeqXxxId` returns as u64 (kind = 1) for a later
// despawn, and materializes a live key only while on screen.

/// Spawn an atom at the cursor: it does not exist before this time. `fade > 0`
/// ramps opacity in. Returns the spawn handle (`SeqAtomId` as u64).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_spawn_atom_at(
    handle: SceneHandle,
    x: f32, y: f32, z: f32,
    r: f32, g: f32, b: f32, a: f32,
    radius: f32,
    fade: f32,
) -> u64 { unsafe {
    let atom = atom_template(x, y, z, r, g, b, a, radius);
    let sid = scene_lock!(handle).spawn_atom_at(atom, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Trap analogue of [`atomdance_scene_spawn_atom_at`]. `trap_kind`: 0 = Static,
/// 1 = Dynamic. `fade > 0` ramps intensity in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_spawn_trap_at(
    handle: SceneHandle,
    x: f32, y: f32, z: f32,
    trap_kind: u32,
    r: f32, g: f32, b: f32, a: f32,
    radius: f32,
    fade: f32,
) -> u64 { unsafe {
    let trap = trap_template(x, y, z, trap_kind, r, g, b, a, radius);
    let sid = scene_lock!(handle).spawn_trap_at(trap, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Spawn a rectangle shape at the cursor. See [`atomdance_scene_spawn_atom_at`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_spawn_shape_rect_at(
    handle: SceneHandle,
    min_x: f32, min_y: f32, max_x: f32, max_y: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32,
    fade: f32,
) -> u64 { unsafe {
    let shape = rect_template(
        min_x, min_y, max_x, max_y,
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width,
    );
    let sid = scene_lock!(handle).spawn_shape_at(shape, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Spawn a circle shape at the cursor. See [`atomdance_scene_spawn_atom_at`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_spawn_shape_circle_at(
    handle: SceneHandle,
    cx: f32, cy: f32, radius: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32,
    fade: f32,
) -> u64 { unsafe {
    let shape = circle_template(
        cx, cy, radius,
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width,
    );
    let sid = scene_lock!(handle).spawn_shape_at(shape, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Spawn a copy of atom `source_id` from scene `source` at the cursor: its
/// position, style, label and visibility. `source` may be any scene,
/// including `handle` itself; the wrappers build the template with the usual
/// add/style calls on a scratch scene. `role != 0` gives the spawned atom that
/// role of `handle`'s scene. `fade > 0` ramps opacity in. Returns the spawn
/// handle (`SeqAtomId` as u64), or 0 with `InvalidId` if `source_id` is stale.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_spawn_atom_from_at(
    handle: SceneHandle,
    source: SceneHandle,
    source_id: u64,
    role: u64,
    fade: f32,
) -> u64 { unsafe {
    let Some(atom) = template_atom(source, source_id, role) else { return 0 };
    key_to_u64(scene_lock!(handle).spawn_atom_at(atom, fade_from_f32(fade)))
}}

/// Trap analogue of [`atomdance_scene_spawn_atom_from_at`]; copies the kind,
/// intensity, style and label. `fade > 0` ramps intensity in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_spawn_trap_from_at(
    handle: SceneHandle,
    source: SceneHandle,
    source_id: u64,
    fade: f32,
) -> u64 { unsafe {
    let Some(trap) = template_trap(source, source_id) else { return 0 };
    key_to_u64(scene_lock!(handle).spawn_trap_at(trap, fade_from_f32(fade)))
}}

/// Shape analogue of [`atomdance_scene_spawn_atom_from_at`]: spawns any shape
/// kind with its full style.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_spawn_shape_from_at(
    handle: SceneHandle,
    source: SceneHandle,
    source_id: u64,
    fade: f32,
) -> u64 { unsafe {
    let Some(shape) = template_shape(source, source_id) else { return 0 };
    key_to_u64(scene_lock!(handle).spawn_shape_at(shape, fade_from_f32(fade)))
}}

/// Despawn a spawned atom at the cursor (`seq_id` from a spawn call). `fade > 0`
/// ramps opacity out first. [`atomdance_scene_despawn_atom_ref_at`] also takes
/// scene-owned atoms.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_despawn_atom_at(handle: SceneHandle, seq_id: u64, fade: f32) { unsafe {
    scene_lock!(handle).despawn_atom_at(key::<SeqAtomId>(seq_id), fade_from_f32(fade));
}}

/// Trap analogue of [`atomdance_scene_despawn_atom_at`]. Fades intensity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_despawn_trap_at(handle: SceneHandle, seq_id: u64, fade: f32) { unsafe {
    scene_lock!(handle).despawn_trap_at(key::<SeqTrapId>(seq_id), fade_from_f32(fade));
}}

/// Shape analogue of [`atomdance_scene_despawn_atom_at`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_despawn_shape_at(handle: SceneHandle, seq_id: u64, fade: f32) { unsafe {
    scene_lock!(handle).despawn_shape_at(key::<SeqShapeId>(seq_id), fade_from_f32(fade));
}}

/// Make an atom go away at the cursor, whatever its origin. `kind` 1: a spawn
/// handle, which no longer exists past this time. `kind` 0: a scene atom id,
/// which is hidden instead and stays in the base frame (seeking earlier shows
/// it again). `fade > 0` ramps opacity out first. A stale scene id sets
/// `InvalidId`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_despawn_atom_ref_at(handle: SceneHandle, kind: u32, id: u64, fade: f32) { unsafe {
    let mut scene = scene_lock!(handle);
    let r = atom_ref_from_ffi(kind, id);
    if let AtomRef::Scene(a) = r && scene.atom(a).is_none() {
        set_last_error(AtomDanceStatus::InvalidId, "despawn_atom: invalid atom id");
        return;
    }
    scene.despawn_atom_at(r, fade_from_f32(fade));
}}

/// Trap analogue of [`atomdance_scene_despawn_atom_ref_at`]. Fades intensity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_despawn_trap_ref_at(handle: SceneHandle, kind: u32, id: u64, fade: f32) { unsafe {
    let mut scene = scene_lock!(handle);
    let r = trap_ref_from_ffi(kind, id);
    if let TrapRef::Scene(t) = r && scene.trap(t).is_none() {
        set_last_error(AtomDanceStatus::InvalidId, "despawn_trap: invalid trap id");
        return;
    }
    scene.despawn_trap_at(r, fade_from_f32(fade));
}}

/// Shape analogue of [`atomdance_scene_despawn_atom_ref_at`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_despawn_shape_ref_at(handle: SceneHandle, kind: u32, id: u64, fade: f32) { unsafe {
    let mut scene = scene_lock!(handle);
    let r = shape_ref_from_ffi(kind, id);
    if let ShapeRef::Scene(sh) = r && scene.shape(sh).is_none() {
        set_last_error(AtomDanceStatus::InvalidId, "despawn_shape: invalid shape id");
        return;
    }
    scene.despawn_shape_at(r, fade_from_f32(fade));
}}

#[cfg(test)]
mod lifetime_tests {
    use super::*;
    use crate::error::atomdance_last_status;
    use crate::persistence::atomdance_scene_get_atom_visible;
    use crate::sequence::{
        atomdance_scene_append, atomdance_scene_seek, atomdance_sequence_despawn_atom, atomdance_sequence_destroy,
        atomdance_sequence_new, atomdance_sequence_spawn_atom_from, atomdance_sequence_wait_all,
    };
    use crate::timeline::{
        atomdance_scene_append_timeline, atomdance_timeline_despawn_atom_ref, atomdance_timeline_destroy,
        atomdance_timeline_new, atomdance_timeline_spawn_shape_from,
    };

    fn locked(h: SceneHandle) -> std::sync::MutexGuard<'static, Scene> {
        unsafe { (*h).scene.lock().unwrap() }
    }

    #[test]
    fn despawn_ref_hides_scene_owned_on_each_path() {
        unsafe {
            // Cursor path.
            let h = atomdance_scene_new();
            let a = atomdance_scene_add_atom(h, 0.0, 0.0, 0.0);
            atomdance_scene_despawn_atom_ref_at(h, 0, a, 1.0);
            atomdance_scene_seek(h, 2.0);
            assert_eq!(atomdance_scene_get_atom_visible(h, a), 0);
            atomdance_scene_seek(h, 0.5);
            assert_eq!(atomdance_scene_get_atom_visible(h, a), 1);
            atomdance_scene_despawn_atom_ref_at(h, 0, 12345, 0.0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
            atomdance_scene_destroy(h);

            // Sequence path: no compile error any more.
            let h = atomdance_scene_new();
            let a = atomdance_scene_add_atom(h, 0.0, 0.0, 0.0);
            let seq = atomdance_sequence_new(5.0);
            atomdance_sequence_wait_all(seq, 1.0);
            atomdance_sequence_despawn_atom(seq, 0, a, 0.0);
            assert_eq!(atomdance_scene_append(h, seq), 1);
            atomdance_scene_seek(h, 1.5);
            assert_eq!(atomdance_scene_get_atom_visible(h, a), 0);
            atomdance_sequence_destroy(seq);
            atomdance_scene_destroy(h);

            // Timeline path.
            let h = atomdance_scene_new();
            let a = atomdance_scene_add_atom(h, 0.0, 0.0, 0.0);
            let tl = atomdance_timeline_new();
            atomdance_timeline_despawn_atom_ref(tl, 0, a, 1.0, 0.0);
            atomdance_scene_append_timeline(h, tl);
            atomdance_scene_seek(h, 1.5);
            assert_eq!(atomdance_scene_get_atom_visible(h, a), 0);
            atomdance_timeline_destroy(tl);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn spawn_from_copies_the_template() {
        unsafe {
            let h = atomdance_scene_new();
            let role = locked(h).add_role(Role::new("data", AtomStyle::default()));
            // The template lives in a scratch scene, styled with the usual calls.
            let scratch = atomdance_scene_new();
            let t = atomdance_scene_add_atom(scratch, 2.0, 0.0, 0.0);
            locked(scratch).atom_mut(key(t)).unwrap().style.radius = Some(0.7);
            let text = c"q0";
            crate::queries::atomdance_scene_set_atom_label(scratch, t, text.as_ptr(), 1.0, 1.0, 1.0, 1.0, 0.25, 0, 0.0, 0.0);

            let seq = atomdance_sequence_new(5.0);
            let sid = atomdance_sequence_spawn_atom_from(seq, scratch, t, key_to_u64(role), 0.0);
            assert_ne!(sid, 0);
            atomdance_scene_append(h, seq);
            atomdance_scene_seek(h, 0.0);
            {
                let scene = locked(h);
                let live = scene.resolve_atom(key(sid)).expect("spawned");
                let atom = scene.atom(live).unwrap();
                assert_eq!(atom.style.radius, Some(0.7));
                assert_eq!(atom.style.label.as_ref().map(|l| l.text.as_str()), Some("q0"));
                assert_eq!(atom.role, Some(role));
            }

            // Any shape kind; the template may also
            // live in the target scene itself.
            let arrow = locked(h).add_shape(Shape::line(vec![glam::Vec3::ZERO, glam::Vec3::X], ShapeStyle::default()));
            let tl = atomdance_timeline_new();
            let sh = atomdance_timeline_spawn_shape_from(tl, h, key_to_u64(arrow), 0.0, 0.0);
            assert_ne!(sh, 0);
            assert_eq!(atomdance_timeline_spawn_shape_from(tl, scratch, 999, 0.0, 0.0), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);

            atomdance_timeline_destroy(tl);
            atomdance_sequence_destroy(seq);
            atomdance_scene_destroy(scratch);
            atomdance_scene_destroy(h);
        }
    }
}

#[cfg(test)]
mod invalid_id_tests {
    use super::*;
    use crate::error::atomdance_last_status;

    // A mutator on a removed entity must surface InvalidId, not silently no-op.
    #[test]
    fn stale_atom_setter_records_invalid_id() {
        unsafe {
            let h = atomdance_scene_new();
            let a = atomdance_scene_add_atom(h, 0.0, 0.0, 0.0);
            // Valid set: status stays OK.
            atomdance_scene_set_atom_position(h, a, 1.0, 0.0, 0.0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::Ok as i32);
            // Stale set after removal: InvalidId.
            atomdance_scene_remove_atom(h, a);
            atomdance_scene_set_atom_position(h, a, 2.0, 0.0, 0.0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
            atomdance_scene_destroy(h);
        }
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use crate::animation::{atomdance_scene_get_camera, atomdance_scene_set_camera_perspective};
    use crate::common::atomdance_string_free;
    use crate::error::atomdance_last_status;
    use crate::persistence::{atomdance_scene_atom_style_json, atomdance_scene_trap_style_json};
    use crate::sequence::{atomdance_scene_instruction_starts, atomdance_scene_next_instruction};
    use std::ffi::{CStr, CString};

    unsafe fn take(s: *mut c_char) -> String {
        assert!(!s.is_null());
        let out = unsafe { CStr::from_ptr(s) }.to_str().unwrap().to_owned();
        unsafe { atomdance_string_free(s) };
        out
    }

    #[test]
    fn theme_json_round_trips_and_rejects_garbage() {
        unsafe {
            let h = atomdance_scene_new();
            let json = take(atomdance_scene_theme_json(h));
            let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
            v["atom_radius"] = serde_json::json!(0.75);
            v["background"] = serde_json::json!({"r": 0.1, "g": 0.2, "b": 0.3, "a": 1.0});
            let edited = CString::new(v.to_string()).unwrap();
            assert_eq!(atomdance_scene_set_theme_json(h, edited.as_ptr()), 1);
            let back: serde_json::Value = serde_json::from_str(&take(atomdance_scene_theme_json(h))).unwrap();
            assert_eq!(back, v);
            // The theme's background becomes the scene background.
            let (mut r, mut g) = (0.0, 0.0);
            atomdance_scene_get_background(h, &mut r, &mut g, std::ptr::null_mut(), std::ptr::null_mut());
            assert_eq!((r, g), (0.1, 0.2));

            let bad = CString::new("{\"atom_radius\": 1}").unwrap();
            assert_eq!(atomdance_scene_apply_theme_json(h, bad.as_ptr()), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            assert_eq!(atomdance_scene_set_theme_json(h, std::ptr::null()), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn style_json_resolves_theme_and_reports_invalid_ids() {
        unsafe {
            let h = atomdance_scene_new();
            let a = atomdance_scene_add_atom(h, 0.0, 0.0, 0.0);
            let t = atomdance_scene_add_trap(h, 0.0, 0.0, 0.0, 1);
            atomdance_scene_set_atom_color(h, a, 1.0, 0.0, 0.0, 1.0);
            let style: serde_json::Value =
                serde_json::from_str(&take(atomdance_scene_atom_style_json(h, a))).unwrap();
            assert_eq!(style["color"]["r"], 1.0);
            assert_eq!(style["radius"].as_f64().unwrap() as f32, Theme::dark().atom_radius);
            let style: serde_json::Value =
                serde_json::from_str(&take(atomdance_scene_trap_style_json(h, t))).unwrap();
            assert_eq!(style["radius"].as_f64().unwrap() as f32, Theme::dark().tweezer_radius);

            atomdance_scene_remove_atom(h, a);
            assert!(atomdance_scene_atom_style_json(h, a).is_null());
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
            assert!(atomdance_scene_trap_style_json(h, 0).is_null());
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn perspective_camera_round_trips_and_validates() {
        unsafe {
            let h = atomdance_scene_new();
            let mut p = [0.0f32; 10];
            assert_eq!(atomdance_scene_get_camera(h, p.as_mut_ptr()), 0);
            assert_eq!(&p[..4], &[0.0, 0.0, 10.0, 0.0]);

            assert_eq!(atomdance_scene_set_camera_perspective(h, 0.0, -10.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.8), 1);
            assert_eq!(atomdance_scene_get_camera(h, p.as_mut_ptr()), 1);
            assert_eq!(p, [0.0, -10.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.8]);

            // up parallel to the view direction, eye == target, bad fov: rejected, camera kept.
            assert_eq!(atomdance_scene_set_camera_perspective(h, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.8), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            assert_eq!(atomdance_scene_set_camera_perspective(h, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.8), 0);
            assert_eq!(atomdance_scene_set_camera_perspective(h, 0.0, -10.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 4.0), 0);
            assert_eq!(atomdance_scene_get_camera(h, p.as_mut_ptr()), 1);
            assert_eq!(p[9], 0.8);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn instruction_stepping_reports_counts_and_end() {
        unsafe {
            let h = atomdance_scene_new();
            let mut out = 0.0f32;
            assert_eq!(atomdance_scene_next_instruction(h, 0.0, &mut out), 0);
            {
                let mut scene = (*h).scene.lock().unwrap();
                let a = scene.add_atom(Atom::new(glam::Vec3::ZERO));
                let mut seq = Sequence::new(10.0);
                seq.move_atom_in(a, glam::Vec3::X, 1.0);
                seq.move_atom_in(a, glam::Vec3::X, 1.0);
                scene.append(&seq).unwrap();
            }
            assert_eq!(atomdance_scene_instruction_starts(h, std::ptr::null_mut(), 0), 2);
            let mut times = [0.0f32; 2];
            assert_eq!(atomdance_scene_instruction_starts(h, times.as_mut_ptr(), 2), 2);
            assert_eq!(times, [0.0, 1.0]);
            assert_eq!(atomdance_scene_next_instruction(h, 1.0, &mut out), 1);
            assert_eq!(out, 2.0);
            assert_eq!(atomdance_scene_next_instruction(h, 2.0, &mut out), 0);

            // stop keeps the frame at the cursor; stop_timeline rewinds to the base.
            crate::sequence::atomdance_scene_seek(h, 1.5);
            crate::sequence::atomdance_scene_stop(h);
            let scene = (*h).scene.lock().unwrap();
            assert!(!scene.has_timeline());
            assert!((scene.atoms().next().unwrap().1.position.x - 1.5).abs() < 1e-3);
            drop(scene);
            atomdance_scene_destroy(h);
        }
    }
}

#[cfg(test)]
mod theme_name_tests {
    use super::*;
    use crate::error::atomdance_last_status;

    #[test]
    fn theme_name_takes_aliases_and_rejects_unknown_names() {
        unsafe {
            let h = atomdance_scene_new();
            assert_eq!(atomdance_scene_set_theme_name(h, c"Tight-Light".as_ptr()), 1);
            assert_eq!((*h).scene.lock().unwrap().theme().background, Theme::tight_light().background);
            assert_eq!(atomdance_scene_apply_theme_name(h, c"ccd_light".as_ptr()), 1);
            assert_eq!(
                (*h).scene.lock().unwrap().theme().background,
                Theme::ccd_fluorescence_on_white().background
            );
            assert_eq!(atomdance_scene_set_theme_name(h, c"sepia".as_ptr()), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            assert_eq!(atomdance_scene_set_theme_name(h, std::ptr::null()), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidArg as i32);
            // The failed calls left the theme alone.
            assert_eq!(
                (*h).scene.lock().unwrap().theme().background,
                Theme::ccd_fluorescence_on_white().background
            );
            atomdance_scene_destroy(h);
        }
    }
}
