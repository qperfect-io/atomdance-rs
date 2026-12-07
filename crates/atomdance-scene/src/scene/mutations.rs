// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Instant property setters on [`Scene`]. For animated equivalents see
//! the `animate_*` methods in `animations.rs`.
//!
//! Each setter returns `true` if the target entity existed and was updated,
//! `false` if the id was stale. Callers that don't care can ignore the result;
//! the FFI uses it to surface an `InvalidId` error instead of silently no-oping.
//!
//! The setters edit the displayed frame. While no timeline is active that frame
//! is the authored state. Once a timeline is active, the next
//! [`seek`](Scene::seek) or [`advance`](Scene::advance) re-derives the frame
//! from the base and discards the edit; schedule a change on the timeline
//! instead (`teleport_*`, `set_*_visible_at`, `animate_*`).

use glam::Vec3;

use super::Scene;
use crate::{AtomId, Color, ShapeId, Stroke, TrapId};

impl Scene {
    /// Place a trap at `pos` instantly.
    pub fn set_trap_position(&mut self, id: TrapId, pos: Vec3) -> bool {
        if let Some(trap) = self.evaluated.traps.get_mut(id) {
            trap.position = pos;
            true
        } else {
            false
        }
    }

    /// Place an atom at `pos` instantly.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let atom = scene.add_atom(Atom::new(Vec3::ZERO));
    ///
    /// // With no timeline, the edit is the authored state.
    /// assert!(scene.set_atom_position(atom, Vec3::new(1.0, 2.0, 0.0)));
    /// assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(1.0, 2.0, 0.0));
    /// ```
    pub fn set_atom_position(&mut self, id: AtomId, pos: Vec3) -> bool {
        if let Some(atom) = self.evaluated.atoms.get_mut(id) {
            atom.position = pos;
            true
        } else {
            false
        }
    }

    /// Override an atom's colour (an explicit style override, kept across
    /// [`set_theme`](Self::set_theme)).
    pub fn set_atom_color(&mut self, id: AtomId, color: Color) -> bool {
        if let Some(atom) = self.evaluated.atoms.get_mut(id) {
            atom.style.color = Some(color);
            true
        } else {
            false
        }
    }

    /// Override a trap's colour (an explicit style override, kept across
    /// [`set_theme`](Self::set_theme)).
    pub fn set_trap_color(&mut self, id: TrapId, color: Color) -> bool {
        if let Some(trap) = self.evaluated.traps.get_mut(id) {
            trap.style.color = Some(color);
            true
        } else {
            false
        }
    }

    /// Show or hide an atom.
    pub fn set_atom_visible(&mut self, id: AtomId, visible: bool) -> bool {
        if let Some(atom) = self.evaluated.atoms.get_mut(id) {
            atom.visible = visible;
            true
        } else {
            false
        }
    }

    /// Show or hide a trap.
    pub fn set_trap_visible(&mut self, id: TrapId, visible: bool) -> bool {
        if let Some(trap) = self.evaluated.traps.get_mut(id) {
            trap.visible = visible;
            true
        } else {
            false
        }
    }

    /// Show or hide a shape.
    pub fn set_shape_visible(&mut self, id: ShapeId, visible: bool) -> bool {
        if let Some(shape) = self.evaluated.shapes.get_mut(id) {
            shape.visible = visible;
            true
        } else {
            false
        }
    }

    /// Set a shape's fill; `None` draws no fill.
    pub fn set_shape_fill(&mut self, id: ShapeId, fill: Option<Color>) -> bool {
        if let Some(shape) = self.evaluated.shapes.get_mut(id) {
            shape.style.fill = fill;
            true
        } else {
            false
        }
    }

    /// Set a shape's outline; `None` draws no outline.
    pub fn set_shape_stroke(&mut self, id: ShapeId, stroke: Option<Stroke>) -> bool {
        if let Some(shape) = self.evaluated.shapes.get_mut(id) {
            shape.style.stroke = stroke;
            true
        } else {
            false
        }
    }

    /// Set a shape's opacity (`0` transparent, `1` opaque).
    pub fn set_shape_opacity(&mut self, id: ShapeId, opacity: f32) -> bool {
        if let Some(shape) = self.evaluated.shapes.get_mut(id) {
            shape.style.opacity = opacity;
            true
        } else {
            false
        }
    }
}
