// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! First-class `Group` FFI — build an ensemble of entities that move together,
//! edit its membership, move it (members ride via carry), and forward tweezer
//! commands to its members.
//!
//! A member crosses the ABI as a (kind, id) pair: `kind` 0 = atom, 1 = trap,
//! 2 = group. A member list is two parallel arrays — `member_kinds` and
//! `member_ids` — of length `count`.

use atomdance_scene::*;
use glam::Vec3;

use crate::common::{checked, key, key_to_u64, scene_lock, slice, u64_to_member, SceneHandle};
use crate::error::{set_last_error, AtomDanceStatus};

// Record why a group call did nothing and return `ret`.
fn fail<T>(status: AtomDanceStatus, msg: &str, ret: T) -> T {
    set_last_error(status, msg);
    ret
}

// Rebuild a `Vec<GroupMember>` from the parallel (kind, id) arrays.
unsafe fn read_members(kinds: *const u32, ids: *const u64, count: u32) -> Vec<GroupMember> {
    let kinds = unsafe { slice(kinds, count as usize) };
    let ids = unsafe { slice(ids, count as usize) };
    kinds.iter().zip(ids).map(|(&k, &i)| u64_to_member(k, i)).collect()
}

/// Create a group over the given members, anchored to the first. Returns the new
/// `GroupId` as `u64`, or `0` with status `InvalidArg` if the member list is
/// empty or `InvalidId` if any member is unknown.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_create_group(
    scene_handle: SceneHandle,
    member_kinds: *const u32, member_ids: *const u64, count: u32,
) -> u64 { unsafe {
    let members = read_members(member_kinds, member_ids, count);
    let mut scene = scene_lock!(scene_handle);
    if members.is_empty() {
        return fail(AtomDanceStatus::InvalidArg, "create_group: no members", 0);
    }
    if !members.iter().all(|&m| scene.member_exists(m)) {
        return fail(AtomDanceStatus::InvalidId, "create_group: unknown member", 0);
    }
    scene.create_group(members).map(key_to_u64).unwrap_or(0)
}}

/// Add a member (kind, id) to the group. Returns whether it was added. An
/// unknown group or member sets `InvalidId`, a member that would form a cycle
/// `InvalidArg`; adding an existing member is a no-op with status `Ok`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_to_group(
    scene_handle: SceneHandle, id: u64, member_kind: u32, member_id: u64,
) -> bool { unsafe {
    let (gid, member) = (key(id), u64_to_member(member_kind, member_id));
    let mut scene = scene_lock!(scene_handle);
    let Some(group) = scene.group(gid) else {
        return fail(AtomDanceStatus::InvalidId, "add_to_group: unknown group", false);
    };
    if group.members.contains(&member) {
        return false;
    }
    if !scene.member_exists(member) {
        return fail(AtomDanceStatus::InvalidId, "add_to_group: unknown member", false);
    }
    // The group and member exist and it is not a duplicate, so only a cycle is left.
    scene.add_to_group(gid, member) || fail(AtomDanceStatus::InvalidArg, "add_to_group: member would form a cycle", false)
}}

/// Remove a member (kind, id) from the group. Returns whether anything changed.
/// An unknown group sets `InvalidId`; a member not in the group is a no-op with
/// status `Ok`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_from_group(
    scene_handle: SceneHandle, id: u64, member_kind: u32, member_id: u64,
) -> bool { unsafe {
    let gid = key(id);
    let mut scene = scene_lock!(scene_handle);
    if scene.group(gid).is_none() {
        return fail(AtomDanceStatus::InvalidId, "remove_from_group: unknown group", false);
    }
    scene.remove_from_group(gid, u64_to_member(member_kind, member_id))
}}

/// Re-anchor the group to `member` (the entity an editor marks with an ×).
/// Returns whether it did. An unknown group sets `InvalidId`, a member not in
/// the group `InvalidArg`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_group_anchor(
    scene_handle: SceneHandle, id: u64, member_kind: u32, member_id: u64,
) -> bool { unsafe {
    let gid = key(id);
    let mut scene = scene_lock!(scene_handle);
    if scene.group(gid).is_none() {
        return fail(AtomDanceStatus::InvalidId, "set_group_anchor: unknown group", false);
    }
    scene.set_group_anchor(gid, u64_to_member(member_kind, member_id))
        || fail(AtomDanceStatus::InvalidArg, "set_group_anchor: not a member of the group", false)
}}

/// Remove a group. Returns whether one was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_group(scene_handle: SceneHandle, id: u64) -> bool { unsafe {
    checked!(scene_lock!(scene_handle).remove_group(key(id)), "remove_group")
}}

/// Number of groups in the scene.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_group_count(scene_handle: SceneHandle) -> u32 { unsafe {
    scene_lock!(scene_handle).group_count() as u32
}}

/// Move the whole group by `(dx, dy, dz)` over `duration`, starting at the
/// cursor. Members ride the move. An unknown group sets `InvalidId`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_move_group_in(
    scene_handle: SceneHandle, id: u64, dx: f32, dy: f32, dz: f32, duration: f32,
) { unsafe {
    let mut scene = scene_lock!(scene_handle);
    if scene.group(key(id)).is_none() {
        return fail(AtomDanceStatus::InvalidId, "move_group_in: unknown group", ());
    }
    scene.move_group_in(key(id), Vec3::new(dx, dy, dz), duration);
}}

/// Turn on every tweezer in the group (each in place), with an optional fade.
/// An unknown group sets `InvalidId`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_group_turn_on_at(
    scene_handle: SceneHandle, id: u64, duration: f32,
) { unsafe {
    let mut scene = scene_lock!(scene_handle);
    if scene.group(key(id)).is_none() {
        return fail(AtomDanceStatus::InvalidId, "group_turn_on_at: unknown group", ());
    }
    scene.group_turn_on_at(key(id), duration);
}}

/// Turn off every tweezer in the group, with an optional fade.
/// An unknown group sets `InvalidId`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_group_turn_off_at(
    scene_handle: SceneHandle, id: u64, duration: f32,
) { unsafe {
    let mut scene = scene_lock!(scene_handle);
    if scene.group(key(id)).is_none() {
        return fail(AtomDanceStatus::InvalidId, "group_turn_off_at: unknown group", ());
    }
    scene.group_turn_off_at(key(id), duration);
}}

/// Smart-pickup on every tweezer in the group (each grabs an atom within `tol`).
/// An unknown group sets `InvalidId`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_group_pickup_at(
    scene_handle: SceneHandle, id: u64, tol: f32,
) { unsafe {
    let mut scene = scene_lock!(scene_handle);
    if scene.group(key(id)).is_none() {
        return fail(AtomDanceStatus::InvalidId, "group_pickup_at: unknown group", ());
    }
    scene.group_pickup_at(key(id), tol);
}}

/// Write the group anchor's current position into `out` (three `f32`s: x, y, z).
/// Returns whether the group exists; an unknown group sets `InvalidId`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_group_anchor_position(
    scene_handle: SceneHandle, id: u64, out: *mut f32,
) -> bool { unsafe {
    if out.is_null() {
        return false;
    }
    match scene_lock!(scene_handle).group_anchor_position(key(id)) {
        Some(p) => {
            std::slice::from_raw_parts_mut(out, 3).copy_from_slice(&[p.x, p.y, p.z]);
            true
        }
        None => fail(AtomDanceStatus::InvalidId, "group_anchor_position: unknown group", false),
    }
}}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{atomdance_last_status, AtomDanceStatus};
    use crate::scene::{atomdance_scene_add_atom, atomdance_scene_destroy, atomdance_scene_new};

    fn status() -> i32 { atomdance_last_status() }
    const OK: i32 = AtomDanceStatus::Ok as i32;
    const INVALID_ID: i32 = AtomDanceStatus::InvalidId as i32;
    const INVALID_ARG: i32 = AtomDanceStatus::InvalidArg as i32;

    #[test]
    fn membership_misuse_sets_a_status() {
        unsafe {
            let h = atomdance_scene_new();
            let a = atomdance_scene_add_atom(h, 0.0, 0.0, 0.0);
            let b = atomdance_scene_add_atom(h, 1.0, 0.0, 0.0);
            let stale = 0xDEAD_0000_0001;

            assert_eq!(atomdance_scene_create_group(h, std::ptr::null(), std::ptr::null(), 0), 0);
            assert_eq!(status(), INVALID_ARG);
            assert_eq!(atomdance_scene_create_group(h, [0].as_ptr(), [stale].as_ptr(), 1), 0);
            assert_eq!(status(), INVALID_ID);

            let g = atomdance_scene_create_group(h, [0].as_ptr(), [a].as_ptr(), 1);
            assert_ne!(g, 0);
            assert_eq!(status(), OK);
            let outer = atomdance_scene_create_group(h, [2].as_ptr(), [g].as_ptr(), 1);

            // Unknown group or member: InvalidId.
            assert!(!atomdance_scene_add_to_group(h, stale, 0, b));
            assert_eq!(status(), INVALID_ID);
            assert!(!atomdance_scene_add_to_group(h, g, 0, stale));
            assert_eq!(status(), INVALID_ID);
            // A cycle: InvalidArg.
            assert!(!atomdance_scene_add_to_group(h, g, 2, outer));
            assert_eq!(status(), INVALID_ARG);
            // A duplicate is a no-op, not an error.
            assert!(!atomdance_scene_add_to_group(h, g, 0, a));
            assert_eq!(status(), OK);

            // Removing a non-member is a no-op; an unknown group is not.
            assert!(!atomdance_scene_remove_from_group(h, g, 0, b));
            assert_eq!(status(), OK);
            assert!(!atomdance_scene_remove_from_group(h, stale, 0, a));
            assert_eq!(status(), INVALID_ID);

            // Anchoring to a non-member: InvalidArg.
            assert!(!atomdance_scene_set_group_anchor(h, g, 0, b));
            assert_eq!(status(), INVALID_ARG);
            assert!(!atomdance_scene_set_group_anchor(h, stale, 0, a));
            assert_eq!(status(), INVALID_ID);

            // Calls on a stale group.
            atomdance_scene_move_group_in(h, stale, 1.0, 0.0, 0.0, 1.0);
            assert_eq!(status(), INVALID_ID);
            atomdance_scene_group_turn_on_at(h, stale, 0.0);
            assert_eq!(status(), INVALID_ID);
            atomdance_scene_group_turn_off_at(h, stale, 0.0);
            assert_eq!(status(), INVALID_ID);
            atomdance_scene_group_pickup_at(h, stale, 0.1);
            assert_eq!(status(), INVALID_ID);
            let mut out = [0.0f32; 3];
            assert!(!atomdance_scene_group_anchor_position(h, stale, out.as_mut_ptr()));
            assert_eq!(status(), INVALID_ID);
            assert!(atomdance_scene_group_anchor_position(h, g, out.as_mut_ptr()));
            assert_eq!(status(), OK);
            atomdance_scene_destroy(h);
        }
    }
}
