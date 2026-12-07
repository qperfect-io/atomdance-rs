// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Per-property tween animations, camera control, simple queries, and the
//! length-scale setter/getter.

use std::ptr;

use atomdance_scene::*;

use crate::common::{checked, key, scene_lock, SceneHandle};
use crate::error::{set_last_error, AtomDanceStatus};

// Animation
//
// Position is physical: `move_*_in` appends a constant-jerk move pinned to the
// given duration. Easing applies only to colour/opacity/intensity/camera.

/// Move an atom to `(x, y, z)` over `duration` (physical constant-jerk move).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_move_atom_in(
    handle: SceneHandle,
    id: u64,
    x: f32,
    y: f32,
    z: f32,
    duration: f32,
) {
    checked!(
        scene_lock!(handle).move_atom_in(key(id), glam::Vec3::new(x, y, z), duration),
        "move_atom_in"
    );
}

/// Move a trap to `(x, y, z)` over `duration` (physical constant-jerk move).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_move_trap_in(
    handle: SceneHandle,
    id: u64,
    x: f32,
    y: f32,
    z: f32,
    duration: f32,
) {
    checked!(
        scene_lock!(handle).move_trap_in(key(id), glam::Vec3::new(x, y, z), duration),
        "move_trap_in"
    );
}

/// Easing: 0=Linear, 1=CubicInOut, 2=CubicIn, 3=CubicOut, 4=Step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_animate_atom_color(
    handle: SceneHandle,
    id: u64,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    duration: f32,
    easing: u32,
) {
    let t = Transition::new(duration, Easing::from(easing));
    checked!(
        scene_lock!(handle).animate_atom_color(key(id), Color::rgba(r, g, b, a), t),
        "animate_atom_color"
    );
}

/// Smoothly animate an atom's opacity. Easing: 0-4 (see animation easing).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_animate_atom_opacity(
    handle: SceneHandle,
    id: u64,
    opacity: f32,
    duration: f32,
    easing: u32,
) {
    let t = Transition::new(duration, Easing::from(easing));
    checked!(
        scene_lock!(handle).animate_atom_opacity(key(id), opacity, t),
        "animate_atom_opacity"
    );
}

/// Smoothly animate a trap's intensity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_animate_trap_intensity(
    handle: SceneHandle,
    id: u64,
    intensity: f32,
    duration: f32,
    easing: u32,
) {
    let t = Transition::new(duration, Easing::from(easing));
    checked!(
        scene_lock!(handle).animate_trap_intensity(key(id), intensity, t),
        "animate_trap_intensity"
    );
}

// Camera

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_camera_ortho(
    handle: SceneHandle,
    center_x: f32,
    center_y: f32,
    zoom: f32,
    rotation: f32,
) {
    scene_lock!(handle).set_camera(CameraMode::Orthographic {
        center: glam::Vec2::new(center_x, center_y),
        zoom,
        rotation,
    });
}

/// Set a 3D perspective camera looking from `eye` at `target`, with `up` the
/// screen's upward direction and `fov_y` the vertical field of view in radians.
///
/// Returns 1 on success. Returns 0 and records `InvalidArg` (camera unchanged)
/// if a value is not finite, `fov_y` is outside `(0, π)`, `eye` equals
/// `target`, or `up` is zero or parallel to the view direction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_camera_perspective(
    handle: SceneHandle,
    eye_x: f32, eye_y: f32, eye_z: f32,
    target_x: f32, target_y: f32, target_z: f32,
    up_x: f32, up_y: f32, up_z: f32,
    fov_y: f32,
) -> u32 {
    let eye = glam::Vec3::new(eye_x, eye_y, eye_z);
    let target = glam::Vec3::new(target_x, target_y, target_z);
    let up = glam::Vec3::new(up_x, up_y, up_z);
    let dir = target - eye;
    let finite = eye.is_finite() && target.is_finite() && up.is_finite() && fov_y.is_finite();
    let problem = if !finite {
        Some("values must be finite")
    } else if fov_y <= 0.0 || fov_y >= std::f32::consts::PI {
        Some("fov_y must be in (0, pi) radians")
    } else if dir.length_squared() == 0.0 {
        Some("eye and target must differ")
    } else if dir.cross(up).length() <= 1e-4 * dir.length() * up.length() {
        Some("up must be non-zero and not parallel to the view direction")
    } else {
        None
    };
    let mut scene = scene_lock!(handle);
    if let Some(msg) = problem {
        set_last_error(AtomDanceStatus::InvalidArg, format!("set_camera_perspective: {msg}"));
        return 0;
    }
    scene.set_camera(CameraMode::Perspective { eye, target, up, fov_y });
    1
}

/// Read the scene camera. Returns 0 for an orthographic camera, writing
/// `center_x, center_y, zoom, rotation` to `out_params[0..4]`, or 1 for a
/// perspective camera, writing `eye xyz, target xyz, up xyz, fov_y` to
/// `out_params[0..10]`. `out_params` must hold 10 floats, or be null to read
/// only the mode.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_camera(handle: SceneHandle, out_params: *mut f32) -> u32 {
    let (mode, params): (u32, Vec<f32>) = match scene_lock!(handle).camera().mode {
        CameraMode::Orthographic { center, zoom, rotation } => (0, vec![center.x, center.y, zoom, rotation]),
        CameraMode::Perspective { eye, target, up, fov_y } => {
            let mut p = Vec::with_capacity(10);
            p.extend(eye.to_array());
            p.extend(target.to_array());
            p.extend(up.to_array());
            p.push(fov_y);
            (1, p)
        }
    };
    if !out_params.is_null() {
        unsafe { ptr::copy_nonoverlapping(params.as_ptr(), out_params, params.len()) };
    }
    mode
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_fit_to_content(handle: SceneHandle, padding: f32) {
    scene_lock!(handle).fit_to_content(padding);
}

// Query

/// Advance the cursor by `dt` (time-scaled) scene time-units as a playback
/// step, firing crossed events. For host-driven loops; a viewer drives itself.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_advance(handle: SceneHandle, dt: f32) {
    scene_lock!(handle).advance(dt);
}

/// Smoothly animate the camera to a new center and/or zoom.
/// Pass `zoom <= 0` to keep current zoom. Easing: 0-4 (see animation easing).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_animate_camera(
    handle: SceneHandle,
    center_x: f32, center_y: f32,
    zoom: f32,
    duration: f32,
    easing: u32,
) {
    let t = Transition::new(duration, Easing::from(easing));
    let mut scene = scene_lock!(handle);
    scene.animate_camera_center(glam::Vec2::new(center_x, center_y), t);
    if zoom > 0.0 {
        scene.animate_camera_zoom(zoom, t);
    }
}

/// Enable or disable trajectory recording.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_trajectories(handle: SceneHandle, enabled: u32) {
    scene_lock!(handle).set_record_trajectories(enabled != 0);
}

/// Clear all recorded trajectories.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_clear_trajectories(handle: SceneHandle) {
    scene_lock!(handle).clear_trajectories();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_is_animating(handle: SceneHandle) -> u32 {
    scene_lock!(handle).is_animating() as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_atom_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).atom_count() as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_trap_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).trap_count() as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_shape_count(handle: SceneHandle) -> u32 {
    scene_lock!(handle).shape_count() as u32
}

// Length scale (micrometres per scene coordinate unit; drives axis /
// scale-bar label formatting in µm)

/// Set the scene's length scale in micrometres per scene coordinate unit. A
/// non-positive value clears it (labels then show raw scene-coordinate values).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_length_scale(
    handle: SceneHandle,
    micrometers_per_unit: f32,
) {
    scene_lock!(handle).set_length_scale(micrometers_per_unit);
}

/// The scene's length scale in micrometres per scene coordinate unit, or `0.0`
/// when none is set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_length_scale(handle: SceneHandle) -> f32 {
    scene_lock!(handle).length_scale_um().unwrap_or(0.0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_get_atom_position(
    handle: SceneHandle,
    id: u64,
    out_x: *mut f32,
    out_y: *mut f32,
    out_z: *mut f32,
) -> u32 { unsafe {
    let scene = scene_lock!(handle);
    if let Some(atom) = scene.atom(key(id)) {
        if !out_x.is_null() { ptr::write(out_x, atom.position.x); }
        if !out_y.is_null() { ptr::write(out_y, atom.position.y); }
        if !out_z.is_null() { ptr::write(out_z, atom.position.z); }
        1
    } else {
        0
    }
}}
