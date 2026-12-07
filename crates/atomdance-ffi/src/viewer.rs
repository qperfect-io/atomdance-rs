// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Background winit viewer window — lifecycle (open/close/destroy) and
//! event polling.

use std::ptr;

use atomdance_scene::*;

use crate::common::{key_to_u64, SceneHandle};
use crate::error::{self, set_last_error, AtomDanceStatus};

pub(crate) type FfiViewerHandle = *mut atomdance_viewer::Viewer;

/// Open a viewer window that renders the scene in real time.
///
/// The viewer runs on a background thread and picks up scene mutations on each
/// frame.  Call [`atomdance_viewer_destroy`] (or [`atomdance_viewer_close`])
/// when done.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_open(handle: SceneHandle) -> FfiViewerHandle { unsafe {
    open_viewer(handle, false)
}}

/// Like [`atomdance_viewer_open`], but the window opens in its 3D view:
/// entities at their real `z`, an orbit camera and a floor grid. `V` in the
/// window switches between 2D and 3D either way.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_open_3d(handle: SceneHandle) -> FfiViewerHandle { unsafe {
    open_viewer(handle, true)
}}

unsafe fn open_viewer(handle: SceneHandle, view_3d: bool) -> FfiViewerHandle { unsafe {
    let Some(shared) = handle.as_ref() else {
        set_last_error(AtomDanceStatus::InvalidHandle, "null scene handle");
        return ptr::null_mut();
    };
    let arc = shared.scene.clone();
    let draw_mode = match arc.lock() {
        Ok(g) => g.draw_mode().clone(),
        Err(_) => {
            set_last_error(AtomDanceStatus::Locked, "scene mutex poisoned");
            return ptr::null_mut();
        }
    };
    let config = atomdance_viewer::ViewerConfig { view_3d, ..Default::default() };
    let viewer = atomdance_viewer::Viewer::open_full(arc, config, draw_mode);
    error::clear_last_error();
    Box::into_raw(Box::new(viewer))
}}

/// Request the viewer window to close and wait for GPU cleanup.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_close(handle: FfiViewerHandle) { unsafe {
    if !handle.is_null() {
        (*handle).close();
    }
}}

/// Returns 1 if the viewer window is still open.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_is_open(handle: FfiViewerHandle) -> u32 { unsafe {
    if handle.is_null() {
        return 0;
    }
    (*handle).is_open() as u32
}}

/// Destroy the viewer handle (closes the window if still open).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_destroy(handle: FfiViewerHandle) { unsafe {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}}

// Transport — the viewer owns the playback clock and drives its scene.

/// Start (or resume) playback; from the end it replays from t=0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_resume(handle: FfiViewerHandle) { unsafe {
    if !handle.is_null() {
        (*handle).resume();
    }
}}

/// Pause playback, holding the cursor in place.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_pause(handle: FfiViewerHandle) { unsafe {
    if !handle.is_null() {
        (*handle).pause();
    }
}}

/// 1 if the clock is running, else 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_is_playing(handle: FfiViewerHandle) -> u32 { unsafe {
    if handle.is_null() { 0 } else { (*handle).is_playing() as u32 }
}}

/// Set the playback speed (scene time-units per time-scaled wall second).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_set_speed(handle: FfiViewerHandle, speed: f32) { unsafe {
    if !handle.is_null() {
        (*handle).set_speed(speed);
    }
}}

/// Scrub the viewer's scene to `time` and pause there.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_seek(handle: FfiViewerHandle, time: f32) { unsafe {
    if !handle.is_null() {
        (*handle).seek(time);
    }
}}

// Viewer events

/// Poll the next viewer event. Returns 0 if no event, 1 if event received.
/// out_event_type: 0=EntityClicked, 1=BackgroundClicked, 2=EntityHovered, 3=HoverCleared.
/// out_entity_type: 0=Trap, 1=Atom, 2=Shape (only for entity events).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atomdance_viewer_poll_event(
    viewer: FfiViewerHandle,
    out_event_type: *mut u32,
    out_entity_type: *mut u32,
    out_entity_id: *mut u64,
    out_x: *mut f32,
    out_y: *mut f32,
) -> u32 { unsafe {
    if viewer.is_null() { return 0; }
    let v = &*viewer;
    let Some(event) = v.poll_event() else { return 0 };
    match event {
        atomdance_viewer::ViewerEvent::EntityClicked(entity) => {
            ptr::write(out_event_type, 0);
            write_entity_ref(entity, out_entity_type, out_entity_id);
        }
        atomdance_viewer::ViewerEvent::BackgroundClicked { world_x, world_y } => {
            ptr::write(out_event_type, 1);
            if !out_x.is_null() { ptr::write(out_x, world_x); }
            if !out_y.is_null() { ptr::write(out_y, world_y); }
        }
        atomdance_viewer::ViewerEvent::EntityHovered(entity) => {
            ptr::write(out_event_type, 2);
            write_entity_ref(entity, out_entity_type, out_entity_id);
        }
        atomdance_viewer::ViewerEvent::HoverCleared => {
            ptr::write(out_event_type, 3);
        }
    }
    1
}}

unsafe fn write_entity_ref(entity: EntityRef, out_type: *mut u32, out_id: *mut u64) {
    unsafe {
        let (etype, eid) = match entity {
            EntityRef::Trap(id) => (0u32, key_to_u64(id)),
            EntityRef::Atom(id) => (1u32, key_to_u64(id)),
            EntityRef::Shape(id) => (2u32, key_to_u64(id)),
        };
        if !out_type.is_null() { ptr::write(out_type, etype); }
        if !out_id.is_null() { ptr::write(out_id, eid); }
    }
}
