// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use crate::{AtomId, Color, DashPattern, TrapId};

/// An entity that can be selected (atoms and traps only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectableEntity {
    /// A selected trap.
    Trap(TrapId),
    /// A selected atom.
    Atom(AtomId),
}

/// Visual style for selection highlights drawn around selected entities.
#[derive(Debug, Clone)]
pub struct SelectionStyle {
    /// Ring colour.
    pub color: Color,
    /// Ring stroke width in world units.
    pub ring_width: f32,
    /// Optional dash pattern for the ring.
    pub dash: Option<DashPattern>,
    /// Extra radius added beyond the entity's own radius.
    pub expansion: f32,
}

impl Default for SelectionStyle {
    fn default() -> Self {
        Self {
            color: Color::YELLOW,
            ring_width: 0.06,
            dash: None,
            expansion: 0.1,
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use crate::{Atom, Scene, Trap, TrapKind};

    #[test]
    fn select_and_deselect_atom() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        assert!(!scene.is_atom_selected(a));

        scene.select_atom(a);
        assert!(scene.is_atom_selected(a));

        scene.deselect_atom(a);
        assert!(!scene.is_atom_selected(a));
    }

    #[test]
    fn select_and_deselect_trap() {
        let mut scene = Scene::new();
        let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        assert!(!scene.is_trap_selected(t));

        scene.select_trap(t);
        assert!(scene.is_trap_selected(t));

        scene.deselect_trap(t);
        assert!(!scene.is_trap_selected(t));
    }

    #[test]
    fn toggle_select() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));

        scene.toggle_select_atom(a);
        assert!(scene.is_atom_selected(a));

        scene.toggle_select_atom(a);
        assert!(!scene.is_atom_selected(a));
    }

    #[test]
    fn clear_selection() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let t = scene.add_trap(Trap::new(Vec3::ONE, TrapKind::Static));

        scene.select_atom(a);
        scene.select_trap(t);
        assert_eq!(scene.selection_count(), 2);

        scene.clear_selection();
        assert_eq!(scene.selection_count(), 0);
    }

    #[test]
    fn selected_atoms_and_traps() {
        let mut scene = Scene::new();
        let a1 = scene.add_atom(Atom::new(Vec3::ZERO));
        let a2 = scene.add_atom(Atom::new(Vec3::ONE));
        let t = scene.add_trap(Trap::new(Vec3::X, TrapKind::Static));

        scene.select_atom(a1);
        scene.select_atom(a2);
        scene.select_trap(t);

        assert_eq!(scene.selected_atoms().len(), 2);
        assert_eq!(scene.selected_traps().len(), 1);
    }

    #[test]
    fn selecting_nonexistent_id_is_noop() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.remove_atom(a);

        // Should not panic
        scene.select_atom(a);
        assert!(!scene.is_atom_selected(a));
        assert_eq!(scene.selection_count(), 0);
    }

    #[test]
    fn default_selection_style() {
        let scene = Scene::new();
        let style = scene.selection_style();
        assert_eq!(style.color, crate::Color::YELLOW);
        assert!(style.expansion > 0.0);
    }

    #[test]
    fn restore_clears_selection() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let snap = scene.snapshot();

        scene.select_atom(a);
        assert_eq!(scene.selection_count(), 1);

        scene.restore(&snap);
        assert_eq!(scene.selection_count(), 0);
    }

    #[test]
    fn clear_clears_selection() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.select_atom(a);
        assert_eq!(scene.selection_count(), 1);

        scene.clear();
        assert_eq!(scene.selection_count(), 0);
    }
}
