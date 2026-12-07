// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Direct `Timeline` construction surface — the second authoring entry point
//! alongside [`Sequence`](atomdance_scene::Sequence).
//!
//! A `Sequence` is a list of instructions compiled into a schedule. This module
//! lets a caller build that schedule by hand: place individual segments on a
//! track's channel at an absolute `start` for an explicit `duration`, query the
//! result, and hand it to the scene to play. Moves are pinned to their stated
//! duration (the schedule-renderer contract), shaped by a physical motion
//! profile — never a visual easing.
//!
//! The handle is an opaque `*mut Timeline`. Insert calls return `false` if the
//! segment would overlap an existing one in the same channel (channels are
//! single-valued in time); playing clones the timeline, so the handle stays
//! owned by the caller until [`atomdance_timeline_destroy`].

use std::os::raw::c_char;

use atomdance_scene::{
    ChannelKind, Color, EventCategory, EventSegment, SeqAtomId, SeqShapeId, SeqTrapId, Segment, SegmentKind, Timeline,
    TrackId,
};
use glam::{Vec2, Vec3};

use crate::common::{
    atom_ref_from_ffi, atom_template, circle_template, cstr_or_empty, curve_from_ffi,
    fade_from_f32, handle_mut, handle_ref, key, key_to_u64, rect_template, scene_lock,
    shape_ref_from_ffi, template_atom, template_shape, template_trap, trap_ref_from_ffi, trap_template, SceneHandle,
};

pub(crate) type TimelineHandle = *mut Timeline;

// Map an FFI (kind, ref_kind, id) triple to a TrackId. `kind`: 0=atom, 1=trap,
// 2=shape, 3=camera, 4=events. Camera/Events ignore ref_kind and id.
fn track_id_from_ffi(kind: u32, ref_kind: u32, id: u64) -> TrackId {
    match kind {
        1 => TrackId::Trap(trap_ref_from_ffi(ref_kind, id)),
        2 => TrackId::Shape(shape_ref_from_ffi(ref_kind, id)),
        3 => TrackId::Camera,
        4 => TrackId::Events,
        _ => TrackId::Atom(atom_ref_from_ffi(ref_kind, id)),
    }
}

// Lifecycle

/// Create an empty timeline. Destroy it with [`atomdance_timeline_destroy`].
#[unsafe(no_mangle)]
pub extern "C" fn atomdance_timeline_new() -> TimelineHandle {
    Box::into_raw(Box::new(Timeline::new()))
}

/// # Safety
/// `handle` must be from [`atomdance_timeline_new`] and not yet destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_destroy(handle: TimelineHandle) {
    unsafe {
        if !handle.is_null() {
            drop(Box::from_raw(handle));
        }
    }
}

// Channel inserts. Each returns `true` on success, `false` if the segment
// overlaps an existing one in the same channel (or the handle is null). They
// clear the status first, so after a `false` a non-OK status means a null
// handle and an OK one means an overlap.

/// Insert a physical move on an entity's Motion channel, pinned to `duration`.
/// The move is relative: `(dx, dy, dz)` is added to the entity's position when
/// the segment plays. `entity_kind`: 0=atom, 1=trap. `profile_kind`:
/// 0=ConstantJerk, 1=Linear, 2=StaPolynomial (with `coeffs`), 3=STA min-jerk,
/// 4=STA smooth-7.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_move(
    handle: TimelineHandle,
    entity_kind: u32,
    ref_kind: u32,
    id: u64,
    start: f64,
    duration: f64,
    dx: f32, dy: f32, dz: f32,
    profile_kind: u32,
    coeffs: *const f32,
    num_coeffs: u32,
) -> bool {
    let delta = Vec3::new(dx, dy, dz);
    // Same `curve_kind` table as the sequence path; a timeline segment carries its
    // own duration, so there is no budget to check.
    let profile = unsafe { curve_from_ffi(profile_kind, coeffs, num_coeffs) }
        .to_motion_profile(delta.length(), duration as f32);
    let owner = track_id_from_ffi(entity_kind, ref_kind, id);
    let seg = Segment {
        start,
        duration,
        kind: SegmentKind::Move { delta, profile },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(owner, ChannelKind::Motion, seg).is_ok()
}

/// Insert an atom colour transition on the Color channel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_color(
    handle: TimelineHandle,
    ref_kind: u32,
    atom_id: u64,
    start: f64,
    duration: f64,
    fr: f32, fg: f32, fb: f32, fa: f32,
    tr: f32, tg: f32, tb: f32, ta: f32,
    easing: u32,
) -> bool {
    let owner = TrackId::Atom(atom_ref_from_ffi(ref_kind, atom_id));
    let seg = Segment {
        start,
        duration,
        kind: SegmentKind::Color {
            from: Color::rgba(fr, fg, fb, fa),
            to: Color::rgba(tr, tg, tb, ta),
            easing: easing.into(),
        },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(owner, ChannelKind::Color, seg).is_ok()
}

/// Insert an opacity transition. `entity_kind`: 0=atom, 2=shape.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_opacity(
    handle: TimelineHandle,
    entity_kind: u32,
    ref_kind: u32,
    id: u64,
    start: f64,
    duration: f64,
    from: f32,
    to: f32,
    easing: u32,
) -> bool {
    let owner = track_id_from_ffi(entity_kind, ref_kind, id);
    let seg = Segment {
        start,
        duration,
        kind: SegmentKind::Opacity { from, to, easing: easing.into() },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(owner, ChannelKind::Opacity, seg).is_ok()
}

/// Insert a trap intensity transition on the Intensity channel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_intensity(
    handle: TimelineHandle,
    ref_kind: u32,
    trap_id: u64,
    start: f64,
    duration: f64,
    from: f32,
    to: f32,
    easing: u32,
) -> bool {
    let owner = TrackId::Trap(trap_ref_from_ffi(ref_kind, trap_id));
    let seg = Segment {
        start,
        duration,
        kind: SegmentKind::Intensity { from, to, easing: easing.into() },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(owner, ChannelKind::Intensity, seg).is_ok()
}

/// Insert an instantaneous visibility flip. `entity_kind`: 0=atom, 1=trap,
/// 2=shape.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_visibility(
    handle: TimelineHandle,
    entity_kind: u32,
    ref_kind: u32,
    id: u64,
    time: f64,
    visible: u32,
) -> bool {
    let owner = track_id_from_ffi(entity_kind, ref_kind, id);
    let seg = Segment {
        start: time,
        duration: 0.0,
        kind: SegmentKind::Visibility { visible: visible != 0 },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(owner, ChannelKind::Visibility, seg).is_ok()
}

/// Insert an orthographic camera pan on the CameraCenter channel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_camera_center(
    handle: TimelineHandle,
    start: f64,
    duration: f64,
    fx: f32, fy: f32,
    tx: f32, ty: f32,
    easing: u32,
) -> bool {
    let seg = Segment {
        start,
        duration,
        kind: SegmentKind::CameraCenter {
            from: Vec2::new(fx, fy),
            to: Vec2::new(tx, ty),
            easing: easing.into(),
        },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(TrackId::Camera, ChannelKind::CameraCenter, seg).is_ok()
}

/// Insert a camera zoom transition (world units per screen height).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_camera_zoom(
    handle: TimelineHandle,
    start: f64,
    duration: f64,
    from: f32,
    to: f32,
    easing: u32,
) -> bool {
    let seg = Segment {
        start,
        duration,
        kind: SegmentKind::CameraZoom { from, to, easing: easing.into() },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(TrackId::Camera, ChannelKind::CameraZoom, seg).is_ok()
}

/// Insert a camera rotation transition (radians).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_camera_rotation(
    handle: TimelineHandle,
    start: f64,
    duration: f64,
    from: f32,
    to: f32,
    easing: u32,
) -> bool {
    let seg = Segment {
        start,
        duration,
        kind: SegmentKind::CameraRotation { from, to, easing: easing.into() },
    };
    crate::error::clear_last_error();
    handle_mut!(handle).insert(TrackId::Camera, ChannelKind::CameraRotation, seg).is_ok()
}

/// Push a semantic marker onto the global events lane. `category`: 0=Marker,
/// 1=Measurement, 2=Custom. A null label is treated as empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_event(
    handle: TimelineHandle,
    time: f32,
    label: *const c_char,
    category: u32,
) {
    let label = unsafe { cstr_or_empty(label) };
    handle_mut!(handle).push_event(EventSegment {
        time,
        label,
        target: None,
        category: EventCategory::from(category),
    });
}

// Lifecycle: spawn/despawn on a hand-built timeline. Spawn returns a
// sequence-owned SeqXxxId (as u64) for a later despawn and for channel inserts
// (with ref_kind = Seq) that animate the spawned entity. `time` is absolute.

/// Spawn an atom at `time`. `fade > 0` ramps opacity in. Returns the SeqAtomId.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_spawn_atom(
    handle: TimelineHandle,
    x: f32, y: f32, z: f32,
    r: f32, g: f32, b: f32, a: f32,
    radius: f32,
    time: f32,
    fade: f32,
) -> u64 {
    let atom = atom_template(x, y, z, r, g, b, a, radius);
    key_to_u64(handle_mut!(handle).spawn_atom(atom, time, fade_from_f32(fade)))
}

/// Trap analogue of [`atomdance_timeline_spawn_atom`]. `trap_kind`: 0=Static, 1=Dynamic.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_spawn_trap(
    handle: TimelineHandle,
    x: f32, y: f32, z: f32,
    trap_kind: u32,
    r: f32, g: f32, b: f32, a: f32,
    radius: f32,
    time: f32,
    fade: f32,
) -> u64 {
    let trap = trap_template(x, y, z, trap_kind, r, g, b, a, radius);
    key_to_u64(handle_mut!(handle).spawn_trap(trap, time, fade_from_f32(fade)))
}

/// Spawn a rectangle shape at `time`. See [`atomdance_timeline_spawn_atom`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_spawn_shape_rect(
    handle: TimelineHandle,
    min_x: f32, min_y: f32, max_x: f32, max_y: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32,
    time: f32,
    fade: f32,
) -> u64 {
    let shape = rect_template(
        min_x, min_y, max_x, max_y,
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width,
    );
    key_to_u64(handle_mut!(handle).spawn_shape(shape, time, fade_from_f32(fade)))
}

/// Spawn a circle shape at `time`. See [`atomdance_timeline_spawn_atom`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_spawn_shape_circle(
    handle: TimelineHandle,
    cx: f32, cy: f32, radius: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32,
    time: f32,
    fade: f32,
) -> u64 {
    let shape = circle_template(
        cx, cy, radius,
        fill_r, fill_g, fill_b, fill_a,
        stroke_r, stroke_g, stroke_b, stroke_a,
        stroke_width,
    );
    key_to_u64(handle_mut!(handle).spawn_shape(shape, time, fade_from_f32(fade)))
}

/// Spawn a copy of atom `source_id` from scene `source` at `time`: its
/// position, style, label and visibility. `role != 0` gives it that role (a
/// role id of the scene the timeline plays on). Returns the SeqAtomId, or 0
/// with `InvalidId` if `source_id` is stale.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_spawn_atom_from(
    handle: TimelineHandle,
    source: SceneHandle,
    source_id: u64,
    role: u64,
    time: f32,
    fade: f32,
) -> u64 {
    let Some(atom) = (unsafe { template_atom(source, source_id, role) }) else { return 0 };
    key_to_u64(handle_mut!(handle).spawn_atom(atom, time, fade_from_f32(fade)))
}

/// Trap analogue of [`atomdance_timeline_spawn_atom_from`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_spawn_trap_from(
    handle: TimelineHandle,
    source: SceneHandle,
    source_id: u64,
    time: f32,
    fade: f32,
) -> u64 {
    let Some(trap) = (unsafe { template_trap(source, source_id) }) else { return 0 };
    key_to_u64(handle_mut!(handle).spawn_trap(trap, time, fade_from_f32(fade)))
}

/// Shape analogue of [`atomdance_timeline_spawn_atom_from`]: any shape kind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_spawn_shape_from(
    handle: TimelineHandle,
    source: SceneHandle,
    source_id: u64,
    time: f32,
    fade: f32,
) -> u64 {
    let Some(shape) = (unsafe { template_shape(source, source_id) }) else { return 0 };
    key_to_u64(handle_mut!(handle).spawn_shape(shape, time, fade_from_f32(fade)))
}

/// Despawn a spawned atom (`seq_id` from a spawn call) at `time`. `fade > 0`
/// ramps opacity out first. [`atomdance_timeline_despawn_atom_ref`] also takes
/// scene-owned atoms.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_despawn_atom(handle: TimelineHandle, seq_id: u64, time: f32, fade: f32) {
    handle_mut!(handle).despawn_atom(key::<SeqAtomId>(seq_id), time, fade_from_f32(fade));
}

/// Trap analogue of [`atomdance_timeline_despawn_atom`]. Fades intensity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_despawn_trap(handle: TimelineHandle, seq_id: u64, time: f32, fade: f32) {
    handle_mut!(handle).despawn_trap(key::<SeqTrapId>(seq_id), time, fade_from_f32(fade));
}

/// Shape analogue of [`atomdance_timeline_despawn_atom`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_despawn_shape(handle: TimelineHandle, seq_id: u64, time: f32, fade: f32) {
    handle_mut!(handle).despawn_shape(key::<SeqShapeId>(seq_id), time, fade_from_f32(fade));
}

/// Make an atom go away at `time`, whatever its origin. `kind` 1: a spawn
/// handle, which no longer exists past `time`. `kind` 0: a scene atom id, which
/// is hidden instead and stays in the base frame. `fade > 0` ramps opacity out
/// first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_despawn_atom_ref(handle: TimelineHandle, kind: u32, id: u64, time: f32, fade: f32) {
    handle_mut!(handle).despawn_atom(atom_ref_from_ffi(kind, id), time, fade_from_f32(fade));
}

/// Trap analogue of [`atomdance_timeline_despawn_atom_ref`]. Fades intensity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_despawn_trap_ref(handle: TimelineHandle, kind: u32, id: u64, time: f32, fade: f32) {
    handle_mut!(handle).despawn_trap(trap_ref_from_ffi(kind, id), time, fade_from_f32(fade));
}

/// Shape analogue of [`atomdance_timeline_despawn_atom_ref`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_despawn_shape_ref(handle: TimelineHandle, kind: u32, id: u64, time: f32, fade: f32) {
    handle_mut!(handle).despawn_shape(shape_ref_from_ffi(kind, id), time, fade_from_f32(fade));
}

// Queries

/// Total duration of the timeline (latest end across every track and event).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_total_duration(handle: TimelineHandle) -> f32 {
    handle_ref!(handle).total_duration
}

/// Latest end of a single track. `track_kind` as in [`atomdance_timeline_move`]
/// plus 2=shape, 3=camera, 4=events.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_track_duration(
    handle: TimelineHandle,
    track_kind: u32,
    ref_kind: u32,
    id: u64,
) -> f64 {
    handle_ref!(handle).duration_of(track_id_from_ffi(track_kind, ref_kind, id))
}

/// Number of segments on a track overlapping the half-open window `[from, to)`,
/// across all channels — the count side of `ops_in`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_timeline_ops_count(
    handle: TimelineHandle,
    track_kind: u32,
    ref_kind: u32,
    id: u64,
    from: f64,
    to: f64,
) -> u32 {
    handle_ref!(handle).ops_in(track_id_from_ffi(track_kind, ref_kind, id), from, to).len() as u32
}

// Playback

/// Append a hand-built timeline to the scene's session. Clones the timeline, so
/// the handle remains the caller's to destroy. Extends the schedule only; a
/// viewer or a seek shows it. Returns 1 (always succeeds — no compile step).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_append_timeline(
    scene_handle: SceneHandle,
    timeline_handle: TimelineHandle,
) -> u32 {
    let timeline = handle_ref!(timeline_handle).clone();
    let mut scene = scene_lock!(scene_handle);
    scene.append_timeline(timeline);
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_timeline_handle_is_a_no_op() {
        let null = std::ptr::null_mut();
        unsafe {
            assert_eq!(atomdance_timeline_ops_count(null, 0, 0, 0, 0.0, 1.0), 0);
            assert_eq!(atomdance_timeline_spawn_atom(null, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.5, 0.0, 0.0), 0);
            assert_eq!(atomdance_scene_append_timeline(std::ptr::null_mut(), null), 0);
            // A null handle is reported, so wrappers can tell it from an overlap.
            crate::error::atomdance_last_error_clear();
            assert!(!atomdance_timeline_move(null, 0, 0, 1, 0.0, 1.0, 1.0, 0.0, 0.0, 0, std::ptr::null(), 0));
            assert_eq!(crate::error::atomdance_last_status(), crate::error::AtomDanceStatus::InvalidHandle as i32);
        }
    }

    // Exercise the FFI translation layer (TrackId/profile decode, overlap
    // rejection, queries). Playback itself is covered by the scene crate.
    #[test]
    fn build_query_and_reject_overlap() {
        let tl = atomdance_timeline_new();
        let atom = 1u64; // any non-null key; not resolved until playback

        unsafe {
            // A 1s constant-jerk move on the atom's Motion channel (+10 x).
            assert!(atomdance_timeline_move(
                tl, 0, 0, atom, 0.0, 1.0, 10.0, 0.0, 0.0,
                0, std::ptr::null(), 0,
            ));
            // Overlapping the same channel is rejected; a later, disjoint one is fine.
            // A stale status from an earlier call doesn't survive the insert.
            crate::error::set_last_error(crate::error::AtomDanceStatus::InvalidArg, "stale");
            assert!(!atomdance_timeline_move(
                tl, 0, 0, atom, 0.5, 1.0, 5.0, 0.0, 0.0,
                0, std::ptr::null(), 0,
            ));
            assert_eq!(crate::error::atomdance_last_status(), crate::error::AtomDanceStatus::Ok as i32);
            assert!(atomdance_timeline_move(
                tl, 0, 0, atom, 1.0, 1.0, -10.0, 0.0, 0.0,
                0, std::ptr::null(), 0,
            ));
            // A colour change is an independent channel — no overlap with Motion.
            assert!(atomdance_timeline_color(
                tl, 0, atom, 0.0, 0.5, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0,
            ));

            assert!((atomdance_timeline_total_duration(tl) - 2.0).abs() < 1e-6);
            assert!((atomdance_timeline_track_duration(tl, 0, 0, atom) - 2.0).abs() < 1e-6);
            // Two motion segments + one colour overlap the [0, 2) window.
            assert_eq!(atomdance_timeline_ops_count(tl, 0, 0, atom, 0.0, 2.0), 3);

            atomdance_timeline_destroy(tl);
        }
    }
}
