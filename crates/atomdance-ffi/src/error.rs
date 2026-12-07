// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Structured error reporting for the C-ABI surface.
//!
//! The FFI uses C-style status codes plus a thread-local "last error" message,
//! the same pattern as OpenGL / SQLite / libcurl:
//!
//! - Every entry point that can fail clears the last-error on entry.
//! - On failure it sets a numeric [`AtomDanceStatus`] plus a descriptive message
//!   and returns a sentinel (0, `null`, `false`, …).
//! - Wrappers call [`atomdance_last_status`] + [`atomdance_last_error_message`]
//!   to translate failures into language-native exceptions.
//!
//! The message pointer returned by [`atomdance_last_error_message`] is valid
//! until the next FFI call on the same thread.

use std::cell::RefCell;
use std::ffi::CString;
use std::os::raw::c_char;
use std::ptr;
use std::sync::MutexGuard;

use atomdance_scene::Scene;

use crate::common::SharedScene;

/// Type-driven sentinel for early-return from failing FFI entry points.
///
/// Used by the `scene_lock!` macro: on error it does
/// `return FfiDefault::ffi_default()`, and the compiler picks the right
/// sentinel from the function's declared return type.
pub(crate) trait FfiDefault {
    fn ffi_default() -> Self;
}

impl FfiDefault for () {
    fn ffi_default() {}
}
impl FfiDefault for bool {
    fn ffi_default() -> bool { false }
}
impl FfiDefault for u32 {
    fn ffi_default() -> u32 { 0 }
}
impl FfiDefault for u64 {
    fn ffi_default() -> u64 { 0 }
}
impl FfiDefault for i32 {
    fn ffi_default() -> i32 { 0 }
}
impl FfiDefault for f32 {
    fn ffi_default() -> f32 { 0.0 }
}
impl FfiDefault for f64 {
    fn ffi_default() -> f64 { 0.0 }
}
impl<T> FfiDefault for *mut T {
    fn ffi_default() -> *mut T { ptr::null_mut() }
}
impl<T> FfiDefault for *const T {
    fn ffi_default() -> *const T { ptr::null() }
}

// The wrappers generate their copy from `enums.toml` (`AtomDanceStatus`);
// keep the values in step.
/// Numeric status codes for the FFI surface. C-ABI compatible (`#[repr(i32)]`).
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtomDanceStatus {
    /// No error recorded since the last clear.
    Ok = 0,
    /// A handle argument was null, dangling, or of the wrong type.
    InvalidHandle = 1,
    /// An entity ID (trap/atom/shape) does not resolve in the current scene.
    InvalidId = 2,
    /// An argument failed validation (out-of-range, null pointer, etc.).
    InvalidArg = 3,
    /// The scene mutex is poisoned — a previous call panicked while holding
    /// the lock. The scene is likely unrecoverable; destroy it and start over.
    Locked = 4,
    /// GPU / wgpu surface failure (device lost, surface lost, OOM, etc.).
    GpuFailure = 5,
    /// Filesystem or external process failure (SVG/PNG write, ffmpeg spawn).
    IoFailure = 6,
    /// Sequence compilation failed (unknown entity, empty program, …).
    CompileFailure = 7,
    /// Catch-all for unexpected internal errors.
    Internal = 99,
}

thread_local! {
    static LAST_ERROR: RefCell<Option<(AtomDanceStatus, CString)>> = const {
        RefCell::new(None)
    };
}

/// Record a failure on this thread. Silently truncates the message at the
/// first embedded NUL byte if one is present.
pub(crate) fn set_last_error(status: AtomDanceStatus, msg: impl Into<Vec<u8>>) {
    let bytes = msg.into();
    let c = CString::new(bytes).unwrap_or_else(|e| {
        let valid = &e.into_vec();
        // Truncate at the first NUL byte.
        let cut = valid.iter().position(|&b| b == 0).unwrap_or(valid.len());
        CString::new(&valid[..cut]).unwrap_or_else(|_| CString::new("error").unwrap())
    });
    LAST_ERROR.with(|e| *e.borrow_mut() = Some((status, c)));
}

/// Clear the last error on this thread. Called implicitly at the start of
/// every call that uses [`try_lock_scene`].
pub(crate) fn clear_last_error() {
    LAST_ERROR.with(|e| *e.borrow_mut() = None);
}

/// Return the most recent error status recorded on this thread.
///
/// Returns [`AtomDanceStatus::Ok`] (0) if there is no pending error.
#[unsafe(no_mangle)]
pub extern "C" fn atomdance_last_status() -> i32 {
    LAST_ERROR.with(|e| {
        e.borrow()
            .as_ref()
            .map_or(AtomDanceStatus::Ok as i32, |(s, _)| *s as i32)
    })
}

/// Return a null-terminated message describing the last error on this thread.
///
/// Returns `null` if no error is pending. The returned pointer is valid until
/// the next FFI call on this thread — callers that need to keep the message
/// must copy it immediately.
#[unsafe(no_mangle)]
pub extern "C" fn atomdance_last_error_message() -> *const c_char {
    LAST_ERROR.with(|e| {
        e.borrow()
            .as_ref()
            .map_or(ptr::null(), |(_, s)| s.as_ptr())
    })
}

/// Clear the pending error on this thread.
#[unsafe(no_mangle)]
pub extern "C" fn atomdance_last_error_clear() {
    clear_last_error();
}

/// Resolve a [`SceneHandle`](crate::common::SceneHandle) and acquire the scene mutex.
///
/// Returns `None` and records a descriptive error when the handle is null or
/// the mutex is poisoned. On success the last-error is cleared.
///
/// # Safety
/// `handle` must either be null or point to a `SharedScene` allocated by
/// [`atomdance_scene_new`](crate::scene::atomdance_scene_new).
pub(crate) unsafe fn try_lock_scene<'a>(
    handle: *mut SharedScene,
) -> Option<MutexGuard<'a, Scene>> {
    let shared = match unsafe { handle.as_ref() } {
        Some(s) => s,
        None => {
            set_last_error(AtomDanceStatus::InvalidHandle, "null scene handle");
            return None;
        }
    };
    match shared.scene.lock() {
        Ok(guard) => {
            clear_last_error();
            Some(guard)
        }
        Err(_) => {
            set_last_error(AtomDanceStatus::Locked, "scene mutex poisoned");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_clear_roundtrip() {
        clear_last_error();
        assert_eq!(atomdance_last_status(), AtomDanceStatus::Ok as i32);
        assert!(atomdance_last_error_message().is_null());

        set_last_error(AtomDanceStatus::InvalidId, "no such atom: 42");
        assert_eq!(atomdance_last_status(), AtomDanceStatus::InvalidId as i32);
        let ptr = atomdance_last_error_message();
        assert!(!ptr.is_null());
        let msg = unsafe { std::ffi::CStr::from_ptr(ptr).to_str().unwrap() };
        assert_eq!(msg, "no such atom: 42");

        atomdance_last_error_clear();
        assert_eq!(atomdance_last_status(), AtomDanceStatus::Ok as i32);
        assert!(atomdance_last_error_message().is_null());
    }

    #[test]
    fn truncates_message_at_embedded_nul() {
        clear_last_error();
        set_last_error(AtomDanceStatus::Internal, b"before\0after".to_vec());
        let ptr = atomdance_last_error_message();
        let msg = unsafe { std::ffi::CStr::from_ptr(ptr).to_str().unwrap() };
        assert_eq!(msg, "before");
    }
}
