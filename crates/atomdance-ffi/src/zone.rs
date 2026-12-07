// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! C-ABI for first-class [`Zone`] objects: create (grid or from traps), query,
//! re-edit (grid / color / role), and remove. Zone ids cross the boundary as
//! `u64` (the slotmap key), like every other entity handle.

use std::os::raw::c_char;
use std::ptr;

use atomdance_scene::{Color, TrapStyle, Zone, ZoneRole, ZoneStyle};
use glam::Vec2;

use crate::common::{
    checked, cstr_or_empty, key, key_to_u64, opt_cstr, scene_lock, slice, write_out,
    SceneHandle,
};

const INVALID: u64 = u64::MAX;

// Role encoding: 0 = none/clear, otherwise the `ZoneRole` value + 1 (so
// 1 = storage … 4 = loading). Unknown codes clear the role.
fn role_from_u32(v: u32) -> Option<ZoneRole> {
    (1..=ZoneRole::Loading as u32 + 1).contains(&v).then(|| ZoneRole::from(v - 1))
}

fn role_to_u32(r: Option<ZoneRole>) -> u32 {
    r.map_or(0, |r| r as u32 + 1)
}

// A null or empty label means "no label".
unsafe fn opt_label(label: *const c_char) -> Option<String> {
    unsafe { opt_cstr(label) }.filter(|s| !s.is_empty())
}

/// Create a zone with a `cols`×`rows` trap grid over the rectangle
/// `(min_x,min_y)`–`(max_x,max_y)`. `label` may be null. Returns the new
/// [`ZoneId`](atomdance_scene::ZoneId) as `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_create_grid(
    handle: SceneHandle,
    label: *const c_char,
    min_x: f32, min_y: f32,
    max_x: f32, max_y: f32,
    cols: u32, rows: u32,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
) -> u64 { unsafe {
    let name = opt_label(label);
    let style = ZoneStyle { color: Color::rgba(color_r, color_g, color_b, color_a), ..Default::default() };
    let mut scene = scene_lock!(handle);
    let zone = Zone::with_grid(
        &mut scene, name.as_deref(),
        Vec2::new(min_x, min_y), Vec2::new(max_x, max_y),
        style, cols as usize, rows as usize, TrapStyle::default(),
    );
    key_to_u64(scene.add_zone(zone))
}}

/// Create a zone wrapping existing traps (`trap_ids`, `n` of them). `label` may
/// be null. Returns the new zone id as `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_from_traps(
    handle: SceneHandle,
    label: *const c_char,
    trap_ids: *const u64,
    n: u32,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
) -> u64 { unsafe {
    if trap_ids.is_null() {
        return INVALID;
    }
    let name = opt_label(label);
    let ids: Vec<_> = slice(trap_ids, n as usize).iter().map(|&v| key(v)).collect();
    let style = ZoneStyle { color: Color::rgba(color_r, color_g, color_b, color_a), ..Default::default() };
    let mut scene = scene_lock!(handle);
    let zone = Zone::from_traps(&mut scene, name.as_deref(), &ids, style);
    key_to_u64(scene.add_zone(zone))
}}

/// Number of stored zones.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).zone_count() as u32
}

/// Remove a zone and its backing shapes. Member traps remain. Returns whether a
/// zone was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_remove(handle: SceneHandle, zone: u64) -> bool {
    checked!(scene_lock!(handle).remove_zone(key(zone)).is_some(), "zone_remove")
}

/// Rename the zone, updating its label shape. A null or empty name clears it.
/// The zone's traps are independent and are never changed by editing a zone.
/// Returns whether the id was valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_set_name(
    handle: SceneHandle,
    zone: u64,
    name: *const c_char,
) -> bool { unsafe {
    let name = cstr_or_empty(name);
    let mut scene = scene_lock!(handle);
    let ok = scene.edit_zone(key(zone), |z, s| z.set_name(s, &name)).is_some();
    checked!(ok, "zone_set_name");
    ok
}}

/// Write the zone's name into `out` (up to `max_len - 1` bytes + NUL). Returns
/// the number of bytes written; `0` if unnamed or the id is unknown.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_get_name(
    handle: SceneHandle,
    zone: u64,
    out: *mut c_char,
    max_len: u32,
) -> u32 { unsafe {
    if out.is_null() || max_len == 0 {
        return 0;
    }
    let scene = scene_lock!(handle);
    let Some(name) = scene.zone(key(zone)).and_then(|z| z.name()) else {
        ptr::write(out, 0);
        return 0;
    };
    let bytes = name.as_bytes();
    let n = bytes.len().min(max_len as usize - 1);
    ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, out, n);
    ptr::write(out.add(n), 0);
    n as u32
}}

/// Set the zone colour (area fill, stroke, and trap tint). Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_set_color(
    handle: SceneHandle,
    zone: u64,
    r: f32, g: f32, b: f32, a: f32,
) -> bool {
    let mut scene = scene_lock!(handle);
    let ok = scene.edit_zone(key(zone), |z, s| z.set_color(s, Color::rgba(r, g, b, a))).is_some();
    checked!(ok, "zone_set_color");
    ok
}

/// Set the zone's semantic role (see [`role_from_u32`]). Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_set_role(handle: SceneHandle, zone: u64, role: u32) -> bool {
    let mut scene = scene_lock!(handle);
    let ok = scene.edit_zone(key(zone), |z, _| z.set_role(role_from_u32(role))).is_some();
    checked!(ok, "zone_set_role");
    ok
}

/// Number of traps in a zone (`0` if the id is unknown).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_trap_count(handle: SceneHandle, zone: u64) -> u32 {
    scene_lock!(handle).zone(key(zone)).map_or(0, |z| z.trap_count() as u32)
}

/// The zone's grid columns (`0` if unknown / not grid-created).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_cols(handle: SceneHandle, zone: u64) -> u32 {
    scene_lock!(handle).zone(key(zone)).map_or(0, |z| z.cols() as u32)
}

/// The zone's grid rows (`0` if unknown).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_rows(handle: SceneHandle, zone: u64) -> u32 {
    scene_lock!(handle).zone(key(zone)).map_or(0, |z| z.rows() as u32)
}

/// The zone's role as a `u32` (see [`role_from_u32`]; `0` = none / unknown id).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_role(handle: SceneHandle, zone: u64) -> u32 {
    scene_lock!(handle).zone(key(zone)).map_or(0, |z| role_to_u32(z.role()))
}

/// Write the ids of visible atoms inside the zone's padded area into `out_ids`
/// (up to `max_count`). Returns the count written; `0` for an unknown zone id.
/// The first-class analogue of `atomdance_scene_atoms_inside_rect`.
///
/// # Safety
/// `out_ids` must be null or point to space for at least `max_count` `u64`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_zone_atoms_inside(
    handle: SceneHandle,
    zone: u64,
    out_ids: *mut u64,
    max_count: u32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    let Some(z) = scene.zone(key(zone)) else { return 0 };
    let ids = z.atoms_inside(&scene);
    write_out(out_ids, max_count, ids.into_iter().map(key_to_u64))
}}
