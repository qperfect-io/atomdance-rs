// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Granular style builders for atoms, traps, and AOD spots.
//!
//! Build a style by setting only the fields you want, then apply it. Replaces
//! the long positional-float setters: unset fields are left untouched on the
//! entity (changing one field no longer clobbers the others), and new fields
//! are added as setters without breaking the ABI.
//!
//! Lifecycle: `*_style_new` → `*_style_set_*` → `apply_*_style` → `*_style_free`.

use std::os::raw::c_char;

use atomdance_scene::{AtomStyle, Border, Color, MarkerShape, Role, TrapStyle};

use crate::common::{checked, cstr_or_empty, key, key_to_u64, scene_lock, SceneHandle};
use crate::error::{set_last_error, AtomDanceStatus};

// Atom style builder

/// Create an empty atom-style builder (all fields unset → theme-driven).
/// Free with [`atomdance_atom_style_free`].
#[unsafe(no_mangle)]
pub extern "C" fn atomdance_atom_style_new() -> *mut AtomStyle {
    Box::into_raw(Box::new(AtomStyle::default()))
}

/// Free an atom-style builder.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_atom_style_free(b: *mut AtomStyle) {
    unsafe {
        if !b.is_null() {
            drop(Box::from_raw(b));
        }
    }
}

// Scalar setters. Each sets one `Option<f32>` field; unset fields stay
// theme-driven. Names map directly to the AtomStyle field.
macro_rules! atom_setter {
    ($name:ident, $field:ident) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(b: *mut AtomStyle, v: f32) {
            unsafe { if let Some(s) = b.as_mut() { s.$field = Some(v); } }
        }
    };
}

atom_setter!(atomdance_atom_style_set_radius, radius);
atom_setter!(atomdance_atom_style_set_opacity, opacity);
atom_setter!(atomdance_atom_style_set_glow, glow);
atom_setter!(atomdance_atom_style_set_glow_radius, glow_radius);
atom_setter!(atomdance_atom_style_set_glow_core, glow_core);
atom_setter!(atomdance_atom_style_set_emission, emission);

/// Atom fill colour (RGBA, 0..1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_atom_style_set_color(b: *mut AtomStyle, r: f32, g: f32, bl: f32, a: f32) {
    unsafe { if let Some(s) = b.as_mut() { s.color = Some(Color::rgba(r, g, bl, a)); } }
}

/// Atom marker shape (see `MarkerShape`: 0=Circle, 1=Square, 2=Diamond, 3=Cross, 4=Ring).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_atom_style_set_shape(b: *mut AtomStyle, shape: u32) {
    unsafe { if let Some(s) = b.as_mut() { s.shape = Some(MarkerShape::from(shape)); } }
}

/// Atom border colour + width. Width ≤ 0 clears the border.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_atom_style_set_border(b: *mut AtomStyle, r: f32, g: f32, bl: f32, a: f32, width: f32) {
    unsafe {
        if let Some(s) = b.as_mut() {
            s.border = if width > 0.0 { Some(Border::new(Color::rgba(r, g, bl, a), width)) } else { None };
        }
    }
}

/// Apply the built style to an atom, overriding only the fields that were set.
/// Returns 1 on success, 0 if the atom id is invalid (sets `InvalidId`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_apply_atom_style(handle: SceneHandle, id: u64, b: *const AtomStyle) -> u32 {
    unsafe {
        let Some(src) = b.as_ref() else { return 0; };
        let mut scene = scene_lock!(handle);
        let Some(atom) = scene.atom_mut(key(id)) else {
            set_last_error(AtomDanceStatus::InvalidId, "apply_atom_style: invalid atom id");
            return 0;
        };
        let d = &mut atom.style;
        if src.color.is_some() { d.color = src.color; }
        if src.radius.is_some() { d.radius = src.radius; }
        if src.shape.is_some() { d.shape = src.shape; }
        if src.opacity.is_some() { d.opacity = src.opacity; }
        if src.border.is_some() { d.border = src.border; }
        if src.glow.is_some() { d.glow = src.glow; }
        if src.glow_radius.is_some() { d.glow_radius = src.glow_radius; }
        if src.glow_core.is_some() { d.glow_core = src.glow_core; }
        if src.emission.is_some() { d.emission = src.emission; }
        1
    }
}

// Roles: named atom styles

/// Add a role (a named atom style) built with the atom-style builder; `style`
/// may be null for a role that sets nothing yet. Atoms given the role take the
/// fields it sets unless they override them. Returns the role id.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_add_role(handle: SceneHandle, name: *const c_char, style: *const AtomStyle) -> u64 {
    unsafe {
        let name = cstr_or_empty(name);
        let style = style.as_ref().cloned().unwrap_or_default();
        key_to_u64(scene_lock!(handle).add_role(Role::new(name, style)))
    }
}

/// Replace a role's style (fields left unset in the builder fall back to the
/// theme). Returns 1 on success, 0 if the role id is invalid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_role_style(handle: SceneHandle, id: u64, style: *const AtomStyle) -> u32 {
    unsafe {
        let style = style.as_ref().cloned().unwrap_or_default();
        if scene_lock!(handle).edit_role(key(id), |r| r.style = style) {
            1
        } else {
            set_last_error(AtomDanceStatus::InvalidId, "set_role_style: invalid role id");
            0
        }
    }
}

/// Remove a role; its atoms fall back to their own style and the theme.
/// Returns 1 if a role was removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_remove_role(handle: SceneHandle, id: u64) -> u32 {
    unsafe { checked!(scene_lock!(handle).remove_role(key(id)), "remove_role") as u32 }
}

/// Number of roles in the scene.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_role_count(handle: SceneHandle) -> u32 {
    unsafe { scene_lock!(handle).role_count() as u32 }
}

/// Give an atom a role (`role = 0` clears it). Returns 1 on success, 0 if the
/// atom or role id is invalid (sets `InvalidId`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_set_atom_role(handle: SceneHandle, atom: u64, role: u64) -> u32 {
    unsafe {
        let role = (role != 0).then(|| key(role));
        if scene_lock!(handle).set_atom_role(key(atom), role) {
            1
        } else {
            set_last_error(AtomDanceStatus::InvalidId, "set_atom_role: invalid atom or role id");
            0
        }
    }
}

// Trap style builder

/// Create an empty trap-style builder (all fields unset → theme-driven).
/// Free with [`atomdance_trap_style_free`].
#[unsafe(no_mangle)]
pub extern "C" fn atomdance_trap_style_new() -> *mut TrapStyle {
    Box::into_raw(Box::new(TrapStyle::default()))
}

/// Free a trap-style builder.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_trap_style_free(b: *mut TrapStyle) {
    unsafe {
        if !b.is_null() {
            drop(Box::from_raw(b));
        }
    }
}

macro_rules! trap_setter {
    ($name:ident, $field:ident) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(b: *mut TrapStyle, v: f32) {
            unsafe { if let Some(s) = b.as_mut() { s.$field = Some(v); } }
        }
    };
}

trap_setter!(atomdance_trap_style_set_radius, radius);
trap_setter!(atomdance_trap_style_set_opacity, opacity);
trap_setter!(atomdance_trap_style_set_stroke_width, stroke_width);
trap_setter!(atomdance_trap_style_set_glow, glow);
trap_setter!(atomdance_trap_style_set_glow_radius, glow_radius);
trap_setter!(atomdance_trap_style_set_glow_core, glow_core);

/// Trap colour (RGBA, 0..1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_trap_style_set_color(b: *mut TrapStyle, r: f32, g: f32, bl: f32, a: f32) {
    unsafe { if let Some(s) = b.as_mut() { s.color = Some(Color::rgba(r, g, bl, a)); } }
}

/// Trap marker shape (see `MarkerShape`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_trap_style_set_shape(b: *mut TrapStyle, shape: u32) {
    unsafe { if let Some(s) = b.as_mut() { s.shape = Some(MarkerShape::from(shape)); } }
}

/// Apply the built style to a trap, overriding only the fields that were set.
/// Returns 1 on success, 0 if the trap id is invalid (sets `InvalidId`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_apply_trap_style(handle: SceneHandle, id: u64, b: *const TrapStyle) -> u32 {
    unsafe {
        let Some(src) = b.as_ref() else { return 0; };
        let mut scene = scene_lock!(handle);
        let Some(trap) = scene.trap_mut(key(id)) else {
            set_last_error(AtomDanceStatus::InvalidId, "apply_trap_style: invalid trap id");
            return 0;
        };
        merge_trap_style(&mut trap.style, src);
        1
    }
}

/// Apply the built style to an AOD's spots, overriding only the fields that
/// were set. Returns 1 on success, 0 if the AOD id is invalid (sets `InvalidId`).
///
/// Spots are drawn as dynamic tweezers, so they take a [`TrapStyle`] — build it
/// with `atomdance_trap_style_new` and the same setters used for traps.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_scene_apply_aod_style(handle: SceneHandle, id: u64, b: *const TrapStyle) -> u32 {
    unsafe {
        let Some(src) = b.as_ref() else { return 0; };
        let mut scene = scene_lock!(handle);
        if !scene.edit_aod(key(id), |a| merge_trap_style(&mut a.style, src)) {
            set_last_error(AtomDanceStatus::InvalidId, "apply_aod_style: invalid aod id");
            return 0;
        }
        1
    }
}

/// Copy the set fields of `src` onto `dst`, leaving unset ones theme-driven.
fn merge_trap_style(dst: &mut TrapStyle, src: &TrapStyle) {
    if src.color.is_some() { dst.color = src.color; }
    if src.radius.is_some() { dst.radius = src.radius; }
    if src.shape.is_some() { dst.shape = src.shape; }
    if src.opacity.is_some() { dst.opacity = src.opacity; }
    if src.stroke_width.is_some() { dst.stroke_width = src.stroke_width; }
    if src.glow.is_some() { dst.glow = src.glow; }
    if src.glow_radius.is_some() { dst.glow_radius = src.glow_radius; }
    if src.glow_core.is_some() { dst.glow_core = src.glow_core; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aod::atomdance_scene_add_aod;
    use crate::scene::{atomdance_scene_destroy, atomdance_scene_new};

    #[test]
    fn removing_a_stale_role_sets_invalid_id() {
        use crate::error::{atomdance_last_status, AtomDanceStatus};
        unsafe {
            let h = atomdance_scene_new();
            let role = atomdance_scene_add_role(h, c"gate".as_ptr(), std::ptr::null());
            assert_eq!(atomdance_scene_remove_role(h, role), 1);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::Ok as i32);
            assert_eq!(atomdance_scene_remove_role(h, role), 0);
            assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
            atomdance_scene_destroy(h);
        }
    }

    #[test]
    fn aod_style_sets_spot_geometry_and_keeps_unset_fields_theme_driven() {
        unsafe {
            let h = atomdance_scene_new();
            let tones = [0.0f32, 2.0];
            // color_a < 0 → colour stays theme-driven.
            let aod = atomdance_scene_add_aod(
                h, 0.0, 0.0, 0.0,
                tones.as_ptr(), 2, tones.as_ptr(), 1,
                0.0, 0.0, 0.0, -1.0,
            );

            let b = atomdance_trap_style_new();
            atomdance_trap_style_set_radius(b, 0.9);
            atomdance_trap_style_set_shape(b, 1);
            assert_eq!(atomdance_scene_apply_aod_style(h, aod, b), 1);
            // A stale id reports InvalidId rather than silently doing nothing.
            assert_eq!(atomdance_scene_apply_aod_style(h, u64::MAX, b), 0);
            atomdance_trap_style_free(b);

            let scene = (*h).scene.lock().unwrap();
            let style = &scene.aod(crate::common::key(aod)).unwrap().style;
            assert_eq!(style.radius, Some(0.9));
            assert_eq!(style.shape, Some(MarkerShape::from(1)));
            assert!(style.color.is_none(), "unset fields stay theme-driven");
            drop(scene);

            atomdance_scene_destroy(h);
        }
    }
}
