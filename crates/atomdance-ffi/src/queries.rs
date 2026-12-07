// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Hit-testing, validation, selection, and per-entity label styling.

use std::os::raw::c_char;
use std::ptr;

use atomdance_scene::*;

use crate::error::{clear_last_error, set_last_error, AtomDanceStatus};
use crate::common::{
    key, key_to_u64, opt_cstr, scene_lock, write_out,
    SceneHandle,
};

/// Write `(id1, id2, distance)` pairs into three parallel caller buffers.
/// Returns the count written to the id buffers.
unsafe fn write_pairs<K: slotmap::Key>(
    pairs: &[(K, K, f32)], out_id1: *mut u64, out_id2: *mut u64, out_distances: *mut f32, cap: u32,
) -> u32 { unsafe {
    write_out(out_id2, cap, pairs.iter().map(|p| key_to_u64(p.1)));
    write_out(out_distances, cap, pairs.iter().map(|p| p.2));
    write_out(out_id1, cap, pairs.iter().map(|p| key_to_u64(p.0)))
}}

// Hit-testing and spatial queries

/// Pick entities near (world_x, world_y) within radius.
/// out_types: 0=Trap, 1=Atom, 2=Shape.
/// Returns number of hits written (up to max_count).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_pick(
    handle: SceneHandle,
    world_x: f32, world_y: f32, radius: f32,
    out_types: *mut u32, out_ids: *mut u64, out_distances: *mut f32,
    max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let hits = scene.pick(glam::Vec2::new(world_x, world_y), radius);
    let (types, ids): (Vec<u32>, Vec<u64>) = hits
        .iter()
        .map(|h| match h.entity {
            EntityRef::Trap(id) => (0, key_to_u64(id)),
            EntityRef::Atom(id) => (1, key_to_u64(id)),
            EntityRef::Shape(id) => (2, key_to_u64(id)),
        })
        .unzip();
    write_out(out_types, max_count, types);
    write_out(out_distances, max_count, hits.iter().map(|h| h.distance));
    write_out(out_ids, max_count, ids)
}}

/// Convert screen coordinates to world coordinates.
/// Returns 1 on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_screen_to_world(
    handle: SceneHandle,
    screen_x: f32, screen_y: f32, vp_w: f32, vp_h: f32,
    out_x: *mut f32, out_y: *mut f32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let w = scene.screen_to_world(screen_x, screen_y, vp_w, vp_h);
    if !out_x.is_null() { ptr::write(out_x, w.x); }
    if !out_y.is_null() { ptr::write(out_y, w.y); }
    1
}}

// Validation

/// Find overlapping atom pairs. Returns count written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_overlapping_atoms(
    handle: SceneHandle, tolerance: f32,
    out_id1: *mut u64, out_id2: *mut u64, out_distances: *mut f32,
    max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let pairs = scene.overlapping_atoms(tolerance);
    write_pairs(&pairs, out_id1, out_id2, out_distances, max_count)
}}

/// Find overlapping trap pairs. Returns count written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_overlapping_traps(
    handle: SceneHandle, tolerance: f32,
    out_id1: *mut u64, out_id2: *mut u64, out_distances: *mut f32,
    max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let pairs = scene.overlapping_traps(tolerance);
    write_pairs(&pairs, out_id1, out_id2, out_distances, max_count)
}}

/// Find atoms outside a rectangle. Returns count written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_atoms_outside_rect(
    handle: SceneHandle,
    min_x: f32, min_y: f32, max_x: f32, max_y: f32,
    out_ids: *mut u64, max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let ids = scene.atoms_outside_rect(glam::Vec2::new(min_x, min_y), glam::Vec2::new(max_x, max_y));
    write_out(out_ids, max_count, ids.into_iter().map(key_to_u64))
}}

/// Find atoms inside a rectangle (edges inclusive). Returns count written.
/// The wrapper `Zone.atoms_inside` calls this with the zone's padded bounds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_atoms_inside_rect(
    handle: SceneHandle,
    min_x: f32, min_y: f32, max_x: f32, max_y: f32,
    out_ids: *mut u64, max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let ids = scene.atoms_inside_rect(glam::Vec2::new(min_x, min_y), glam::Vec2::new(max_x, max_y));
    write_out(out_ids, max_count, ids.into_iter().map(key_to_u64))
}}

/// Find traps outside a rectangle. Returns count written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_traps_outside_rect(
    handle: SceneHandle,
    min_x: f32, min_y: f32, max_x: f32, max_y: f32,
    out_ids: *mut u64, max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let ids = scene.traps_outside_rect(glam::Vec2::new(min_x, min_y), glam::Vec2::new(max_x, max_y));
    write_out(out_ids, max_count, ids.into_iter().map(key_to_u64))
}}

// Selection

/// Select an entity. entity_type: 0=Trap, 1=Atom.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_select(
    handle: SceneHandle, entity_type: u32, id: u64,
) {
    let mut scene = scene_lock!(handle);
    match entity_type {
        0 => scene.select_trap(key(id)),
        1 => scene.select_atom(key(id)),
        _ => {}
    }
}

/// Deselect an entity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_deselect(
    handle: SceneHandle, entity_type: u32, id: u64,
) {
    let mut scene = scene_lock!(handle);
    match entity_type {
        0 => scene.deselect_trap(key(id)),
        1 => scene.deselect_atom(key(id)),
        _ => {}
    }
}

/// Toggle selection of an entity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_toggle_select(
    handle: SceneHandle, entity_type: u32, id: u64,
) {
    let mut scene = scene_lock!(handle);
    match entity_type {
        0 => scene.toggle_select_trap(key(id)),
        1 => scene.toggle_select_atom(key(id)),
        _ => {}
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_clear_selection(handle: SceneHandle) {
    scene_lock!(handle).clear_selection();
}

/// Returns 1 if selected, 0 otherwise.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_is_selected(
    handle: SceneHandle, entity_type: u32, id: u64,
) -> u32 {
    let scene = scene_lock!(handle);
    let sel = match entity_type {
        0 => scene.is_trap_selected(key(id)),
        1 => scene.is_atom_selected(key(id)),
        _ => false,
    };
    sel as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_selection_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).selection_count() as u32
}

/// Number of binding conflicts at the current cursor — atoms grabbed while
/// already held (the later binding won). Recomputed each tick; lets a wrapper
/// warn. Returns the conflicted atom ids via [`atomdance_scene_get_binding_conflicts`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_binding_conflict_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).binding_conflicts().len() as u32
}

/// Fill `out_atoms` with the conflicted atom ids (up to `max_count`). Returns the count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_binding_conflicts(
    handle: SceneHandle, out_atoms: *mut u64, max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let conflicts = scene.binding_conflicts();
    write_out(out_atoms, max_count, conflicts.iter().map(|c| key_to_u64(c.atom)))
}}

/// Fill out_types (0=Trap, 1=Atom) and out_ids. Returns count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_selected(
    handle: SceneHandle,
    out_types: *mut u32, out_ids: *mut u64, max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let (types, ids): (Vec<u32>, Vec<u64>) = scene
        .selection()
        .iter()
        .map(|e| match e {
            SelectableEntity::Trap(id) => (0, key_to_u64(*id)),
            SelectableEntity::Atom(id) => (1, key_to_u64(*id)),
        })
        .unzip();
    write_out(out_types, max_count, types);
    write_out(out_ids, max_count, ids)
}}

/// Set selection highlight style.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_selection_style(
    handle: SceneHandle,
    r: f32, g: f32, b: f32, a: f32,
    ring_width: f32, expansion: f32,
) {
    scene_lock!(handle).set_selection_style(SelectionStyle {
        color: Color::rgba(r, g, b, a),
        ring_width,
        dash: None,
        expansion,
    });
}

// Entity label styling

/// Set label on a trap with full styling. Pass null text to clear.
/// anchor: 0=Center, 1=TopLeft, 2=TopRight, 3=BottomLeft, 4=BottomRight.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_trap_label(
    handle: SceneHandle, id: u64,
    text: *const c_char,
    r: f32, g: f32, b: f32, a: f32,
    scale: f32, anchor: u32,
    offset_x: f32, offset_y: f32,
) { unsafe {
    let mut scene = scene_lock!(handle);
    if let Some(trap) = scene.trap_mut(key(id)) {
        clear_last_error();
        trap.style.label = opt_cstr(text).filter(|s| !s.is_empty()).map(|text| EntityLabel {
            text,
            color: Color::rgba(r, g, b, a),
            scale,
            anchor: Anchor::from(anchor),
            offset: [offset_x, offset_y],
        });
    } else {
        set_last_error(AtomDanceStatus::InvalidId, "set_trap_label: invalid entity id");
    }
}}

/// Set label on an atom with full styling. Pass null text to clear.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_atom_label(
    handle: SceneHandle, id: u64,
    text: *const c_char,
    r: f32, g: f32, b: f32, a: f32,
    scale: f32, anchor: u32,
    offset_x: f32, offset_y: f32,
) { unsafe {
    let mut scene = scene_lock!(handle);
    if let Some(atom) = scene.atom_mut(key(id)) {
        clear_last_error();
        atom.style.label = opt_cstr(text).filter(|s| !s.is_empty()).map(|text| EntityLabel {
            text,
            color: Color::rgba(r, g, b, a),
            scale,
            anchor: Anchor::from(anchor),
            offset: [offset_x, offset_y],
        });
    } else {
        set_last_error(AtomDanceStatus::InvalidId, "set_atom_label: invalid entity id");
    }
}}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{atomdance_scene_add_atom, atomdance_scene_destroy, atomdance_scene_new};
    use std::ptr::null_mut;

    #[test]
    fn null_output_buffers_write_nothing() {
        let h = atomdance_scene_new();
        unsafe {
            atomdance_scene_add_atom(h, 5.0, 5.0, 0.0);
            let n = atomdance_scene_atoms_outside_rect(h, 0.0, 0.0, 1.0, 1.0, null_mut(), 8);
            assert_eq!(n, 0);
            let n = atomdance_scene_pick(h, 5.0, 5.0, 1.0, null_mut(), null_mut(), null_mut(), 8);
            assert_eq!(n, 0);
            // Still counts with a real buffer.
            let mut ids = [0u64; 8];
            let n = atomdance_scene_atoms_outside_rect(h, 0.0, 0.0, 1.0, 1.0, ids.as_mut_ptr(), 8);
            assert_eq!(n, 1);
            atomdance_scene_destroy(h);
        }
    }
}
