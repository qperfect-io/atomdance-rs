// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Read-only property getters, scene snapshots, binary (postcard) I/O, and
//! `Document` metadata / packaging.

use std::ffi::CStr;
use std::os::raw::c_char;
use std::ptr;

use atomdance_scene::*;

use crate::common::{
    boxed_out, bytes_arg, bytes_out, handle_arg, json_to_c_string, key, key_to_u64,
    opt_cstr, scene_lock, str_arg, string_out, write_out, SceneHandle,
};
use crate::error::{self, set_last_error, AtomDanceStatus};
use crate::sequence::SequenceHandle;

// Property getters

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_trap_position(
    handle: SceneHandle, id: u64,
    out_x: *mut f32, out_y: *mut f32, out_z: *mut f32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    if let Some(trap) = scene.trap(key(id)) {
        if !out_x.is_null() { ptr::write(out_x, trap.position.x); }
        if !out_y.is_null() { ptr::write(out_y, trap.position.y); }
        if !out_z.is_null() { ptr::write(out_z, trap.position.z); }
        1
    } else { 0 }
}}

/// Returns 0=Static, 1=Dynamic, 0xFFFF=not found.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_trap_kind(handle: SceneHandle, id: u64) -> u32 {
    let scene = scene_lock!(handle);
    match scene.trap(key(id)) {
        Some(trap) => trap.kind as u32,
        None => 0xFFFF,
    }
}

/// Returns 0=hidden, 1=visible, 0xFFFF=not found.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_trap_visible(handle: SceneHandle, id: u64) -> u32 {
    let scene = scene_lock!(handle);
    match scene.trap(key(id)) {
        Some(trap) => trap.visible as u32,
        None => 0xFFFF,
    }
}

/// Returns 0=hidden, 1=visible, 0xFFFF=not found.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_atom_visible(handle: SceneHandle, id: u64) -> u32 {
    let scene = scene_lock!(handle);
    match scene.atom(key(id)) {
        Some(atom) => atom.visible as u32,
        None => 0xFFFF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_atom_color(
    handle: SceneHandle, id: u64,
    out_r: *mut f32, out_g: *mut f32, out_b: *mut f32, out_a: *mut f32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    if let Some(atom) = scene.atom(key(id)) {
        // Resolve so callers get the displayed colour even when the atom uses
        // the theme default.
        let c = scene.resolve_atom_style(atom).color;
        if !out_r.is_null() { ptr::write(out_r, c.r); }
        if !out_g.is_null() { ptr::write(out_g, c.g); }
        if !out_b.is_null() { ptr::write(out_b, c.b); }
        if !out_a.is_null() { ptr::write(out_a, c.a); }
        1
    } else { 0 }
}}

/// An atom's displayed style as JSON: every [`ResolvedAtomStyle`] field, with
/// theme and role defaults filled in. Free with
/// [`crate::common::atomdance_string_free`]. Returns null and records
/// `InvalidId` if the atom does not exist.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_atom_style_json(handle: SceneHandle, id: u64) -> *mut c_char {
    let scene = scene_lock!(handle);
    let Some(atom) = scene.atom(key(id)) else {
        set_last_error(AtomDanceStatus::InvalidId, "atom_style_json: invalid entity id");
        return ptr::null_mut();
    };
    json_to_c_string(&scene.resolve_atom_style(atom), "atom_style_json")
}

/// A trap's displayed style as JSON: every [`ResolvedTrapStyle`] field, with
/// the theme's trap or tweezer defaults filled in. Free with
/// [`crate::common::atomdance_string_free`]. Returns null and records
/// `InvalidId` if the trap does not exist.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_trap_style_json(handle: SceneHandle, id: u64) -> *mut c_char {
    let scene = scene_lock!(handle);
    let Some(trap) = scene.trap(key(id)) else {
        set_last_error(AtomDanceStatus::InvalidId, "trap_style_json: invalid entity id");
        return ptr::null_mut();
    };
    json_to_c_string(&scene.resolve_trap_style(trap), "trap_style_json")
}

/// Fill `out_ids` with entity IDs. `kind`: 0=trap, 1=atom, 2=shape.
/// Returns number of IDs written (up to `max_count`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_entity_ids(
    handle: SceneHandle, kind: u32,
    out_ids: *mut u64, max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    match kind {
        0 => write_out(out_ids, max_count, scene.traps().map(|(id, _)| key_to_u64(id))),
        1 => write_out(out_ids, max_count, scene.atoms().map(|(id, _)| key_to_u64(id))),
        2 => write_out(out_ids, max_count, scene.shapes().map(|(id, _)| key_to_u64(id))),
        _ => 0,
    }
}}

/// Find nearest visible atom to (x, y). Returns 1 on success, 0 if no atoms.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_nearest_atom(
    handle: SceneHandle, x: f32, y: f32,
    out_id: *mut u64, out_dist_sq: *mut f32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    if let Some((id, dist_sq)) = scene.nearest_atom(glam::Vec2::new(x, y)) {
        if !out_id.is_null() { ptr::write(out_id, key_to_u64(id)); }
        if !out_dist_sq.is_null() { ptr::write(out_dist_sq, dist_sq); }
        1
    } else { 0 }
}}

// Snapshots

pub(crate) type SnapshotHandle = *mut Frame;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_create(handle: SceneHandle) -> SnapshotHandle {
    Box::into_raw(Box::new(scene_lock!(handle).snapshot()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_restore(handle: SceneHandle, snap: SnapshotHandle) {
    unsafe {
        if !snap.is_null() {
            scene_lock!(handle).restore(&*snap);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_clone(snap: SnapshotHandle) -> SnapshotHandle {
    unsafe {
        if snap.is_null() { return ptr::null_mut(); }
        Box::into_raw(Box::new((*snap).clone()))
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_destroy(snap: SnapshotHandle) {
    unsafe {
        if !snap.is_null() { drop(Box::from_raw(snap)); }
    }
}

/// Serialise a snapshot to a heap-allocated JSON string.
///
/// Pass `pretty != 0` for indented JSON. The caller must free the returned
/// pointer with [`crate::common::atomdance_string_free`]. Returns null on
/// failure (invalid snapshot handle or serialisation error) and sets the
/// last-error status.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_to_json(
    snap: SnapshotHandle,
    pretty: u32,
) -> *mut c_char {
    let Some(v) = (unsafe { handle_arg(snap, "atomdance_snapshot_to_json") }) else { return ptr::null_mut() };
    string_out(if pretty != 0 { v.to_json_pretty() } else { v.to_json() }, "atomdance_snapshot_to_json")
}

/// Parse a snapshot from a JSON string produced by
/// [`atomdance_snapshot_to_json`]. Returns a new snapshot handle (caller
/// destroys with [`atomdance_snapshot_destroy`]) or null on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_from_json(
    json: *const c_char,
) -> SnapshotHandle {
    let Some(s) = (unsafe { str_arg(json, "atomdance_snapshot_from_json") }) else { return ptr::null_mut() };
    boxed_out(Frame::from_json(s), "atomdance_snapshot_from_json")
}

/// Serialise a sequence to a heap-allocated JSON string.
///
/// Pass `pretty != 0` for indented JSON. The caller must free the returned
/// pointer with [`crate::common::atomdance_string_free`]. Returns null on
/// failure and sets the last-error status.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_to_json(
    seq: SequenceHandle,
    pretty: u32,
) -> *mut c_char {
    let Some(v) = (unsafe { handle_arg(seq, "atomdance_sequence_to_json") }) else { return ptr::null_mut() };
    string_out(if pretty != 0 { v.to_json_pretty() } else { v.to_json() }, "atomdance_sequence_to_json")
}

/// Parse a sequence from a JSON string. Returns a new sequence handle
/// (caller destroys with [`crate::sequence::atomdance_sequence_destroy`]) or
/// null on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_from_json(
    json: *const c_char,
) -> SequenceHandle {
    let Some(s) = (unsafe { str_arg(json, "atomdance_sequence_from_json") }) else { return ptr::null_mut() };
    boxed_out(Sequence::from_json(s), "atomdance_sequence_from_json")
}

// Binary (postcard) save/load.
//
// Byte buffers returned by the to_postcard entry points are heap-allocated
// via `Box<[u8]>`; callers must pass both `data` and `len` back to
// [`crate::common::atomdance_bytes_free`] unchanged to release the memory.

/// Serialise a snapshot to a compact binary buffer (postcard wire format).
///
/// On success writes the buffer pointer to `*out_data`, the length in bytes
/// to `*out_len`, and returns 1. On failure returns 0 and sets the last
/// error. Free the buffer with [`crate::common::atomdance_bytes_free`].
///
/// The postcard wire format is Rust-focused — use JSON for cross-language
/// persistence.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_to_postcard(
    snap: SnapshotHandle,
    out_data: *mut *mut u8,
    out_len: *mut usize,
) -> u32 {
    let Some(v) = (unsafe { handle_arg(snap, "atomdance_snapshot_to_postcard") }) else { return 0 };
    unsafe { bytes_out(|| v.to_postcard(), out_data, out_len, "atomdance_snapshot_to_postcard") }
}

/// Parse a snapshot from a postcard buffer produced by
/// [`atomdance_snapshot_to_postcard`]. Returns a new snapshot handle (caller
/// destroys with [`atomdance_snapshot_destroy`]) or null on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_snapshot_from_postcard(
    data: *const u8,
    len: usize,
) -> SnapshotHandle {
    let Some(bytes) = (unsafe { bytes_arg(data, len, "atomdance_snapshot_from_postcard") }) else { return ptr::null_mut() };
    boxed_out(Frame::from_postcard(bytes), "atomdance_snapshot_from_postcard")
}

/// Serialise a sequence to a compact binary buffer (postcard wire format).
/// Same ownership contract as [`atomdance_snapshot_to_postcard`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_to_postcard(
    seq: SequenceHandle,
    out_data: *mut *mut u8,
    out_len: *mut usize,
) -> u32 {
    let Some(v) = (unsafe { handle_arg(seq, "atomdance_sequence_to_postcard") }) else { return 0 };
    unsafe { bytes_out(|| v.to_postcard(), out_data, out_len, "atomdance_sequence_to_postcard") }
}

/// Parse a sequence from a postcard buffer. Returns a new sequence handle
/// (caller destroys with [`crate::sequence::atomdance_sequence_destroy`]) or
/// null on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_from_postcard(
    data: *const u8,
    len: usize,
) -> SequenceHandle {
    let Some(bytes) = (unsafe { bytes_arg(data, len, "atomdance_sequence_from_postcard") }) else { return ptr::null_mut() };
    boxed_out(Sequence::from_postcard(bytes), "atomdance_sequence_from_postcard")
}

// Documents.

pub(crate) type DocumentHandle = *mut atomdance_scene::Document;

/// Current on-disk document format version known to this build.
#[unsafe(no_mangle)]
pub extern "C" fn atomdance_document_format_version() -> u32 {
    atomdance_scene::DOCUMENT_FORMAT_VERSION
}

/// Capture `scene`'s serialisable state (base frame + timeline) as a new
/// document. Returns null if `scene` is null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_from_scene(scene: SceneHandle) -> DocumentHandle {
    if scene.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, "atomdance_document_from_scene: null scene");
        return ptr::null_mut();
    }
    let doc = scene_lock!(scene).to_document();
    Box::into_raw(Box::new(doc))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_destroy(doc: DocumentHandle) {
    unsafe {
        if !doc.is_null() { drop(Box::from_raw(doc)); }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_clone(doc: DocumentHandle) -> DocumentHandle {
    unsafe {
        if doc.is_null() { return ptr::null_mut(); }
        Box::into_raw(Box::new((*doc).clone()))
    }
}

/// Return a cloned copy of the document's base frame. Caller destroys with
/// [`atomdance_snapshot_destroy`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_get_frame(doc: DocumentHandle) -> SnapshotHandle {
    if doc.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, "atomdance_document_get_frame: null document");
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(unsafe { (*doc).frame.clone() }))
}

/// Load the document into `scene`, paused at t=0 — restores the base frame and
/// its timeline. Returns 1 on success, 0 on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_load_into_scene(
    doc: DocumentHandle,
    scene: SceneHandle,
) -> u32 {
    if doc.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, "atomdance_document_load_into_scene: null document");
        return 0;
    }
    let loaded = unsafe { (*doc).clone() };
    scene_lock!(scene).load_document(loaded);
    1
}

// The `field` index is part of the C ABI — wrappers hardcode these numbers.
// Only ever append new fields at the end; never renumber or reuse an index.
fn metadata_field_mut(md: &mut atomdance_scene::DocumentMetadata, field: u32) -> Option<&mut Option<String>> {
    match field {
        0 => Some(&mut md.title),
        1 => Some(&mut md.author),
        2 => Some(&mut md.length_unit),
        3 => Some(&mut md.created_at),
        4 => Some(&mut md.app_version),
        _ => None,
    }
}

fn metadata_field(md: &atomdance_scene::DocumentMetadata, field: u32) -> Option<&Option<String>> {
    match field {
        0 => Some(&md.title),
        1 => Some(&md.author),
        2 => Some(&md.length_unit),
        3 => Some(&md.created_at),
        4 => Some(&md.app_version),
        _ => None,
    }
}

/// Set a metadata string field.  `field` encodes:
/// `0=title`, `1=author`, `2=length_unit`, `3=created_at`, `4=app_version`.
/// Pass `value = null` to clear the field.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_set_metadata(
    doc: DocumentHandle,
    field: u32,
    value: *const c_char,
) -> u32 {
    if doc.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, "atomdance_document_set_metadata: null document");
        return 0;
    }
    let md = unsafe { &mut (*doc).metadata };
    let Some(slot) = metadata_field_mut(md, field) else {
        set_last_error(AtomDanceStatus::InvalidArg, "atomdance_document_set_metadata: unknown field");
        return 0;
    };
    if value.is_null() {
        *slot = None;
    } else {
        match unsafe { CStr::from_ptr(value) }.to_str() {
            Ok(s) => *slot = Some(s.to_owned()),
            Err(_) => {
                set_last_error(AtomDanceStatus::InvalidArg, "atomdance_document_set_metadata: value not UTF-8");
                return 0;
            }
        }
    }
    1
}

/// Read a metadata string field (see [`atomdance_document_set_metadata`] for
/// the `field` encoding).  Returns null if unset or on error; free
/// non-null results with [`crate::common::atomdance_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_get_metadata(
    doc: DocumentHandle,
    field: u32,
) -> *mut c_char {
    if doc.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, "atomdance_document_get_metadata: null document");
        return ptr::null_mut();
    }
    let md = unsafe { &(*doc).metadata };
    let Some(slot) = metadata_field(md, field) else {
        set_last_error(AtomDanceStatus::InvalidArg, "atomdance_document_get_metadata: unknown field");
        return ptr::null_mut();
    };
    match slot {
        Some(s) => match std::ffi::CString::new(s.as_str()) {
            Ok(cs) => cs.into_raw(),
            Err(_) => ptr::null_mut(),
        },
        None => ptr::null_mut(),
    }
}

/// Format version of the document (as loaded or defaulted). Returns 0 if null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_get_format_version(doc: DocumentHandle) -> u32 {
    if doc.is_null() { return 0; }
    unsafe { (*doc).metadata.format_version }
}

/// Serialise a document to JSON. Free with [`crate::common::atomdance_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_to_json(
    doc: DocumentHandle,
    pretty: u32,
) -> *mut c_char {
    let Some(v) = (unsafe { handle_arg(doc, "atomdance_document_to_json") }) else { return ptr::null_mut() };
    string_out(if pretty != 0 { v.to_json_pretty() } else { v.to_json() }, "atomdance_document_to_json")
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_from_json(
    json: *const c_char,
) -> DocumentHandle {
    let Some(s) = (unsafe { str_arg(json, "atomdance_document_from_json") }) else { return ptr::null_mut() };
    boxed_out(atomdance_scene::Document::from_json(s), "atomdance_document_from_json")
}

/// Serialise a document to a postcard buffer (`.adm` format). Same ownership
/// contract as [`atomdance_snapshot_to_postcard`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_to_postcard(
    doc: DocumentHandle,
    out_data: *mut *mut u8,
    out_len: *mut usize,
) -> u32 {
    let Some(v) = (unsafe { handle_arg(doc, "atomdance_document_to_postcard") }) else { return 0 };
    unsafe { bytes_out(|| v.to_postcard(), out_data, out_len, "atomdance_document_to_postcard") }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_document_from_postcard(
    data: *const u8,
    len: usize,
) -> DocumentHandle {
    let Some(bytes) = (unsafe { bytes_arg(data, len, "atomdance_document_from_postcard") }) else { return ptr::null_mut() };
    boxed_out(atomdance_scene::Document::from_postcard(bytes), "atomdance_document_from_postcard")
}

// Trajectory playback (simulator integration)

/// Play a trajectory document supplied as JSON (see
/// [`Trajectory`](atomdance_scene::trajectory::Trajectory)). Returns 1 on
/// success, 0 on failure (parse error or unsupported schema). Per-track
/// problems are not failures — they are skipped silently; use the Rust API for
/// the detailed report.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_play_trajectory_json(
    handle: SceneHandle,
    json: *const c_char,
) -> u32 {
    let Some(s) = (unsafe { str_arg(json, "play_trajectory_json") }) else { return 0 };
    match Trajectory::from_json(s) {
        Ok(doc) => unsafe { play_trajectory_inner(handle, &doc) },
        Err(e) => {
            set_last_error(AtomDanceStatus::InvalidArg, format!("play_trajectory_json: {e}"));
            0
        }
    }
}

/// Play a trajectory document supplied as a postcard buffer. Same contract as
/// [`atomdance_scene_play_trajectory_json`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_play_trajectory_postcard(
    handle: SceneHandle,
    data: *const u8,
    len: usize,
) -> u32 {
    let Some(bytes) = (unsafe { bytes_arg(data, len, "play_trajectory_postcard") }) else { return 0 };
    match Trajectory::from_postcard(bytes) {
        Ok(doc) => unsafe { play_trajectory_inner(handle, &doc) },
        Err(e) => {
            set_last_error(AtomDanceStatus::InvalidArg, format!("play_trajectory_postcard: {e}"));
            0
        }
    }
}

unsafe fn play_trajectory_inner(handle: SceneHandle, doc: &Trajectory) -> u32 {
    let mut scene = scene_lock!(handle);
    match scene.play_trajectory(doc) {
        Ok(_) => {
            error::clear_last_error();
            1
        }
        Err(e) => {
            set_last_error(AtomDanceStatus::InvalidArg, format!("play_trajectory: {e}"));
            0
        }
    }
}

// Time unit / scale

/// Set the scene's playback time scale (wall-seconds per scene time-unit).
/// Non-finite or non-positive values are ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_time_scale(handle: SceneHandle, scale: f32) {
    scene_lock!(handle).set_time_scale(scale);
}

/// The scene's playback time scale.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_time_scale(handle: SceneHandle) -> f32 {
    scene_lock!(handle).time_scale()
}

/// Set the scene's time unit: a display `label` (null/empty clears) and
/// `microseconds` per scene time-unit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_time_unit(
    handle: SceneHandle,
    label: *const c_char,
    microseconds: f32,
) {
    let mut scene = scene_lock!(handle);
    match unsafe { opt_cstr(label) } {
        Some(s) => scene.set_time_unit(s, microseconds),
        None => scene.clear_time_unit(),
    }
}

/// Write the scene's time-unit label into `out` (up to `max_len - 1` bytes plus
/// a NUL) and the microseconds-per-time-unit into `*out_us`. Returns the label
/// byte count (0 when no time unit is set).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_time_unit(
    handle: SceneHandle,
    out: *mut c_char,
    max_len: u32,
    out_us: *mut f32,
) -> u32 {
    let scene = scene_lock!(handle);
    let Some((label, us)) = scene.time_unit() else {
        if !out.is_null() && max_len > 0 {
            unsafe { ptr::write(out, 0) };
        }
        return 0;
    };
    if !out_us.is_null() {
        unsafe { ptr::write(out_us, us) };
    }
    if out.is_null() || max_len == 0 {
        return 0;
    }
    let bytes = label.as_bytes();
    let n = bytes.len().min(max_len as usize - 1);
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, out, n);
        ptr::write(out.add(n), 0);
    }
    n as u32
}

// Timeline events

/// Encoded form of a [`FiredEvent`](atomdance_scene::FiredEvent) for the
/// wrappers. `target_entity`: -1 none, 0 atom, 1 trap, 2 shape. `target_ref`:
/// 0 scene, 1 sequence-owned. `target_id` is the entity's `u64` key.
#[derive(serde::Serialize)]
struct FiredEventJson {
    time: f32,
    label: String,
    category: u32,
    target_entity: i32,
    target_ref: u32,
    target_id: u64,
}

fn encode_target(target: Option<AnyRef>) -> (i32, u32, u64) {
    match target {
        None => (-1, 0, 0),
        Some(AnyRef::Atom(AtomRef::Scene(id))) => (0, 0, key_to_u64(id)),
        Some(AnyRef::Atom(AtomRef::Seq(id))) => (0, 1, key_to_u64(id)),
        Some(AnyRef::Trap(TrapRef::Scene(id))) => (1, 0, key_to_u64(id)),
        Some(AnyRef::Trap(TrapRef::Seq(id))) => (1, 1, key_to_u64(id)),
        Some(AnyRef::Shape(ShapeRef::Scene(id))) => (2, 0, key_to_u64(id)),
        Some(AnyRef::Shape(ShapeRef::Seq(id))) => (2, 1, key_to_u64(id)),
    }
}

/// Drain the events crossed since the last call, as a heap-allocated JSON
/// array of objects (see [`FiredEventJson`]). The array is empty (`"[]"`) when
/// nothing fired. Free the returned pointer with
/// [`crate::common::atomdance_string_free`]; returns null only on an internal
/// serialisation error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_drain_events(handle: SceneHandle) -> *mut c_char {
    let events: Vec<FiredEventJson> = {
        let mut scene = scene_lock!(handle);
        scene
            .drain_timeline_events()
            .into_iter()
            .map(|e| {
                let (target_entity, target_ref, target_id) = encode_target(e.target);
                FiredEventJson {
                    time: e.time,
                    label: e.label,
                    category: e.category as u32,
                    target_entity,
                    target_ref,
                    target_id,
                }
            })
            .collect()
    };
    json_to_c_string(&events, "drain_events")
}
