// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Layout helpers — trap grids and trap arrays.

use atomdance_scene::helpers;
use atomdance_scene::*;

use crate::common::{key_to_u64, scene_lock, slice, write_out, xyz_points, SceneHandle};

// Helpers (trap grids)

/// Create a `cols × rows` grid of traps (kind `0`=static, `1`=dynamic). Writes
/// up to `out_ids_len` trap ids into `out_ids` (pass `0` / `null` to query the
/// count without writing). Returns the total number of traps created.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_helpers_create_trap_grid(
    handle: SceneHandle,
    cols: u32,
    rows: u32,
    spacing: f32,
    origin_x: f32,
    origin_y: f32,
    kind: u32,
    out_ids: *mut u64,
    out_ids_len: u32,
) -> u32 { unsafe {
    let k = TrapKind::from(kind);
    let mut scene = scene_lock!(handle);
    let ids = helpers::create_trap_grid(
        &mut scene,
        cols as usize, rows as usize,
        spacing,
        glam::Vec3::new(origin_x, origin_y, 0.0),
        k,
        TrapStyle::default(),
    );
    write_out(out_ids, out_ids_len, ids.iter().copied().map(key_to_u64));
    ids.len() as u32
}}

/// Create a trap array at arbitrary positions. `positions` is flat [x0,y0,z0,...].
/// Writes trap ids into `out_ids` (caller-allocated, must hold `num` u64s).
/// Returns number of traps created.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_helpers_create_trap_array(
    handle: SceneHandle,
    positions: *const f32,
    num: u32,
    kind: u32,
    out_ids: *mut u64,
) -> u32 { unsafe {
    let k = TrapKind::from(kind);
    let pts = xyz_points(positions, num);
    let mut scene = scene_lock!(handle);
    let ids = helpers::create_trap_array(&mut scene, &pts, k, TrapStyle::default());
    write_out(out_ids, num, ids.iter().copied().map(key_to_u64));
    ids.len() as u32
}}

/// Create a tensor-product trap grid (kind `0`=static, `1`=dynamic). Writes up
/// to `out_ids_len` trap ids (col-major) into `out_ids` — pass `0` / `null` to
/// query the count without writing. Returns the total number of traps created.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_helpers_create_trap_tensor_grid(
    handle: SceneHandle,
    x_positions: *const f32, num_x: u32,
    y_positions: *const f32, num_y: u32,
    x_intensities: *const f32,
    y_intensities: *const f32,
    kind: u32,
    out_ids: *mut u64,
    out_ids_len: u32,
) -> u32 { unsafe {
    let k = TrapKind::from(kind);
    let xs = slice(x_positions, num_x as usize);
    let ys = slice(y_positions, num_y as usize);
    let xi = slice(x_intensities, num_x as usize);
    let yi = slice(y_intensities, num_y as usize);
    let mut scene = scene_lock!(handle);
    let grid = helpers::create_trap_tensor_grid(
        &mut scene,
        xs, ys, xi, yi,
        k,
        TrapStyle::default(),
    );
    let ids = grid.iter().flatten().copied().map(key_to_u64);
    write_out(out_ids, out_ids_len, ids);
    grid.iter().map(Vec::len).sum::<usize>() as u32
}}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{atomdance_scene_destroy, atomdance_scene_new};
    use std::ptr;

    #[test]
    fn tensor_grid_accepts_null_position_arrays() {
        let h = atomdance_scene_new();
        let xs = [0.0f32, 1.0];
        unsafe {
            // Null axis: no traps, and no slice is built from the null pointer.
            let n = atomdance_helpers_create_trap_tensor_grid(
                h, xs.as_ptr(), 2, ptr::null(), 0, ptr::null(), ptr::null(), 0, ptr::null_mut(), 0,
            );
            assert_eq!(n, 0);
            let n = atomdance_helpers_create_trap_tensor_grid(
                h, ptr::null(), 3, xs.as_ptr(), 2, ptr::null(), ptr::null(), 0, ptr::null_mut(), 0,
            );
            assert_eq!(n, 0);
            atomdance_scene_destroy(h);
        }
    }
}
