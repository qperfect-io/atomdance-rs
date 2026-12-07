// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! First-class `Gate` FFI — define gate *types* (the machine's gate set) and
//! fire them on groups of traps, either as timeline events on a sequence or as
//! Animate-mode ops at the cursor.
//!
//! A fire targets one or more *groups* (each group = the traps lit by one
//! simultaneous gate instance — one for a 1-qubit gate, a pair for a 2-qubit
//! gate). The group-of-groups crosses the ABI as a flat `u64` trap-id array plus
//! a per-group length array: `groups_flat` concatenates every group's ids and
//! `group_lens[i]` is the length of group `i`.
//!
//! The `*_members` variants also name atoms: `kinds_flat` runs parallel to
//! `groups_flat` and tags each id, `0` = atom, `1` = trap (the group-member
//! encoding).

use atomdance_scene::*;
use std::os::raw::c_char;

use crate::common::{checked, cstr_or_empty, handle_mut, key, key_to_u64, scene_lock, slice, SceneHandle};
use crate::sequence::SequenceHandle;

// Rebuild the groups from the flat id array + per-group lengths. `kinds` tags
// each id (0 = atom, 1 = trap); null means every member is a trap.
unsafe fn read_groups(kinds: *const u32, flat: *const u64, lens: *const u32, num_groups: u32) -> Vec<Vec<GateTarget>> {
    if flat.is_null() {
        return Vec::new();
    }
    let lens = unsafe { slice(lens, num_groups as usize) };
    let total: usize = lens.iter().map(|&l| l as usize).sum();
    let ids = unsafe { slice(flat, total) };
    let kinds = (!kinds.is_null()).then(|| unsafe { slice(kinds, total) });
    let member = |i: usize| match kinds.map_or(1, |k| k[i]) {
        0 => GateTarget::Atom(key(ids[i])),
        _ => GateTarget::Trap(key(ids[i])),
    };
    let mut groups = Vec::with_capacity(num_groups as usize);
    let mut off = 0usize;
    for &l in lens {
        let l = l as usize;
        groups.push((off..off + l).map(member).collect());
        off += l;
    }
    groups
}

// `0` is the no-zone sentinel (a live slotmap key is never 0).
fn opt_zone(zone_id: u64) -> Option<ZoneId> {
    (zone_id != 0).then(|| key(zone_id))
}

/// Define a gate type (e.g. `"CZ"`) with a dashed-overlay colour. Returns the
/// new `GateId` as `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_gate(
    scene_handle: SceneHandle,
    name: *const c_char,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
) -> u64 { unsafe {
    let name = cstr_or_empty(name);
    let style = GateStyle { color: Color::rgba(color_r, color_g, color_b, color_a), ..GateStyle::default() };
    let mut scene = scene_lock!(scene_handle);
    key_to_u64(scene.add_gate(Gate::styled(name, style)))
}}

/// Remove a gate type. Returns whether one was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_gate(scene_handle: SceneHandle, id: u64) -> bool { unsafe {
    checked!(scene_lock!(scene_handle).remove_gate(key(id)), "remove_gate")
}}

/// Number of gate types in the scene.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_gate_count(scene_handle: SceneHandle) -> u32 { unsafe {
    scene_lock!(scene_handle).gate_count() as u32
}}

/// Rename a gate type.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_gate_set_name(
    scene_handle: SceneHandle, id: u64, name: *const c_char,
) -> bool { unsafe {
    let name = cstr_or_empty(name);
    checked!(scene_lock!(scene_handle).edit_gate(key(id), |g| g.name = name.clone()), "gate_set_name")
}}

/// Set a gate's overlay colour.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_gate_set_color(
    scene_handle: SceneHandle, id: u64,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
) -> bool { unsafe {
    let c = Color::rgba(color_r, color_g, color_b, color_a);
    checked!(scene_lock!(scene_handle).edit_gate(key(id), |g| g.style.color = c), "gate_set_color")
}}

/// Set how every gate's outline moves while it fires (`kind` is a
/// `GateAnimation`; `amplitude` a fraction of the outline's size). Gates with
/// their own override keep it. Changes the active theme.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_gate_animation(
    scene_handle: SceneHandle, kind: u32, amplitude: f32,
) { unsafe {
    scene_lock!(scene_handle).set_gate_animation(GateAnimation::from(kind), amplitude);
}}

/// Override one gate's animation. `kind = 0xFFFFFFFF` and a negative
/// `amplitude` each fall back to the theme.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_gate_set_animation(
    scene_handle: SceneHandle, id: u64, kind: u32, amplitude: f32,
) -> bool { unsafe {
    let kind = (kind != u32::MAX).then(|| GateAnimation::from(kind));
    let amplitude = (amplitude >= 0.0).then_some(amplitude);
    checked!(scene_lock!(scene_handle).edit_gate(key(id), |g| {
        g.style.animation = kind;
        g.style.animation_amplitude = amplitude;
    }), "gate_set_animation")
}}

/// Fire a gate at the cursor (Animate-mode op) on the given groups, optionally
/// illuminating `zone_id` (`0` = none).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_fire_gate_at(
    scene_handle: SceneHandle, id: u64,
    groups_flat: *const u64, group_lens: *const u32, num_groups: u32,
    zone_id: u64, duration: f32,
) { unsafe {
    let groups = read_groups(std::ptr::null(), groups_flat, group_lens, num_groups);
    scene_lock!(scene_handle).fire_gate_at(key(id), groups, opt_zone(zone_id), duration);
}}

/// Fire a gate on a sequence's timeline over `duration`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_gate(
    handle: SequenceHandle, id: u64,
    groups_flat: *const u64, group_lens: *const u32, num_groups: u32,
    duration: f32,
) { unsafe {
    let groups = read_groups(std::ptr::null(), groups_flat, group_lens, num_groups);
    handle_mut!(handle).gate(key(id), groups, duration);
}}

/// Fire a gate on a sequence's timeline, illuminating `zone_id` for the duration.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_gate_in_zone(
    handle: SequenceHandle, id: u64,
    groups_flat: *const u64, group_lens: *const u32, num_groups: u32,
    zone_id: u64, duration: f32,
) { unsafe {
    let groups = read_groups(std::ptr::null(), groups_flat, group_lens, num_groups);
    handle_mut!(handle).gate_in_zone(key(id), groups, key(zone_id), duration);
}}

/// [`atomdance_scene_fire_gate_at`] with members that can be atoms:
/// `kinds_flat[i]` tags `groups_flat[i]` (`0` = atom, `1` = trap).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_fire_gate_members_at(
    scene_handle: SceneHandle, id: u64,
    kinds_flat: *const u32, groups_flat: *const u64, group_lens: *const u32, num_groups: u32,
    zone_id: u64, duration: f32,
) { unsafe {
    let groups = read_groups(kinds_flat, groups_flat, group_lens, num_groups);
    scene_lock!(scene_handle).fire_gate_at(key(id), groups, opt_zone(zone_id), duration);
}}

/// [`atomdance_sequence_gate`] with members that can be atoms:
/// `kinds_flat[i]` tags `groups_flat[i]` (`0` = atom, `1` = trap).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_gate_members(
    handle: SequenceHandle, id: u64,
    kinds_flat: *const u32, groups_flat: *const u64, group_lens: *const u32, num_groups: u32,
    duration: f32,
) { unsafe {
    let groups = read_groups(kinds_flat, groups_flat, group_lens, num_groups);
    handle_mut!(handle).gate(key(id), groups, duration);
}}

/// [`atomdance_sequence_gate_in_zone`] with members that can be atoms:
/// `kinds_flat[i]` tags `groups_flat[i]` (`0` = atom, `1` = trap).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_sequence_gate_members_in_zone(
    handle: SequenceHandle, id: u64,
    kinds_flat: *const u32, groups_flat: *const u64, group_lens: *const u32, num_groups: u32,
    zone_id: u64, duration: f32,
) { unsafe {
    let groups = read_groups(kinds_flat, groups_flat, group_lens, num_groups);
    handle_mut!(handle).gate_in_zone(key(id), groups, key(zone_id), duration);
}}
