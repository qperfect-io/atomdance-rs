// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Shared handle types, ID conversions, and miscellaneous helpers used
//! across every FFI submodule.

use std::ffi::CStr;
use std::os::raw::c_char;
use std::ptr;
use std::sync::{Arc, Mutex};

use atomdance_scene::sequence::{STA_MIN_JERK, STA_SMOOTH_7};
use atomdance_scene::{CjBudget, Curve, Profile};
use atomdance_scene::*;
use slotmap::KeyData;

use crate::error::{self, set_last_error, AtomDanceStatus};

// Handle types

/// Thread-safe wrapper so the scene can be shared with the viewer window.
///
/// `DrawMode` is derived from the scene's active theme — read it via
/// `scene.draw_mode()`.
pub(crate) struct SharedScene {
    pub(crate) scene: Arc<Mutex<Scene>>,
}

/// Opaque scene pointer.
pub(crate) type SceneHandle = *mut SharedScene;

// Caller arrays and strings

/// Borrow a caller's array of `n` elements; null or `n == 0` gives an empty
/// slice (`from_raw_parts` is undefined on null even for length 0).
///
/// # Safety
/// `ptr` must be null or point to `n` readable `T`s that outlive `'a`.
pub(crate) unsafe fn slice<'a, T>(ptr: *const T, n: usize) -> &'a [T] {
    if ptr.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(ptr, n) } }
}

/// Read a flat `[x0, y0, z0, x1, …]` array of `n` points.
///
/// # Safety
/// `ptr` must be null or point to `3 * n` readable `f32`s.
pub(crate) unsafe fn xyz_points(ptr: *const f32, n: u32) -> Vec<glam::Vec3> {
    unsafe { slice(ptr, n as usize * 3) }
        .as_chunks::<3>().0.iter()
        .map(|c| glam::Vec3::new(c[0], c[1], c[2]))
        .collect()
}

/// Write up to `cap` items into a caller's buffer and return how many were
/// written. A null buffer writes nothing and returns 0.
///
/// # Safety
/// `out` must be null or point to space for `cap` `T`s.
pub(crate) unsafe fn write_out<T>(out: *mut T, cap: u32, items: impl IntoIterator<Item = T>) -> u32 {
    if out.is_null() {
        return 0;
    }
    let mut n = 0;
    for v in items.into_iter().take(cap as usize) {
        unsafe { out.add(n).write(v) };
        n += 1;
    }
    n as u32
}

/// Copy a caller's C string; null gives `""`.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string.
pub(crate) unsafe fn cstr_or_empty(p: *const c_char) -> String {
    unsafe { opt_cstr(p) }.unwrap_or_default()
}

/// Copy a caller's C string; null gives `None` (an empty string stays `Some("")`).
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string.
pub(crate) unsafe fn opt_cstr(p: *const c_char) -> Option<String> {
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// Lock the scene behind a handle.
///
/// On failure (null handle or poisoned mutex) records the error via
/// [`crate::error::set_last_error`] and returns early from the enclosing
/// function. The sentinel value is picked by the [`crate::error::FfiDefault`]
/// impl matching the function's declared return type (`0` for integer returns,
/// `null` for pointer returns, `()` for unit returns, etc.). Wrappers detect
/// the failure via [`crate::error::atomdance_last_status`].
macro_rules! scene_lock {
    ($handle:expr $(,)?) => {
        match unsafe { $crate::error::try_lock_scene($handle) } {
            Some(g) => g,
            None => return $crate::error::FfiDefault::ffi_default(),
        }
    };
}

pub(crate) use scene_lock;

/// Run a core mutator (which returns `true` when the entity existed) and record
/// `InvalidId` if the id was stale, turning a silent no-op into a surfaced error
/// that wrappers see via [`crate::error::atomdance_last_status`]. Evaluates to
/// the call's result, so a `-> bool` entry point can end with it.
macro_rules! checked {
    ($call:expr, $what:literal) => {{
        let ok: bool = $call;
        if ok {
            $crate::error::clear_last_error();
        } else {
            $crate::error::set_last_error(
                $crate::error::AtomDanceStatus::InvalidId,
                concat!($what, ": invalid entity id"),
            );
        }
        ok
    }};
}

pub(crate) use checked;

/// Borrow a raw entity handle (e.g. `*mut Sequence`) as `&mut`, null-checking
/// it first: a null handle records `InvalidHandle` and returns the call's FFI
/// default instead of dereferencing it (undefined behaviour). Mirrors
/// [`scene_lock!`] for the owned-pointer handles (sequences and timelines).
macro_rules! handle_mut {
    ($handle:expr $(,)?) => {
        match unsafe { $handle.as_mut() } {
            Some(r) => r,
            None => {
                $crate::error::set_last_error($crate::error::AtomDanceStatus::InvalidHandle, "null handle");
                return $crate::error::FfiDefault::ffi_default();
            }
        }
    };
}

pub(crate) use handle_mut;

/// Shared-reference twin of [`handle_mut!`] for read-only getters, so two
/// threads may query the same handle.
macro_rules! handle_ref {
    ($handle:expr $(,)?) => {
        match unsafe { $handle.as_ref() } {
            Some(r) => r,
            None => return $crate::error::FfiDefault::ffi_default(),
        }
    };
}

pub(crate) use handle_ref;

pub(crate) fn key_to_u64<K: slotmap::Key>(k: K) -> u64 {
    k.data().as_ffi()
}
/// Decode a slotmap key (any id type) from its FFI `u64`.
pub(crate) fn key<K: From<KeyData>>(v: u64) -> K {
    K::from(KeyData::from_ffi(v))
}

// A group member crosses the ABI as a (kind, id) pair: kind 0 = atom, 1 = trap,
// 2 = group. Unknown kinds fall back to a trap for defensive compatibility.
pub(crate) fn u64_to_member(kind: u32, id: u64) -> atomdance_scene::GroupMember {
    use atomdance_scene::GroupMember;
    match kind {
        0 => GroupMember::Atom(key(id)),
        2 => GroupMember::Group(key(id)),
        _ => GroupMember::Trap(key(id)),
    }
}

// Polymorphic ref decoders. FFI callers pass a (`kind`, `id`) pair:
// kind = 0 → scene-owned, kind = 1 → sequence-owned. Invalid kinds fall back
// to Scene for defensive compatibility.
pub(crate) fn atom_ref_from_ffi(kind: u32, id: u64) -> AtomRef {
    match kind {
        1 => AtomRef::Seq(key(id)),
        _ => AtomRef::Scene(key(id)),
    }
}
pub(crate) fn trap_ref_from_ffi(kind: u32, id: u64) -> TrapRef {
    match kind {
        1 => TrapRef::Seq(key(id)),
        _ => TrapRef::Scene(key(id)),
    }
}
pub(crate) fn shape_ref_from_ffi(kind: u32, id: u64) -> ShapeRef {
    match kind {
        1 => ShapeRef::Seq(key(id)),
        _ => ShapeRef::Scene(key(id)),
    }
}

// An `AnyRef` crosses the ABI as (`kind`, `ref_kind`, `id`): kind 0 = atom,
// 1 = trap, 2 = shape (unknown → atom); `ref_kind` as in the decoders above.
pub(crate) fn any_ref_from_ffi(kind: u32, ref_kind: u32, id: u64) -> AnyRef {
    match kind {
        1 => AnyRef::Trap(trap_ref_from_ffi(ref_kind, id)),
        2 => AnyRef::Shape(shape_ref_from_ffi(ref_kind, id)),
        _ => AnyRef::Atom(atom_ref_from_ffi(ref_kind, id)),
    }
}

// Spawn templates. The wrappers build a spawn template with the ordinary
// add/style API on a scratch scene, then hand over its id; these clone it out.
// The source lock is released before the caller locks its target, so the
// template may live in the target scene itself. `None` sets `InvalidId`.

/// Clone atom `id` from `src` as a spawn template. `role != 0` sets the
/// template's role (a role id of the scene the atom spawns into).
pub(crate) unsafe fn template_atom(src: SceneHandle, id: u64, role: u64) -> Option<Atom> {
    let mut atom = unsafe { error::try_lock_scene(src) }?.atom(key(id)).cloned();
    match &mut atom {
        Some(a) if role != 0 => a.role = Some(key(role)),
        Some(_) => {}
        None => set_last_error(AtomDanceStatus::InvalidId, "spawn template: invalid atom id"),
    }
    atom
}

/// Trap analogue of [`template_atom`].
pub(crate) unsafe fn template_trap(src: SceneHandle, id: u64) -> Option<Trap> {
    let trap = unsafe { error::try_lock_scene(src) }?.trap(key(id)).cloned();
    if trap.is_none() {
        set_last_error(AtomDanceStatus::InvalidId, "spawn template: invalid trap id");
    }
    trap
}

/// Shape analogue of [`template_atom`].
pub(crate) unsafe fn template_shape(src: SceneHandle, id: u64) -> Option<Shape> {
    let shape = unsafe { error::try_lock_scene(src) }?.shape(key(id)).cloned();
    if shape.is_none() {
        set_last_error(AtomDanceStatus::InvalidId, "spawn template: invalid shape id");
    }
    shape
}

pub(crate) fn fade_from_f32(v: f32) -> Option<f32> {
    if v.is_finite() && v > 0.0 { Some(v) } else { None }
}

// Enum dispatch from u32 now lives on each enum itself (generated by
// `cargo xtask gen-enums`). Call sites use `.into()` or `Easing::from(v)`
// rather than a hand-written helper.

/// Build a `ShapeStyle` from the common 11-float + 1-u32 pattern.
pub(crate) fn make_shape_style(
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32, opacity: f32, layer: u32,
) -> ShapeStyle {
    let fill = if fill_a > 0.0 {
        Some(Color::rgba(fill_r, fill_g, fill_b, fill_a))
    } else {
        None
    };
    let stroke = if stroke_width > 0.0 {
        Some(Stroke::new(Color::rgba(stroke_r, stroke_g, stroke_b, stroke_a), stroke_width))
    } else {
        None
    };
    ShapeStyle {
        fill,
        stroke,
        opacity,
        layer: Layer::from(layer),
        label: None,
    }
}

// Spawn templates shared by the scene, timeline and sequence spawn calls. A
// zero alpha or radius leaves that style field to the theme.

pub(crate) fn atom_template(x: f32, y: f32, z: f32, r: f32, g: f32, b: f32, a: f32, radius: f32) -> Atom {
    let mut atom = Atom::new(glam::Vec3::new(x, y, z));
    if a > 0.0 { atom.style.color = Some(Color::rgba(r, g, b, a)); }
    if radius > 0.0 { atom.style.radius = Some(radius); }
    atom
}

pub(crate) fn trap_template(
    x: f32, y: f32, z: f32, kind: u32, r: f32, g: f32, b: f32, a: f32, radius: f32,
) -> Trap {
    let mut trap = Trap::new(glam::Vec3::new(x, y, z), TrapKind::from(kind));
    if a > 0.0 { trap.style.color = Some(Color::rgba(r, g, b, a)); }
    if radius > 0.0 { trap.style.radius = Some(radius); }
    trap
}

#[allow(clippy::too_many_arguments)] // mirrors the C argument list
pub(crate) fn rect_template(
    min_x: f32, min_y: f32, max_x: f32, max_y: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32,
) -> Shape {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a, stroke_r, stroke_g, stroke_b, stroke_a, stroke_width, 1.0, 1,
    );
    Shape::rect(glam::Vec3::new(min_x, min_y, 0.0), glam::Vec3::new(max_x, max_y, 0.0), style)
}

#[allow(clippy::too_many_arguments)] // mirrors the C argument list
pub(crate) fn circle_template(
    cx: f32, cy: f32, radius: f32,
    fill_r: f32, fill_g: f32, fill_b: f32, fill_a: f32,
    stroke_r: f32, stroke_g: f32, stroke_b: f32, stroke_a: f32,
    stroke_width: f32,
) -> Shape {
    let style = make_shape_style(
        fill_r, fill_g, fill_b, fill_a, stroke_r, stroke_g, stroke_b, stroke_a, stroke_width, 1.0, 1,
    );
    Shape::circle(glam::Vec3::new(cx, cy, 0.0), radius, style)
}

// The wrappers generate these wire values from `enums.toml` (`Curve`,
// `BudgetKind`); keep the tables in step.
/// Build an optional [`Profile`] from FFI parameters — the single decode path
/// for every move entry point.
///
/// `curve_kind` selects the trajectory shape (and, for the STA presets, the
/// coefficients):
///
/// | `curve_kind` | meaning                                    |
/// |--------------|--------------------------------------------|
/// | `u32::MAX`   | **no profile** — caller uses the sequence default (returns `None`) |
/// | 0            | ConstantJerk                               |
/// | 1            | Linear                                      |
/// | 2            | StaPolynomial (coeffs from `coeffs`/`n_coeffs`) |
/// | 3            | STA minimum-jerk preset                     |
/// | 4            | STA 7th-order smooth preset                 |
/// | other        | ConstantJerk (fallback)                     |
///
/// `budget_kind` selects what bounds a `ConstantJerk` move (ignored for the
/// other curves, which carry only a peak velocity in `budget_value`):
///
/// | `budget_kind` | meaning                |
/// |---------------|------------------------|
/// | 0             | peak velocity          |
/// | 1             | peak acceleration      |
/// | 2             | peak jerk              |
/// | other         | peak velocity (fallback) |
///
/// `budget_value` is the magnitude of that budget (or peak velocity for Linear /
/// StaPolynomial). `duration < 0` leaves the profile's duration unpinned;
/// otherwise it pins the move to exactly `duration` (budget-checked at compile).
pub(crate) unsafe fn profile_from_ffi(
    curve_kind: u32,
    budget_kind: u32,
    budget_value: f32,
    duration: f32,
    coeffs: *const f32,
    n_coeffs: u32,
) -> Option<Profile> {
    if curve_kind == u32::MAX {
        return None;
    }
    let dur_opt = if duration < 0.0 { None } else { Some(duration) };
    let profile = match curve_kind {
        1 => Profile::Linear { v_max: budget_value, duration: dur_opt },
        2 => Profile::StaPolynomial {
            coeffs: unsafe { slice(coeffs, n_coeffs as usize) }.to_vec(),
            v_max: budget_value,
            duration: dur_opt,
        },
        3 => Profile::StaPolynomial {
            coeffs: STA_MIN_JERK.to_vec(),
            v_max: budget_value,
            duration: dur_opt,
        },
        4 => Profile::StaPolynomial {
            coeffs: STA_SMOOTH_7.to_vec(),
            v_max: budget_value,
            duration: dur_opt,
        },
        // 0 and any unknown discriminant fall back to constant-jerk.
        _ => Profile::ConstantJerk {
            budget: cj_budget_from_ffi(budget_kind, budget_value),
            duration: dur_opt,
        },
    };
    Some(profile)
}

/// Map an FFI `budget_kind`/`budget_value` pair to a [`CjBudget`]. See
/// [`profile_from_ffi`] for the kind table.
fn cj_budget_from_ffi(budget_kind: u32, budget_value: f32) -> CjBudget {
    match budget_kind {
        1 => CjBudget::Acceleration(budget_value),
        2 => CjBudget::Jerk(budget_value),
        _ => CjBudget::Velocity(budget_value),
    }
}

/// Build a [`Curve`] (trajectory *shape* only — no budget or timing) from FFI
/// parameters, for AOD sweeps. Uses the same `curve_kind` table as
/// [`profile_from_ffi`] (minus the `u32::MAX` sentinel); 2 reads coeffs.
pub(crate) unsafe fn curve_from_ffi(curve_kind: u32, coeffs: *const f32, n_coeffs: u32) -> Curve {
    match curve_kind {
        1 => Curve::Linear,
        2 => Curve::StaPolynomial { coeffs: unsafe { slice(coeffs, n_coeffs as usize) }.to_vec() },
        3 => Curve::min_jerk(),
        4 => Curve::smooth_7(),
        _ => Curve::ConstantJerk,
    }
}

// Color parsing

/// Parse a colour specification into an `[r, g, b, a]` array of floats in
/// `[0, 1]`.
///
/// `spec` is either a named preset (`"RED"`, `"dark_gray"`, …) or a hex
/// string (`"#RRGGBB"`, `"#RRGGBBAA"`, or `"#RGB"` shorthand; leading `#`
/// optional). Matching is case-insensitive.
///
/// `out_rgba` must point to storage for at least 4 `f32`s. On success the
/// four components are written in order and the function returns `true`.
/// On failure (null pointer, empty string, unknown preset, malformed hex)
/// it sets [`AtomDanceStatus::InvalidArg`] via the thread-local last-error
/// and returns `false`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_color_parse(
    spec: *const c_char,
    out_rgba: *mut f32,
) -> bool {
    if spec.is_null() || out_rgba.is_null() {
        set_last_error(
            AtomDanceStatus::InvalidArg,
            "atomdance_color_parse: null spec or out_rgba",
        );
        return false;
    }
    let s = match unsafe { CStr::from_ptr(spec) }.to_str() {
        Ok(s) => s,
        Err(_) => {
            set_last_error(
                AtomDanceStatus::InvalidArg,
                "atomdance_color_parse: spec is not valid UTF-8",
            );
            return false;
        }
    };
    match Color::parse(s) {
        Some(c) => {
            let arr = c.to_array();
            unsafe {
                ptr::copy_nonoverlapping(arr.as_ptr(), out_rgba, 4);
            }
            error::clear_last_error();
            true
        }
        None => {
            set_last_error(
                AtomDanceStatus::InvalidArg,
                format!("atomdance_color_parse: unknown colour spec '{s}'"),
            );
            false
        }
    }
}

// Strings, buffers and boxed values across the boundary

/// Borrow a caller-owned, NUL-terminated UTF-8 string. On a null pointer or
/// invalid UTF-8 records `InvalidArg` and returns `None`.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string that outlives `'a`.
pub(crate) unsafe fn str_arg<'a>(p: *const c_char, what: &str) -> Option<&'a str> {
    if p.is_null() {
        set_last_error(AtomDanceStatus::InvalidArg, format!("{what}: null string"));
        return None;
    }
    let s = unsafe { CStr::from_ptr(p) }.to_str();
    if s.is_err() {
        set_last_error(AtomDanceStatus::InvalidArg, format!("{what}: string is not valid UTF-8"));
    }
    s.ok()
}

/// Borrow a caller-owned byte buffer. On a null pointer or zero length records
/// `InvalidArg` and returns `None`.
///
/// # Safety
/// `data` must be null or point to `len` readable bytes that outlive `'a`.
pub(crate) unsafe fn bytes_arg<'a>(data: *const u8, len: usize, what: &str) -> Option<&'a [u8]> {
    if data.is_null() || len == 0 {
        set_last_error(AtomDanceStatus::InvalidArg, format!("{what}: null or empty buffer"));
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data, len) })
}

/// Borrow the object behind a handle. On null records `InvalidHandle`.
///
/// # Safety
/// `p` must be null or a live handle from this library.
pub(crate) unsafe fn handle_arg<'a, T>(p: *const T, what: &str) -> Option<&'a T> {
    if p.is_null() {
        set_last_error(AtomDanceStatus::InvalidHandle, format!("{what}: null handle"));
    }
    unsafe { p.as_ref() }
}

/// Hand a string to the caller, to free with [`atomdance_string_free`]. On an
/// error or an interior NUL records `Internal` and returns null.
pub(crate) fn string_out<E: std::fmt::Display>(r: Result<String, E>, what: &str) -> *mut c_char {
    match r.map(std::ffi::CString::new) {
        Ok(Ok(cs)) => {
            error::clear_last_error();
            cs.into_raw()
        }
        Ok(Err(_)) => {
            set_last_error(AtomDanceStatus::Internal, format!("{what}: output contains a NUL byte"));
            ptr::null_mut()
        }
        Err(e) => {
            set_last_error(AtomDanceStatus::Internal, format!("{what}: {e}"));
            ptr::null_mut()
        }
    }
}

/// Hand the buffer `make` produces to the caller through `out_data`/`out_len`,
/// to free with [`atomdance_bytes_free`]. Returns 1, or 0 after recording
/// `InvalidArg` for a null out pointer or `Internal` for an error. `make` runs
/// only once both out pointers are checked.
///
/// # Safety
/// `out_data` and `out_len` must each be null or valid for a write.
pub(crate) unsafe fn bytes_out<E: std::fmt::Display>(
    make: impl FnOnce() -> Result<Vec<u8>, E>,
    out_data: *mut *mut u8,
    out_len: *mut usize,
    what: &str,
) -> u32 {
    if out_data.is_null() || out_len.is_null() {
        set_last_error(AtomDanceStatus::InvalidArg, format!("{what}: null out_data or out_len"));
        return 0;
    }
    match make() {
        Ok(v) => {
            let boxed = v.into_boxed_slice();
            let len = boxed.len();
            unsafe {
                *out_data = Box::into_raw(boxed) as *mut u8;
                *out_len = len;
            }
            error::clear_last_error();
            1
        }
        Err(e) => {
            set_last_error(AtomDanceStatus::Internal, format!("{what}: {e}"));
            0
        }
    }
}

/// Box a decoded value for the caller to destroy. On an error records
/// `InvalidArg` and returns null.
pub(crate) fn boxed_out<T, E: std::fmt::Display>(r: Result<T, E>, what: &str) -> *mut T {
    match r {
        Ok(v) => {
            error::clear_last_error();
            Box::into_raw(Box::new(v))
        }
        Err(e) => {
            set_last_error(AtomDanceStatus::InvalidArg, format!("{what}: {e}"));
            ptr::null_mut()
        }
    }
}

/// Serialise `value` into an owned C string for the caller to free with
/// [`atomdance_string_free`]. On failure records `Internal` and returns null.
pub(crate) fn json_to_c_string<T: serde::Serialize>(value: &T, what: &str) -> *mut c_char {
    string_out(serde_json::to_string(value), what)
}

/// Parse a caller-owned, NUL-terminated JSON string. On a null pointer, invalid
/// UTF-8 or a parse error records `InvalidArg` and returns `None`.
///
/// # Safety
/// `json` must be null or point to a NUL-terminated string.
pub(crate) unsafe fn json_from_c_str<T: serde::de::DeserializeOwned>(
    json: *const c_char,
    what: &str,
) -> Option<T> {
    let s = unsafe { str_arg(json, what) }?;
    serde_json::from_str(s)
        .map_err(|e| set_last_error(AtomDanceStatus::InvalidArg, format!("{what}: {e}")))
        .ok()
}

// Generic string/byte buffer free functions

/// Free a string returned by an FFI call such as
/// [`crate::render::atomdance_scene_export_svg`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_string_free(s: *mut c_char) { unsafe {
    if !s.is_null() {
        drop(std::ffi::CString::from_raw(s));
    }
}}

/// Free a byte buffer returned by `atomdance_snapshot_to_postcard` or
/// `atomdance_sequence_to_postcard`. Pass both the pointer and the length
/// originally written to the out parameters.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_bytes_free(data: *mut u8, len: usize) {
    unsafe {
        if data.is_null() || len == 0 { return; }
        let slice = std::ptr::slice_from_raw_parts_mut(data, len);
        drop(Box::from_raw(slice));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Pure decode/builder helpers — no scene lock, no GPU. The point of these
    // tests is the fallback arms (unknown kind/layer), since callers can pass
    // any u32 across the C ABI.

    #[test]
    fn profile_sentinel_is_none() {
        // u32::MAX → no profile (caller uses the sequence default).
        unsafe {
            assert_eq!(profile_from_ffi(u32::MAX, 0, 5.0, -1.0, std::ptr::null(), 0), None);
        }
    }

    #[test]
    fn profile_decodes_each_curve_kind_and_fallback() {
        // duration < 0 → unpinned; budget_value is the peak velocity / budget.
        unsafe {
            assert_eq!(
                profile_from_ffi(1, 0, 5.0, -1.0, std::ptr::null(), 0),
                Some(Profile::Linear { v_max: 5.0, duration: None }),
            );
            assert_eq!(
                profile_from_ffi(3, 0, 5.0, -1.0, std::ptr::null(), 0),
                Some(Profile::StaPolynomial {
                    coeffs: STA_MIN_JERK.to_vec(),
                    v_max: 5.0,
                    duration: None,
                }),
            );
            assert_eq!(
                profile_from_ffi(4, 0, 5.0, -1.0, std::ptr::null(), 0),
                Some(Profile::StaPolynomial {
                    coeffs: STA_SMOOTH_7.to_vec(),
                    v_max: 5.0,
                    duration: None,
                }),
            );
            // curve_kind 0 and any unknown discriminant fall back to ConstantJerk.
            assert_eq!(
                profile_from_ffi(0, 0, 5.0, -1.0, std::ptr::null(), 0),
                Some(Profile::ConstantJerk { budget: CjBudget::Velocity(5.0), duration: None }),
            );
            assert_eq!(
                profile_from_ffi(99, 0, 5.0, -1.0, std::ptr::null(), 0),
                Some(Profile::ConstantJerk { budget: CjBudget::Velocity(5.0), duration: None }),
            );
        }
    }

    #[test]
    fn profile_decodes_each_budget_kind() {
        // budget_kind only matters for ConstantJerk (curve_kind 0).
        unsafe {
            assert_eq!(
                profile_from_ffi(0, 0, 3.0, -1.0, std::ptr::null(), 0),
                Some(Profile::ConstantJerk { budget: CjBudget::Velocity(3.0), duration: None }),
            );
            assert_eq!(
                profile_from_ffi(0, 1, 3.0, -1.0, std::ptr::null(), 0),
                Some(Profile::ConstantJerk { budget: CjBudget::Acceleration(3.0), duration: None }),
            );
            assert_eq!(
                profile_from_ffi(0, 2, 3.0, -1.0, std::ptr::null(), 0),
                Some(Profile::ConstantJerk { budget: CjBudget::Jerk(3.0), duration: None }),
            );
            // Unknown budget_kind → velocity.
            assert_eq!(
                profile_from_ffi(0, 42, 3.0, -1.0, std::ptr::null(), 0),
                Some(Profile::ConstantJerk { budget: CjBudget::Velocity(3.0), duration: None }),
            );
        }
    }

    #[test]
    fn profile_duration_pinning() {
        // duration >= 0 pins; < 0 leaves it None.
        unsafe {
            assert_eq!(
                profile_from_ffi(0, 0, 5.0, 2.0, std::ptr::null(), 0),
                Some(Profile::ConstantJerk { budget: CjBudget::Velocity(5.0), duration: Some(2.0) }),
            );
            // Zero is a valid pinned duration (>= 0).
            assert_eq!(
                profile_from_ffi(1, 0, 5.0, 0.0, std::ptr::null(), 0),
                Some(Profile::Linear { v_max: 5.0, duration: Some(0.0) }),
            );
        }
    }

    #[test]
    fn profile_polynomial_reads_coeffs() {
        let coeffs = [0.0f32, 0.0, 0.0, 10.0, -15.0, 6.0];
        unsafe {
            assert_eq!(
                profile_from_ffi(2, 0, 4.0, -1.0, coeffs.as_ptr(), coeffs.len() as u32),
                Some(Profile::StaPolynomial { coeffs: coeffs.to_vec(), v_max: 4.0, duration: None }),
            );
            // Null/empty coeffs still produce a (degenerate) polynomial, not a panic.
            assert_eq!(
                profile_from_ffi(2, 0, 4.0, -1.0, std::ptr::null(), 0),
                Some(Profile::StaPolynomial { coeffs: vec![], v_max: 4.0, duration: None }),
            );
            // n_coeffs == 0 ignores a non-null pointer.
            assert_eq!(
                profile_from_ffi(2, 0, 4.0, -1.0, coeffs.as_ptr(), 0),
                Some(Profile::StaPolynomial { coeffs: vec![], v_max: 4.0, duration: None }),
            );
        }
    }

    #[test]
    fn curve_decodes_each_kind_and_fallback() {
        let coeffs = [0.0f32, 0.0, 0.0, 10.0, -15.0, 6.0];
        unsafe {
            assert_eq!(curve_from_ffi(1, std::ptr::null(), 0), Curve::Linear);
            assert_eq!(curve_from_ffi(3, std::ptr::null(), 0), Curve::min_jerk());
            assert_eq!(curve_from_ffi(4, std::ptr::null(), 0), Curve::smooth_7());
            assert_eq!(
                curve_from_ffi(2, coeffs.as_ptr(), coeffs.len() as u32),
                Curve::StaPolynomial { coeffs: coeffs.to_vec() },
            );
            // 0 and unknown → ConstantJerk.
            assert_eq!(curve_from_ffi(0, std::ptr::null(), 0), Curve::ConstantJerk);
            assert_eq!(curve_from_ffi(99, std::ptr::null(), 0), Curve::ConstantJerk);
        }
    }

    #[test]
    fn entity_refs_decode_kind_and_fallback() {
        // kind 1 → sequence-owned; everything else (0 and unknown) → scene-owned.
        let id = 7u64;
        assert_eq!(
            atom_ref_from_ffi(1, id),
            AtomRef::Seq(SeqAtomId::from(KeyData::from_ffi(id))),
        );
        assert_eq!(
            atom_ref_from_ffi(0, id),
            AtomRef::Scene(AtomId::from(KeyData::from_ffi(id))),
        );
        assert_eq!(
            atom_ref_from_ffi(42, id),
            AtomRef::Scene(AtomId::from(KeyData::from_ffi(id))),
        );

        assert_eq!(
            trap_ref_from_ffi(1, id),
            TrapRef::Seq(SeqTrapId::from(KeyData::from_ffi(id))),
        );
        assert_eq!(
            trap_ref_from_ffi(0, id),
            TrapRef::Scene(TrapId::from(KeyData::from_ffi(id))),
        );
        assert_eq!(
            trap_ref_from_ffi(42, id),
            TrapRef::Scene(TrapId::from(KeyData::from_ffi(id))),
        );

        assert_eq!(
            shape_ref_from_ffi(1, id),
            ShapeRef::Seq(SeqShapeId::from(KeyData::from_ffi(id))),
        );
        assert_eq!(
            shape_ref_from_ffi(0, id),
            ShapeRef::Scene(ShapeId::from(KeyData::from_ffi(id))),
        );
        assert_eq!(
            shape_ref_from_ffi(42, id),
            ShapeRef::Scene(ShapeId::from(KeyData::from_ffi(id))),
        );
    }

    #[test]
    fn make_shape_style_builds_fill_and_stroke() {
        let style = make_shape_style(
            0.1, 0.2, 0.3, 0.4, // fill rgba
            0.5, 0.6, 0.7, 0.8, // stroke rgba
            2.0, // stroke width
            0.9, // opacity
            2,   // Foreground
        );
        assert_eq!(style.fill, Some(Color::rgba(0.1, 0.2, 0.3, 0.4)));
        let stroke = style.stroke.expect("stroke present when width > 0");
        assert_eq!(stroke.color, Color::rgba(0.5, 0.6, 0.7, 0.8));
        assert_eq!(stroke.width, 2.0);
        assert_eq!(style.opacity, 0.9);
        assert_eq!(style.layer, Layer::Foreground);
        assert_eq!(style.label, None);
    }

    #[test]
    fn make_shape_style_omits_fill_and_stroke_at_zero() {
        // fill_a <= 0 → no fill; stroke_width <= 0 → no stroke; unknown layer → Default.
        let style = make_shape_style(
            0.1, 0.2, 0.3, 0.0, // fill alpha 0 → None
            0.5, 0.6, 0.7, 1.0,
            0.0, // stroke width 0 → None
            1.0, 99, // unknown layer → Default
        );
        assert_eq!(style.fill, None);
        assert_eq!(style.stroke, None);
        assert_eq!(style.layer, Layer::Default);
    }
}
