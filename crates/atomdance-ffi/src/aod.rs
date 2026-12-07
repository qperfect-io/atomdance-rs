// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! First-class `Aod` FFI — create AOD arrays (tones + on/off, never decomposed
//! into traps) in the scene and drive them through the normal timeline/sequence.

use atomdance_scene::*;

use crate::common::{checked, curve_from_ffi, handle_mut, key, key_to_u64, scene_lock, slice, SceneHandle};
use crate::sequence::SequenceHandle;

// Ids cross as `u64`; tone arrays are `*const f32` + length.

/// Create a first-class AOD with the given tone offsets (from the anchor) and a
/// spot colour. A negative `color_a` means "inherit the theme's tweezer colour"
/// (the spots are styled as tweezers), so the AOD tracks the active theme.
/// Returns the new `AodId` as `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_aod(
    scene_handle: SceneHandle,
    anchor_x: f32, anchor_y: f32, anchor_z: f32,
    x_tones: *const f32, num_x: u32,
    y_tones: *const f32, num_y: u32,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
) -> u64 { unsafe {
    let xs = slice(x_tones, num_x as usize).to_vec();
    let ys = slice(y_tones, num_y as usize).to_vec();
    // color_a < 0 → leave the colour unset so it resolves through the theme.
    let color = (color_a >= 0.0).then(|| Color::rgba(color_r, color_g, color_b, color_a));
    let style = TrapStyle { color, ..TrapStyle::default() };
    let mut scene = scene_lock!(scene_handle);
    let aod = Aod::new(glam::Vec3::new(anchor_x, anchor_y, anchor_z), xs, ys, style);
    key_to_u64(scene.add_aod(aod))
}}

/// Remove an AOD. Returns whether one was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_aod(scene_handle: SceneHandle, id: u64) -> bool { unsafe {
    checked!(scene_lock!(scene_handle).remove_aod(key(id)), "remove_aod")
}}

/// Number of AODs in the scene.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_count(scene_handle: SceneHandle) -> u32 { unsafe {
    scene_lock!(scene_handle).aod_count() as u32
}}

/// Set an AOD's base on/off flag (Design-mode edit).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_set_enabled(scene_handle: SceneHandle, id: u64, enabled: bool) -> bool { unsafe {
    checked!(scene_lock!(scene_handle).edit_aod(key(id), |a| a.enabled = enabled), "aod_set_enabled")
}}

/// Set an AOD's base tone offsets (Design-mode edit).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_set_tones(
    scene_handle: SceneHandle, id: u64,
    x_tones: *const f32, num_x: u32,
    y_tones: *const f32, num_y: u32,
) -> bool { unsafe {
    let xs = slice(x_tones, num_x as usize).to_vec();
    let ys = slice(y_tones, num_y as usize).to_vec();
    checked!(scene_lock!(scene_handle).edit_aod(key(id), |a| { a.x_tones = xs; a.y_tones = ys; }), "aod_set_tones")
}}

/// (Re)turn-on an AOD at the cursor with new tones (Animate-mode op).
/// `duration > 0` fades the spots in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_turn_on_at(
    scene_handle: SceneHandle, id: u64,
    x_tones: *const f32, num_x: u32,
    y_tones: *const f32, num_y: u32,
    duration: f32,
) { unsafe {
    let xs = slice(x_tones, num_x as usize).to_vec();
    let ys = slice(y_tones, num_y as usize).to_vec();
    scene_lock!(scene_handle).aod_turn_on_at(key(id), xs, ys, duration);
}}

/// Turn an AOD off at the cursor (Animate-mode op). `duration > 0` fades out.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_turn_off_at(scene_handle: SceneHandle, id: u64, duration: f32) { unsafe {
    scene_lock!(scene_handle).aod_turn_off_at(key(id), duration);
}}

// Sequence AOD ops — authored like any other instruction on the timeline.

/// Turn an AOD on with explicit tone offsets. `duration > 0` fades the spots in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_aod_turn_on(
    handle: SequenceHandle, id: u64,
    x_tones: *const f32, num_x: u32,
    y_tones: *const f32, num_y: u32,
    duration: f32,
) { unsafe {
    let xs = slice(x_tones, num_x as usize).to_vec();
    let ys = slice(y_tones, num_y as usize).to_vec();
    handle_mut!(handle).aod_turn_on_in(key(id), xs, ys, duration);
}}

/// Sweep the x-tones by per-tone deltas over `duration` (relative), shaped by
/// `curve_kind` (trajectory shape only; carried atoms inherit it): 0=ConstantJerk,
/// 1=Linear, 2=StaPolynomial (with `coeffs`), 3=STA min-jerk, 4=STA smooth-7;
/// unknown → ConstantJerk.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_aod_sweep_x(
    handle: SequenceHandle, id: u64, deltas: *const f32, num: u32, duration: f32,
    curve_kind: u32, coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let d = slice(deltas, num as usize).to_vec();
    let c = curve_from_ffi(curve_kind, coeffs, n_coeffs);
    handle_mut!(handle).aod_sweep_x_with_profile(key(id), d, duration, c);
}}

/// Sweep the y-tones by per-tone deltas over `duration` (relative). See
/// [`atomdance_sequence_aod_sweep_x`] for the `curve_kind` codes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_aod_sweep_y(
    handle: SequenceHandle, id: u64, deltas: *const f32, num: u32, duration: f32,
    curve_kind: u32, coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let d = slice(deltas, num as usize).to_vec();
    let c = curve_from_ffi(curve_kind, coeffs, n_coeffs);
    handle_mut!(handle).aod_sweep_y_with_profile(key(id), d, duration, c);
}}

/// Sweep the x-tones by `dx` and the y-tones by `dy` together over `duration`
/// (relative) — a diagonal move as one straight sweep. `num_dx` / `num_dy` may
/// be 0 to keep that axis still. See [`atomdance_sequence_aod_sweep_x`] for the
/// `curve_kind` codes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_aod_sweep(
    handle: SequenceHandle, id: u64,
    dx: *const f32, num_dx: u32,
    dy: *const f32, num_dy: u32,
    duration: f32,
    curve_kind: u32, coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let dx = slice(dx, num_dx as usize).to_vec();
    let dy = slice(dy, num_dy as usize).to_vec();
    let c = curve_from_ffi(curve_kind, coeffs, n_coeffs);
    handle_mut!(handle).aod_sweep_with_profile(key(id), dx, dy, duration, c);
}}

/// Turn an AOD off. `duration > 0` fades the spots out.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_aod_turn_off(handle: SequenceHandle, id: u64, duration: f32) { unsafe {
    handle_mut!(handle).aod_turn_off_in(key(id), duration);
}}

// AOD spot colour / visibility — base (Design) and timeline (Animate) edits.

/// Set an AOD's base spot visibility (Design-mode edit).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_set_visible(scene_handle: SceneHandle, id: u64, visible: bool) -> bool { unsafe {
    checked!(scene_lock!(scene_handle).edit_aod(key(id), |a| a.visible = visible), "aod_set_visible")
}}

/// Draw (or stop drawing) faint lines across the view along an AOD's tones.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_set_tone_lines(scene_handle: SceneHandle, id: u64, on: bool) -> bool { unsafe {
    checked!(scene_lock!(scene_handle).edit_aod(key(id), |a| a.tone_lines = on), "aod_set_tone_lines")
}}

/// Set an AOD's base spot colour (Design-mode edit).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_set_color(
    scene_handle: SceneHandle, id: u64, r: f32, g: f32, b: f32, a: f32,
) -> bool { unsafe {
    checked!(scene_lock!(scene_handle).edit_aod(key(id), |x| x.style.color = Some(Color::rgba(r, g, b, a))), "aod_set_color")
}}

/// Animate an AOD's spot colour on its Color channel (`duration` 0 = instant at
/// the cursor).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_animate_aod_color(
    scene_handle: SceneHandle, id: u64, r: f32, g: f32, b: f32, a: f32, duration: f32,
) { unsafe {
    scene_lock!(scene_handle).animate_aod_color(
        key(id),
        Color::rgba(r, g, b, a),
        Transition::new(duration, Easing::CubicInOut),
    );
}}

/// Instantly flip an AOD's spot visibility at the cursor (Animate-mode op).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_aod_visible_at(scene_handle: SceneHandle, id: u64, visible: bool) { unsafe {
    scene_lock!(scene_handle).set_aod_visible_at(key(id), visible);
}}

// AOD binding — explicit bind to a tone crossing (xi, yi), or a smart pickup
// that grabs one atom per occupied tone. `atom_kind`: 0=scene, 1=seq.

/// Bind an atom to the AOD tone crossing `(xi, yi)` (explicit, no scan).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_bind_tone(
    handle: SequenceHandle, atom_kind: u32, atom_id: u64, aod: u64, xi: u32, yi: u32,
) { unsafe {
    handle_mut!(handle).bind_tone(
        crate::common::atom_ref_from_ffi(atom_kind, atom_id),
        key(aod),
        xi as usize,
        yi as usize,
    );
}}

/// Smart pickup on an AOD: at playback it grabs one atom per occupied tone
/// sitting within `tol` of that tone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_aod_pickup(handle: SequenceHandle, aod: u64, tol: f32) { unsafe {
    handle_mut!(handle).aod_pickup(key(aod), tol);
}}

/// Release every atom the AOD holds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_aod_release(handle: SequenceHandle, aod: u64) { unsafe {
    handle_mut!(handle).aod_release(key(aod));
}}
