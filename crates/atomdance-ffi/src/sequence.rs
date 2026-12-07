// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Declarative `Sequence` / `Timeline` surface — sequence construction,
//! spawn/despawn/show/hide lifecycle, motion-profile configuration, and
//! timeline playback.

use std::os::raw::c_char;

use atomdance_scene::*;

use crate::common::{
    any_ref_from_ffi, atom_ref_from_ffi, atom_template, circle_template, cstr_or_empty, fade_from_f32,
    handle_mut, key, key_to_u64, profile_from_ffi, rect_template, scene_lock, shape_ref_from_ffi, slice,
    template_atom, template_shape, template_trap, trap_ref_from_ffi, trap_template, write_out,
    xyz_points, SceneHandle,
};
use crate::error::{set_last_error, AtomDanceStatus};

pub(crate) type SequenceHandle = *mut Sequence;

#[unsafe(no_mangle)]
pub extern "C" fn atomdance_sequence_new(max_velocity: f32) -> SequenceHandle {
    Box::into_raw(Box::new(Sequence::new(max_velocity)))
}

/// # Safety
/// `handle` must be from `atomdance_sequence_new` and not yet destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_destroy(handle: SequenceHandle) { unsafe {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}}

/// Insert a synchronisation barrier.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_barrier(handle: SequenceHandle) { unsafe {
    handle_mut!(handle).barrier();
}}

/// Selective barrier: the `n_w` entities in `w_*` wait for the latest of
/// themselves plus the `n_s` entities in `s_*` (pass `n_s = 0` for a mutual
/// barrier over the waiters alone). The signalers are only awaited, never
/// delayed. Each entity is a `(kind, ref_kind, id)` triple across three
/// parallel arrays — `kind`: 0=atom, 1=trap, 2=shape; `ref_kind`: 0=scene,
/// 1=seq.
///
/// # Safety
/// Each non-null array must hold at least the stated number of elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_barrier_between(
    handle: SequenceHandle,
    w_kinds: *const u32, w_ref_kinds: *const u32, w_ids: *const u64, n_w: u32,
    s_kinds: *const u32, s_ref_kinds: *const u32, s_ids: *const u64, n_s: u32,
) { unsafe {
    let waiters = any_refs_from_ffi(w_kinds, w_ref_kinds, w_ids, n_w);
    let signalers = any_refs_from_ffi(s_kinds, s_ref_kinds, s_ids, n_s);
    handle_mut!(handle).barrier_after(waiters, signalers);
}}

/// Decode parallel `(kind, ref_kind, id)` arrays into `AnyRef`s. Empty on a
/// null pointer.
unsafe fn any_refs_from_ffi(
    kinds: *const u32,
    ref_kinds: *const u32,
    ids: *const u64,
    n: u32,
) -> Vec<AnyRef> { unsafe {
    let n = n as usize;
    let (kinds, ref_kinds, ids) = (slice(kinds, n), slice(ref_kinds, n), slice(ids, n));
    if kinds.is_empty() || ref_kinds.is_empty() || ids.is_empty() {
        return Vec::new();
    }
    (0..n)
        .map(|i| any_ref_from_ffi(kinds[i], ref_kinds[i], ids[i]))
        .collect()
}}

/// Insert a semantic marker at the current cursor. `category`: 0=Marker,
/// 1=Measurement, 2=Custom. A null label is treated as empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_marker(
    handle: SequenceHandle,
    label: *const c_char,
    category: u32,
) { unsafe {
    let text = cstr_or_empty(label);
    handle_mut!(handle).instructions.push(Instruction::Marker {
        label: text,
        target: None,
        category: Some(EventCategory::from(category)),
    });
}}

/// Insert a marker associated with an entity. `entity_kind`: 0=atom, 1=trap,
/// 2=shape; `ref_kind`: 0=scene, 1=seq; `category` as in [`atomdance_sequence_marker`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_marker_for(
    handle: SequenceHandle,
    label: *const c_char,
    category: u32,
    entity_kind: u32,
    ref_kind: u32,
    id: u64,
) { unsafe {
    let text = cstr_or_empty(label);
    let target = any_ref_from_ffi(entity_kind, ref_kind, id);
    handle_mut!(handle).instructions.push(Instruction::Marker {
        label: text,
        target: Some(target),
        category: Some(EventCategory::from(category)),
    });
}}

/// Bind an atom to a trap/tweezer (explicit, no scan): it rides the carrier's
/// displacements keeping its offset until unbound. `*_kind`: 0=Scene, 1=Seq.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_bind(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    tweezer_kind: u32, tweezer_id: u64,
) { unsafe {
    handle_mut!(handle).bind(
        atom_ref_from_ffi(atom_kind, atom_id),
        trap_ref_from_ffi(tweezer_kind, tweezer_id),
    );
}}

/// Release an atom's current binding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_unbind(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
) { unsafe {
    handle_mut!(handle).unbind(atom_ref_from_ffi(atom_kind, atom_id));
}}

/// Smart pickup: at playback the tweezer grabs whatever atom sits within `tol`
/// of it. Resolved against live positions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_pickup(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
    tol: f32,
) { unsafe {
    handle_mut!(handle).pickup(trap_ref_from_ffi(tweezer_kind, tweezer_id), tol);
}}

/// Release whatever the tweezer holds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_release(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
) { unsafe {
    handle_mut!(handle).release(trap_ref_from_ffi(tweezer_kind, tweezer_id));
}}

// Position-move entry points.
//
// Each entity (atom/trap/tweezer) has exactly one move function and one path
// move function. The motion profile is decoded by `profile_from_ffi` from the
// `(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs)` tuple:
//
//   curve_kind:  u32::MAX → use the sequence default; 0=ConstantJerk,
//                1=Linear, 2=StaPolynomial (coeffs), 3=STA min-jerk,
//                4=STA smooth-7; unknown → ConstantJerk.
//   budget_kind: 0=velocity, 1=acceleration, 2=jerk (ConstantJerk only).
//   budget_value: budget magnitude / peak velocity.
//   duration:    < 0 → unpinned; otherwise pinned to exactly `duration`
//                (budget-checked at compile — an infeasible pin surfaces as a
//                `CompileFailure` from `compile_and_play` / `sequence_duration`).
//
// Moves are displacement-native: `(x, y, z)` composes relative to the entity's
// current position. The `_to` variants and the path waypoints are absolute.

/// Move a dynamic tweezer (and any held atom) by a relative delta `(x, y, z)`.
/// See the module's position-move docs for the profile encoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_tweezer(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
    x: f32, y: f32, z: f32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let seq = handle_mut!(handle);
    let r = trap_ref_from_ffi(tweezer_kind, tweezer_id);
    let delta = glam::Vec3::new(x, y, z);
    match profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs) {
        Some(p) => seq.move_tweezer_with_profile(r, delta, p),
        None => seq.move_tweezer(r, delta),
    };
}}

/// Instantly place an atom at a position (zero duration).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_place_atom(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    x: f32, y: f32, z: f32,
) { unsafe {
    handle_mut!(handle).place_atom(atom_ref_from_ffi(atom_kind, atom_id), glam::Vec3::new(x, y, z));
}}

/// Instantly teleport a tweezer (and held atom) to a position.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_teleport_tweezer(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
    x: f32, y: f32, z: f32,
) { unsafe {
    handle_mut!(handle).teleport_tweezer(
        trap_ref_from_ffi(tweezer_kind, tweezer_id),
        glam::Vec3::new(x, y, z),
    );
}}

/// Turn a tweezer on at `(x, y, z)`: it teleports there and becomes active.
/// `duration > 0` fades it in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_tweezer_on(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
    x: f32, y: f32, z: f32,
    duration: f32,
) { unsafe {
    handle_mut!(handle).tweezer_on(
        trap_ref_from_ffi(tweezer_kind, tweezer_id),
        glam::Vec3::new(x, y, z),
        duration,
    );
}}

/// Turn a tweezer off (`duration > 0` fades it out).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_tweezer_off(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
    duration: f32,
) { unsafe {
    handle_mut!(handle).tweezer_off(trap_ref_from_ffi(tweezer_kind, tweezer_id), duration);
}}

/// Move an atom (direct) by a relative delta `(x, y, z)`.
/// See the module's position-move docs for the profile encoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_atom(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    x: f32, y: f32, z: f32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let seq = handle_mut!(handle);
    let r = atom_ref_from_ffi(atom_kind, atom_id);
    let delta = glam::Vec3::new(x, y, z);
    match profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs) {
        Some(p) => seq.move_atom_with_profile(r, delta, p),
        None => seq.move_atom(r, delta),
    };
}}

/// Move a trap by a relative delta `(x, y, z)`.
/// See the module's position-move docs for the profile encoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_trap(
    handle: SequenceHandle,
    trap_kind: u32, trap_id: u64,
    x: f32, y: f32, z: f32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let seq = handle_mut!(handle);
    let r = trap_ref_from_ffi(trap_kind, trap_id);
    let delta = glam::Vec3::new(x, y, z);
    match profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs) {
        Some(p) => seq.move_trap_with_profile(r, delta, p),
        None => seq.move_trap(r, delta),
    };
}}

// Absolute position moves: the `_to` twins of the three relative moves above,
// with the same profile encoding. `(x, y, z)` is the target position; the
// compiler lowers it to a relative move from wherever the entity stands at that
// point of its lane. An atom whose position is only known at playback (AOD tone
// or smart pickup) surfaces as a `CompileFailure` from `scene_append` /
// `sequence_duration`.

/// Move a dynamic tweezer (and any held atom) to the absolute position `(x, y, z)`.
/// See the module's position-move docs for the profile encoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_tweezer_to(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
    x: f32, y: f32, z: f32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let profile = profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs);
    handle_mut!(handle).move_tweezer_to(trap_ref_from_ffi(tweezer_kind, tweezer_id), glam::Vec3::new(x, y, z), profile);
}}

/// Move an atom (direct) to the absolute position `(x, y, z)`.
/// See the module's position-move docs for the profile encoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_atom_to(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    x: f32, y: f32, z: f32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let profile = profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs);
    handle_mut!(handle).move_atom_to(atom_ref_from_ffi(atom_kind, atom_id), glam::Vec3::new(x, y, z), profile);
}}

/// Move a trap to the absolute position `(x, y, z)`.
/// See the module's position-move docs for the profile encoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_trap_to(
    handle: SequenceHandle,
    trap_kind: u32, trap_id: u64,
    x: f32, y: f32, z: f32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let profile = profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs);
    handle_mut!(handle).move_trap_to(trap_ref_from_ffi(trap_kind, trap_id), glam::Vec3::new(x, y, z), profile);
}}

/// Add a color change. `duration` ≤ 0 means instant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_color(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    r: f32, g: f32, b: f32, a: f32,
    duration: f32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_color(atom_ref_from_ffi(atom_kind, atom_id), Color::rgba(r, g, b, a), dur);
}}

/// Add an atom opacity change. `duration` ≤ 0 means instant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_opacity(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    opacity: f32,
    duration: f32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_opacity(atom_ref_from_ffi(atom_kind, atom_id), opacity, dur);
}}

/// Add a shape colour change (fill and stroke, each keeping its alpha).
/// `duration` ≤ 0 means instant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_shape_color(
    handle: SequenceHandle,
    shape_kind: u32, shape_id: u64,
    r: f32, g: f32, b: f32, a: f32,
    duration: f32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_shape_color(shape_ref_from_ffi(shape_kind, shape_id), Color::rgba(r, g, b, a), dur);
}}

/// Add a shape opacity change. `duration` ≤ 0 means instant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_shape_opacity(
    handle: SequenceHandle,
    shape_kind: u32, shape_id: u64,
    opacity: f32,
    duration: f32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_shape_opacity(shape_ref_from_ffi(shape_kind, shape_id), opacity, dur);
}}

/// Add a trap intensity change. `duration` ≤ 0 means instant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_intensity(
    handle: SequenceHandle,
    trap_kind: u32, trap_id: u64,
    intensity: f32,
    duration: f32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_intensity(trap_ref_from_ffi(trap_kind, trap_id), intensity, dur);
}}

/// Pan the camera center during a sequence.
/// `duration` ≤ 0 means instant. Easing: 0–4 (see animation easing), default CubicInOut.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_camera_center(
    handle: SequenceHandle,
    x: f32,
    y: f32,
    duration: f32,
    easing: u32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_camera_center_eased(glam::Vec2::new(x, y), dur, Easing::from(easing));
}}

/// Zoom the camera during a sequence.
/// `duration` ≤ 0 means instant. Easing: 0–4 (see animation easing), default CubicInOut.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_camera_zoom(
    handle: SequenceHandle,
    zoom: f32,
    duration: f32,
    easing: u32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_camera_zoom_eased(zoom, dur, Easing::from(easing));
}}

/// Rotate the camera during a sequence (radians).
/// `duration` ≤ 0 means instant. Easing: 0–4 (see animation easing), default CubicInOut.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_camera_rotation(
    handle: SequenceHandle,
    rotation: f32,
    duration: f32,
    easing: u32,
) { unsafe {
    let dur = if duration > 0.0 { Some(duration) } else { None };
    handle_mut!(handle).set_camera_rotation_eased(rotation, dur, Easing::from(easing));
}}

// Lifecycle FFI — spawn, despawn, show, hide.
// The positional spawn functions build a template from a position + colour +
// radius; the `_from` variants copy a fully styled template entity instead.
// `fade` ≤ 0 (or NaN) means instant; positive values run a paired
// opacity/intensity ramp.

/// Queue a sequence-owned atom to materialize at playback time.
/// Returns the `SeqAtomId` as u64 (with `kind = 1`) for use in subsequent
/// sequence calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_spawn_atom(
    handle: SequenceHandle,
    x: f32, y: f32, z: f32,
    r: f32, g: f32, b: f32, a: f32,
    radius: f32,
    fade: f32,
) -> u64 { unsafe {
    let atom = atom_template(x, y, z, r, g, b, a, radius);
    let sid = handle_mut!(handle).spawn_atom(atom, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Queue a sequence-owned trap to materialize at playback time.
/// `trap_kind`: 0 = Static, 1 = Dynamic.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_spawn_trap(
    handle: SequenceHandle,
    x: f32, y: f32, z: f32,
    trap_kind: u32,
    r: f32, g: f32, b: f32, a: f32,
    radius: f32,
    fade: f32,
) -> u64 { unsafe {
    let trap = trap_template(x, y, z, trap_kind, r, g, b, a, radius);
    let sid = handle_mut!(handle).spawn_trap(trap, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Queue a sequence-owned rectangle shape to materialize at playback time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_spawn_shape_rect(
    handle: SequenceHandle,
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
    let sid = handle_mut!(handle).spawn_shape(shape, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Queue a sequence-owned circle shape to materialize at playback time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_spawn_shape_circle(
    handle: SequenceHandle,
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
    let sid = handle_mut!(handle).spawn_shape(shape, fade_from_f32(fade));
    key_to_u64(sid)
}}

/// Queue a spawn of a copy of atom `source_id` from scene `source`: its
/// position, style, label and visibility. The wrappers build the template
/// with the usual add/style calls on a scratch scene. `role != 0` gives the
/// spawned atom that role (a role id of the scene the sequence plays on).
/// Returns the `SeqAtomId` as u64 (`kind = 1`), or 0 with `InvalidId` if
/// `source_id` is stale.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_spawn_atom_from(
    handle: SequenceHandle,
    source: SceneHandle,
    source_id: u64,
    role: u64,
    fade: f32,
) -> u64 { unsafe {
    let Some(atom) = template_atom(source, source_id, role) else { return 0 };
    key_to_u64(handle_mut!(handle).spawn_atom(atom, fade_from_f32(fade)))
}}

/// Trap analogue of [`atomdance_sequence_spawn_atom_from`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_spawn_trap_from(
    handle: SequenceHandle,
    source: SceneHandle,
    source_id: u64,
    fade: f32,
) -> u64 { unsafe {
    let Some(trap) = template_trap(source, source_id) else { return 0 };
    key_to_u64(handle_mut!(handle).spawn_trap(trap, fade_from_f32(fade)))
}}

/// Shape analogue of [`atomdance_sequence_spawn_atom_from`]: any shape kind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_spawn_shape_from(
    handle: SequenceHandle,
    source: SceneHandle,
    source_id: u64,
    fade: f32,
) -> u64 { unsafe {
    let Some(shape) = template_shape(source, source_id) else { return 0 };
    key_to_u64(handle_mut!(handle).spawn_shape(shape, fade_from_f32(fade)))
}}

/// Queue a despawn: past this point the atom is gone. A sequence-spawned atom
/// (`atom_kind = 1`) is removed; a scene-owned one (`atom_kind = 0`) is hidden
/// and stays in the base frame.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_despawn_atom(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).despawn_atom(atom_ref_from_ffi(atom_kind, atom_id), fade_from_f32(fade));
}}

/// Trap analogue of [`atomdance_sequence_despawn_atom`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_despawn_trap(
    handle: SequenceHandle,
    trap_kind: u32, trap_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).despawn_trap(trap_ref_from_ffi(trap_kind, trap_id), fade_from_f32(fade));
}}

/// Shape analogue of [`atomdance_sequence_despawn_atom`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_despawn_shape(
    handle: SequenceHandle,
    shape_kind: u32, shape_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).despawn_shape(shape_ref_from_ffi(shape_kind, shape_id), fade_from_f32(fade));
}}

/// Flip an atom's visibility to `true`.  With `fade > 0`, opacity ramps
/// 0 → current over that duration starting at the flip.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_show_atom(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).show_atom(atom_ref_from_ffi(atom_kind, atom_id), fade_from_f32(fade));
}}

/// Trap analogue of [`atomdance_sequence_show_atom`] (fades intensity).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_show_trap(
    handle: SequenceHandle,
    trap_kind: u32, trap_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).show_trap(trap_ref_from_ffi(trap_kind, trap_id), fade_from_f32(fade));
}}

/// Shape analogue of [`atomdance_sequence_show_atom`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_show_shape(
    handle: SequenceHandle,
    shape_kind: u32, shape_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).show_shape(shape_ref_from_ffi(shape_kind, shape_id), fade_from_f32(fade));
}}

/// Flip an atom's visibility to `false`. With `fade > 0`, opacity ramps
/// current → 0 first; the flag flips at the end of the fade.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_hide_atom(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).hide_atom(atom_ref_from_ffi(atom_kind, atom_id), fade_from_f32(fade));
}}

/// Trap analogue of [`atomdance_sequence_hide_atom`] (fades intensity).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_hide_trap(
    handle: SequenceHandle,
    trap_kind: u32, trap_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).hide_trap(trap_ref_from_ffi(trap_kind, trap_id), fade_from_f32(fade));
}}

/// Shape analogue of [`atomdance_sequence_hide_atom`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_hide_shape(
    handle: SequenceHandle,
    shape_kind: u32, shape_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).hide_shape(shape_ref_from_ffi(shape_kind, shape_id), fade_from_f32(fade));
}}

/// Compile a sequence and append it to the session schedule.
///
/// The sequence is compiled against the schedule's end-state, so chained calls
/// continue from one another. Appending only extends the schedule; it starts no
/// clock — a viewer or an explicit seek shows the result. Returns 1 on success,
/// 0 on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_append(
    scene_handle: SceneHandle,
    seq_handle: SequenceHandle,
) -> u32 { unsafe {
    let mut scene = scene_lock!(scene_handle);
    if seq_handle.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, "append: null sequence handle");
        return 0;
    }
    let seq = &*seq_handle;
    match scene.append(seq) {
        Ok(()) => 1,
        Err(e) => {
            set_last_error(
                AtomDanceStatus::CompileFailure,
                format!("sequence compile failed: {e}"),
            );
            0
        }
    }
}}

/// Drop the timeline and rewind to the base figure, like
/// [`atomdance_scene_reset_playback`]. To keep the frame at the cursor, use
/// [`atomdance_scene_stop`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_stop_timeline(handle: SceneHandle) {
    scene_lock!(handle).stop_timeline();
}

/// Bake the frame at the current cursor into a fresh base and clear the
/// timeline: playback freezes where it is (see [`Scene::stop`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_stop(handle: SceneHandle) {
    scene_lock!(handle).stop();
}

/// Remove the timeline and clear all recorded trajectories.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_reset_playback(handle: SceneHandle) {
    scene_lock!(handle).reset_playback();
}

/// Bake the timeline's end-state into a fresh base figure and clear history.
/// Spawned entities become permanent scene-owned entities.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_commit(handle: SceneHandle) {
    scene_lock!(handle).commit();
}

/// Current cursor in scene time-units (0 with no timeline).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_cursor(handle: SceneHandle) -> f32 {
    scene_lock!(handle).cursor()
}

/// Move the cursor to `time` and recompute the evaluated frame. Silent (a scrub
/// does not fire events). Transport (play/pause/speed) lives on the viewer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_seek(handle: SceneHandle, time: f32) {
    scene_lock!(handle).seek(time);
}

// Instruction stepping. The list getters return the total count and write at
// most `max_count` times, so a caller can size its buffer with a first call
// passing `max_count = 0`.

unsafe fn write_times(times: &[f32], out: *mut f32, max_count: u32) -> u32 {
    unsafe { write_out(out, max_count, times.iter().copied()) };
    times.len() as u32
}

/// Start times of the timeline's instructions, sorted and distinct (see
/// [`Scene::instruction_starts`]). Returns the total count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_instruction_starts(
    handle: SceneHandle, out_times: *mut f32, max_count: u32,
) -> u32 {
    let times = scene_lock!(handle).instruction_starts();
    unsafe { write_times(&times, out_times, max_count) }
}

/// Start times of the timeline's barrier-delimited steps (see
/// [`Scene::timeline_step_starts`]). Returns the total count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_timeline_step_starts(
    handle: SceneHandle, out_times: *mut f32, max_count: u32,
) -> u32 {
    let times = scene_lock!(handle).timeline_step_starts();
    unsafe { write_times(&times, out_times, max_count) }
}

/// Write the next instruction start after `t` (or the timeline end once past
/// the last one) to `out_time` and return 1; return 0 at the end or with no
/// timeline. See [`Scene::next_instruction`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_next_instruction(
    handle: SceneHandle, t: f32, out_time: *mut f32,
) -> u32 {
    let next = scene_lock!(handle).next_instruction(t);
    unsafe { write_option(next, out_time) }
}

/// Write the last instruction start before `t` to `out_time` and return 1;
/// return 0 at or before the first one. See [`Scene::prev_instruction`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_prev_instruction(
    handle: SceneHandle, t: f32, out_time: *mut f32,
) -> u32 {
    let prev = scene_lock!(handle).prev_instruction(t);
    unsafe { write_option(prev, out_time) }
}

unsafe fn write_option(v: Option<f32>, out: *mut f32) -> u32 {
    match v {
        Some(t) => {
            if !out.is_null() { unsafe { std::ptr::write(out, t) }; }
            1
        }
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_has_timeline(handle: SceneHandle) -> u32 {
    scene_lock!(handle).has_timeline() as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_timeline_progress(handle: SceneHandle) -> f32 {
    scene_lock!(handle).timeline_progress()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_timeline_duration(handle: SceneHandle) -> f32 {
    scene_lock!(handle).timeline_duration()
}

// Motion profile FFI

/// Set the default motion profile on a sequence — used to derive a move's
/// timing when its `curve_kind` is the `u32::MAX` sentinel. The encoding matches
/// the position-move functions, except the default must be concrete: a
/// `u32::MAX` `curve_kind` is treated as a constant-jerk velocity default rather
/// than "no profile".
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_set_default_profile(
    handle: SequenceHandle,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    // The default must be a concrete profile, never the None sentinel.
    let kind = if curve_kind == u32::MAX { 0 } else { curve_kind };
    let profile = profile_from_ffi(kind, budget_kind, budget_value, duration, coeffs, n_coeffs)
        .unwrap_or(Profile::ConstantJerk { budget: CjBudget::Velocity(budget_value), duration: None });
    handle_mut!(handle).set_default_profile(profile);
}}

// Multi-waypoint path moves. `pts` is a flat `3 * num_pts` array of xyz
// waypoints (absolute; the last is the destination). The profile encoding
// matches the single-segment move functions.

/// Move a tweezer (and any held atom) through a waypoint path.
/// See the module's position-move docs for the profile encoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_tweezer_path(
    handle: SequenceHandle,
    tweezer_kind: u32, tweezer_id: u64,
    pts: *const f32, num_pts: u32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let seq = handle_mut!(handle);
    let r = trap_ref_from_ffi(tweezer_kind, tweezer_id);
    let wps = xyz_points(pts, num_pts);
    match profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs) {
        Some(p) => seq.move_tweezer_path_limited(r, wps, p),
        None => seq.move_tweezer_path(r, wps),
    };
}}

/// Move an atom through a waypoint path. See [`atomdance_sequence_move_tweezer_path`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_atom_path(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    pts: *const f32, num_pts: u32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let seq = handle_mut!(handle);
    let r = atom_ref_from_ffi(atom_kind, atom_id);
    let wps = xyz_points(pts, num_pts);
    match profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs) {
        Some(p) => seq.move_atom_path_limited(r, wps, p),
        None => seq.move_atom_path(r, wps),
    };
}}

/// Move a trap through a waypoint path. See [`atomdance_sequence_move_tweezer_path`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_move_trap_path(
    handle: SequenceHandle,
    trap_kind: u32, trap_id: u64,
    pts: *const f32, num_pts: u32,
    curve_kind: u32, budget_kind: u32, budget_value: f32, duration: f32,
    coeffs: *const f32, n_coeffs: u32,
) { unsafe {
    let seq = handle_mut!(handle);
    let r = trap_ref_from_ffi(trap_kind, trap_id);
    let wps = xyz_points(pts, num_pts);
    match profile_from_ffi(curve_kind, budget_kind, budget_value, duration, coeffs, n_coeffs) {
        Some(p) => seq.move_trap_path_limited(r, wps, p),
        None => seq.move_trap_path(r, wps),
    };
}}

// Wait / dwell.

/// Idle one entity for `duration` (a gap in its timeline). `entity_kind`:
/// 0=atom, 1=trap, 2=shape; `ref_kind`: 0=scene, 1=seq.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_wait(
    handle: SequenceHandle,
    entity_kind: u32, ref_kind: u32, id: u64,
    duration: f32,
) { unsafe {
    let target = any_ref_from_ffi(entity_kind, ref_kind, id);
    handle_mut!(handle).wait(target, duration);
}}

/// Timed barrier: sync all entities to the global frontier, then idle `duration`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_wait_all(handle: SequenceHandle, duration: f32) { unsafe {
    handle_mut!(handle).wait_all(duration);
}}

// Duration queries.

/// Total time this sequence compiles to against `scene`, in scene-time units.
/// Returns a negative value on compile error (see `atomdance_last_status`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_duration(
    seq_handle: SequenceHandle,
    scene_handle: SceneHandle,
) -> f32 { unsafe {
    let scene = scene_lock!(scene_handle);
    if seq_handle.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, "sequence_duration: null sequence handle");
        return -1.0;
    }
    match (*seq_handle).duration(&scene) {
        Ok(d) => d,
        Err(e) => {
            set_last_error(AtomDanceStatus::CompileFailure, format!("sequence compile failed: {e}"));
            -1.0
        }
    }
}}

/// Duration of an (unpinned) move of `distance` under a motion profile, with no
/// scene. The profile is decoded as for the move entry points (`u32::MAX`
/// `curve_kind` falls back to constant-jerk velocity). Returns `-1.0` on an
/// infeasible profile (shouldn't happen for an unpinned move).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_motion_profile_duration(
    curve_kind: u32, budget_kind: u32, budget_value: f32,
    coeffs: *const f32, n_coeffs: u32,
    distance: f32,
) -> f32 { unsafe {
    // Duration query is for the unpinned trajectory; ignore any pin.
    let kind = if curve_kind == u32::MAX { 0 } else { curve_kind };
    let profile = profile_from_ffi(kind, budget_kind, budget_value, -1.0, coeffs, n_coeffs)
        .unwrap_or(Profile::ConstantJerk { budget: CjBudget::Velocity(budget_value), duration: None });
    profile.trajectory(distance).map(|cm| cm.duration).unwrap_or(-1.0)
}}

// Loss and heralding

/// Lose an atom (a `(kind, id)` atom ref): it drops off its carrier, fades out
/// over `fade` and leaves a ghost. Emits a `"loss"` measurement event.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_lose(
    handle: SequenceHandle,
    atom_kind: u32, atom_id: u64,
    fade: f32,
) { unsafe {
    handle_mut!(handle).lose(atom_ref_from_ffi(atom_kind, atom_id), fade);
}}

/// Herald `n` atoms, given as parallel `kinds`/`ids` arrays of atom refs:
/// once all are free, flash a ring on each for `duration` (success ≠ 0 picks
/// the success colour). Emits one measurement event per atom.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_herald(
    handle: SequenceHandle,
    kinds: *const u32, ids: *const u64, n: u32,
    success: u32, duration: f32,
) { unsafe {
    let (kinds, ids) = (slice(kinds, n as usize), slice(ids, n as usize));
    let atoms = kinds.iter().zip(ids).map(|(&k, &id)| atom_ref_from_ffi(k, id)).collect();
    handle_mut!(handle).herald(atoms, success != 0, duration);
}}

/// Lose a scene atom at the cursor (Animate-mode op). See
/// [`atomdance_sequence_lose`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_lose_atom_at(handle: SceneHandle, atom_id: u64, fade: f32) { unsafe {
    scene_lock!(handle).lose_atom_at(key(atom_id), fade);
}}

/// Herald `n` scene atoms at the cursor (Animate-mode op). See
/// [`atomdance_sequence_herald`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_herald_at(
    handle: SceneHandle, ids: *const u64, n: u32, success: u32, duration: f32,
) { unsafe {
    let atoms: Vec<AtomId> = slice(ids, n as usize).iter().map(|&id| key(id)).collect();
    scene_lock!(handle).herald_at(&atoms, success != 0, duration);
}}
