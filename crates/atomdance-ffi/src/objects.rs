// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! First-class standard-object FFI — stored `Axis` / `ScaleBar` / `Grid` objects
//! that own derived shapes and re-render on edit (the `atomdance_helpers_*`
//! functions still exist for one-shot baked shapes). IDs cross as `u64`.

use std::os::raw::c_char;

use atomdance_scene::helpers::{AxisStyle, ScaleBarStyle, WaypointStyle};
use atomdance_scene::*;
use glam::Vec3;

use crate::common::{
    checked, key, key_to_u64, opt_cstr, scene_lock, SceneHandle,
};

fn decimals_from_i32(v: i32) -> Option<u8> {
    (v >= 0).then(|| v.min(255) as u8)
}

// Axis

/// Create a stored [`Axis`](atomdance_scene::Axis) anchored at its bottom-left
/// `origin`. `kind`: 0 horizontal, 1 vertical, 2 L. `relative` makes the origin
/// read `0`. `label_decimals < 0` auto-picks. Returns the new `AxisId` as `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_axis_create(
    handle: SceneHandle,
    origin_x: f32, origin_y: f32,
    kind: u32,
    width: f32, height: f32,
    major_spacing: f32,
    relative: bool,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
    stroke_width: f32, tick_length: f32, tick_side: f32,
    label_decimals: i32,
    layer: u32,
) -> u64 {
    let color = Color::rgba(color_r, color_g, color_b, color_a);
    let style = AxisStyle {
        color,
        stroke_width,
        tick_length,
        tick_side,
        label_color: color,
        label_decimals: decimals_from_i32(label_decimals),
        layer: Layer::from(layer),
    };
    let mut scene = scene_lock!(handle);
    let axis = Axis::new(
        &mut scene,
        Vec3::new(origin_x, origin_y, 0.0),
        AxisKind::from(kind),
        width,
        height,
        major_spacing,
        relative,
        style,
    );
    key_to_u64(scene.add_axis(axis))
}

/// Remove an axis and its backing shapes. Returns whether one was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_axis_remove(handle: SceneHandle, id: u64) -> bool {
    checked!(scene_lock!(handle).remove_axis(key(id)), "axis_remove")
}

/// Number of stored axes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_axis_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).axis_count() as u32
}

/// Set an axis's line + label colour and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_axis_set_color(
    handle: SceneHandle, id: u64, r: f32, g: f32, b: f32, a: f32,
) -> bool {
    let c = Color::rgba(r, g, b, a);
    checked!(scene_lock!(handle).edit_axis(key(id), |x| {
        x.style.color = c;
        x.style.label_color = c;
    }), "axis_set_color")
}

/// Set an axis's major tick spacing (world units) and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_axis_set_spacing(handle: SceneHandle, id: u64, spacing: f32) -> bool {
    checked!(scene_lock!(handle).edit_axis(key(id), |x| x.major_spacing = spacing.max(1e-3)), "axis_set_spacing")
}

// Scale bar

/// Create a stored [`ScaleBar`](atomdance_scene::ScaleBar) centred at
/// `(center_x, center_y, center_z)`, horizontal, of total `length`. The bar
/// and caps use `color`, the numeric label `label_color`. Returns its id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scale_bar_create(
    handle: SceneHandle,
    center_x: f32, center_y: f32, center_z: f32,
    length: f32,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
    stroke_width: f32, cap_length: f32,
    label_r: f32, label_g: f32, label_b: f32, label_a: f32,
    label_offset: f32,
    layer: u32,
) -> u64 {
    let style = ScaleBarStyle {
        color: Color::rgba(color_r, color_g, color_b, color_a),
        stroke_width,
        cap_length,
        label_color: Color::rgba(label_r, label_g, label_b, label_a),
        label_offset,
        layer: Layer::from(layer),
    };
    let mut scene = scene_lock!(handle);
    let bar = ScaleBar::new(&mut scene, Vec3::new(center_x, center_y, center_z), length, style);
    key_to_u64(scene.add_scale_bar(bar))
}

/// Remove a scale bar and its backing shapes. Returns whether one was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scale_bar_remove(handle: SceneHandle, id: u64) -> bool {
    checked!(scene_lock!(handle).remove_scale_bar(key(id)), "scale_bar_remove")
}

/// Number of stored scale bars.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scale_bar_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).scale_bar_count() as u32
}

/// Set a scale bar's bar + label colour and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scale_bar_set_color(
    handle: SceneHandle, id: u64, r: f32, g: f32, b: f32, a: f32,
) -> bool {
    let c = Color::rgba(r, g, b, a);
    checked!(scene_lock!(handle).edit_scale_bar(key(id), |x| {
        x.style.color = c;
        x.style.label_color = c;
    }), "scale_bar_set_color")
}

/// Set a scale bar's length (world units) and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scale_bar_set_length(handle: SceneHandle, id: u64, length: f32) -> bool {
    checked!(scene_lock!(handle).edit_scale_bar(key(id), |x| x.length = length.max(1e-3)), "scale_bar_set_length")
}

// Grid

/// Create a stored [`Grid`](atomdance_scene::Grid) of overlay lines from
/// bottom-left `origin`, `cols`×`rows` cells of side `spacing`. Returns its id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_grid_create(
    handle: SceneHandle,
    origin_x: f32, origin_y: f32, origin_z: f32,
    cols: u32, rows: u32,
    spacing: f32,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
    stroke_width: f32,
) -> u64 {
    let stroke = Stroke::new(Color::rgba(color_r, color_g, color_b, color_a), stroke_width);
    let mut scene = scene_lock!(handle);
    let grid = Grid::new(
        &mut scene,
        Vec3::new(origin_x, origin_y, origin_z),
        (cols as usize).max(1),
        (rows as usize).max(1),
        spacing,
        stroke,
    );
    key_to_u64(scene.add_grid(grid))
}

/// Remove a grid and its backing shapes. Returns whether one was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_grid_remove(handle: SceneHandle, id: u64) -> bool {
    checked!(scene_lock!(handle).remove_grid(key(id)), "grid_remove")
}

/// Number of stored grids.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_grid_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).grid_count() as u32
}

/// Set a grid's line colour and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_grid_set_color(
    handle: SceneHandle, id: u64, r: f32, g: f32, b: f32, a: f32,
) -> bool {
    checked!(scene_lock!(handle).edit_grid(key(id), |x| x.stroke.color = Color::rgba(r, g, b, a)), "grid_set_color")
}

// Waypoint

/// Create a stored [`Waypoint`](atomdance_scene::Waypoint) at `(x, y)` — a small
/// dot with an optional text label. `label` may be null or empty (a bare dot);
/// `show_label` draws the label text beside the dot. Returns its id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_create(
    handle: SceneHandle,
    x: f32, y: f32,
    label: *const c_char,
    show_label: bool,
    color_r: f32, color_g: f32, color_b: f32, color_a: f32,
    radius: f32,
    layer: u32,
) -> u64 {
    let label = unsafe { opt_cstr(label) }.filter(|s| !s.is_empty());
    let color = Color::rgba(color_r, color_g, color_b, color_a);
    let mut scene = scene_lock!(handle);
    let mut wp = Waypoint::new(&mut scene, Vec3::new(x, y, 0.0), label);
    wp.show_label = show_label;
    wp.style = WaypointStyle {
        color,
        radius: radius.max(1e-4),
        label_color: color,
        layer: Layer::from(layer),
        ..WaypointStyle::default()
    };
    wp.regenerate(&mut scene);
    key_to_u64(scene.add_waypoint(wp))
}

/// Remove a waypoint and its backing shapes. Returns whether one was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_remove(handle: SceneHandle, id: u64) -> bool {
    checked!(scene_lock!(handle).remove_waypoint(key(id)), "waypoint_remove")
}

/// Number of stored waypoints.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).waypoint_count() as u32
}

/// Move a waypoint to `(x, y)` and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_set_position(handle: SceneHandle, id: u64, x: f32, y: f32) -> bool {
    checked!(scene_lock!(handle).edit_waypoint(key(id), |w| {
        w.position.x = x;
        w.position.y = y;
    }), "waypoint_set_position")
}

/// Set a waypoint's label (null or empty clears it) and whether it is drawn;
/// re-renders.
/// Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_set_label(
    handle: SceneHandle, id: u64, label: *const c_char, show_label: bool,
) -> bool {
    let label = unsafe { opt_cstr(label) }.filter(|s| !s.is_empty());
    checked!(scene_lock!(handle).edit_waypoint(key(id), |w| {
        w.label = label.clone();
        w.show_label = show_label;
    }), "waypoint_set_label")
}

/// Set a waypoint's dot + label colour and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_set_color(
    handle: SceneHandle, id: u64, r: f32, g: f32, b: f32, a: f32,
) -> bool {
    let c = Color::rgba(r, g, b, a);
    checked!(scene_lock!(handle).edit_waypoint(key(id), |w| {
        w.style.color = c;
        w.style.label_color = c;
    }), "waypoint_set_color")
}

/// Set a waypoint's dot radius (world units) and re-render. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_set_radius(handle: SceneHandle, id: u64, radius: f32) -> bool {
    checked!(scene_lock!(handle).edit_waypoint(key(id), |w| w.style.radius = radius.max(1e-4)), "waypoint_set_radius")
}

/// Set a waypoint's marker shape (`MarkerShape as u32`) and re-render. Unknown
/// values fall back to `Circle`. Returns validity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_waypoint_set_shape(handle: SceneHandle, id: u64, shape: u32) -> bool {
    checked!(scene_lock!(handle).edit_waypoint(key(id), |w| {
        w.style.shape = atomdance_scene::MarkerShape::from(shape)
    }), "waypoint_set_shape")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{atomdance_last_status, AtomDanceStatus};
    use crate::scene::{atomdance_scene_destroy, atomdance_scene_new};

    #[test]
    fn stale_object_id_sets_invalid_id() {
        let h = atomdance_scene_new();
        unsafe {
            let id = atomdance_grid_create(h, 0.0, 0.0, 0.0, 4, 4, 1.0, 1.0, 1.0, 1.0, 1.0, 0.05);
            assert!(atomdance_grid_set_color(h, id, 1.0, 0.0, 0.0, 1.0));
            assert_eq!(atomdance_last_status(), AtomDanceStatus::Ok as i32);
            assert!(atomdance_grid_remove(h, id));
            // The id is stale now: the call still returns false, and the status says why.
            assert!(!atomdance_grid_set_color(h, id, 1.0, 0.0, 0.0, 1.0));
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
            assert!(!atomdance_grid_remove(h, id));
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn scale_bar_keeps_z_and_label_colour() {
        let h = atomdance_scene_new();
        unsafe {
            atomdance_scale_bar_create(
                h, 0.0, 0.0, 2.0, 10.0, 1.0, 1.0, 1.0, 1.0, 0.05, 0.25, 1.0, 0.0, 0.0, 1.0, 0.45, 3,
            );
            let scene = (*h).scene.lock().unwrap();
            let text = scene.shapes().find_map(|(_, s)| match &s.kind {
                ShapeKind::Text { position, .. } => Some((*position, s.style.fill)),
                _ => None,
            });
            let (pos, fill) = text.expect("scale bar label");
            assert_eq!(pos.z, 2.0);
            assert_eq!(fill, Some(Color::rgba(1.0, 0.0, 0.0, 1.0)));
            drop(scene);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn empty_waypoint_label_clears_it() {
        let h = atomdance_scene_new();
        unsafe {
            let id = atomdance_waypoint_create(h, 0.0, 0.0, c"A".as_ptr(), true, 1.0, 1.0, 1.0, 1.0, 0.1, 1);
            assert!(atomdance_waypoint_set_label(h, id, c"".as_ptr(), true));
            assert_eq!((*h).scene.lock().unwrap().waypoint(key(id)).unwrap().label, None);
            let bare = atomdance_waypoint_create(h, 0.0, 0.0, c"".as_ptr(), true, 1.0, 1.0, 1.0, 1.0, 0.1, 1);
            assert_eq!((*h).scene.lock().unwrap().waypoint(key(bare)).unwrap().label, None);
            atomdance_scene_destroy(h);
        }
    }
}
