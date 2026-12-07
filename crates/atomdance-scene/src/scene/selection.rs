// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Selection API: add, remove, toggle, query, and style.

use std::collections::HashSet;

use super::Scene;
use crate::selection::{SelectableEntity, SelectionStyle};
use crate::{AtomId, TrapId};

impl Scene {
    /// Select an atom. No-op if the atom doesn't exist in the scene.
    pub fn select_atom(&mut self, id: AtomId) {
        if self.evaluated.atoms.contains_key(id) {
            self.selection.insert(SelectableEntity::Atom(id));
        }
    }

    /// Select a trap. No-op if the trap doesn't exist in the scene.
    pub fn select_trap(&mut self, id: TrapId) {
        if self.evaluated.traps.contains_key(id) {
            self.selection.insert(SelectableEntity::Trap(id));
        }
    }

    /// Remove an atom from the selection.
    pub fn deselect_atom(&mut self, id: AtomId) {
        self.selection.remove(&SelectableEntity::Atom(id));
    }

    /// Remove a trap from the selection.
    pub fn deselect_trap(&mut self, id: TrapId) {
        self.selection.remove(&SelectableEntity::Trap(id));
    }

    /// Select the atom if unselected, deselect it otherwise.
    pub fn toggle_select_atom(&mut self, id: AtomId) {
        let e = SelectableEntity::Atom(id);
        if self.selection.contains(&e) {
            self.selection.remove(&e);
        } else if self.evaluated.atoms.contains_key(id) {
            self.selection.insert(e);
        }
    }

    /// Select the trap if unselected, deselect it otherwise.
    pub fn toggle_select_trap(&mut self, id: TrapId) {
        let e = SelectableEntity::Trap(id);
        if self.selection.contains(&e) {
            self.selection.remove(&e);
        } else if self.evaluated.traps.contains_key(id) {
            self.selection.insert(e);
        }
    }

    /// Deselect everything.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// Whether the atom is selected.
    pub fn is_atom_selected(&self, id: AtomId) -> bool {
        self.selection.contains(&SelectableEntity::Atom(id))
    }

    /// Whether the trap is selected.
    pub fn is_trap_selected(&self, id: TrapId) -> bool {
        self.selection.contains(&SelectableEntity::Trap(id))
    }

    /// The selected atoms, in no particular order.
    pub fn selected_atoms(&self) -> Vec<AtomId> {
        self.selection
            .iter()
            .filter_map(|e| match e {
                SelectableEntity::Atom(id) => Some(*id),
                _ => None,
            })
            .collect()
    }

    /// The selected traps, in no particular order.
    pub fn selected_traps(&self) -> Vec<TrapId> {
        self.selection
            .iter()
            .filter_map(|e| match e {
                SelectableEntity::Trap(id) => Some(*id),
                _ => None,
            })
            .collect()
    }

    /// Number of selected entities.
    pub fn selection_count(&self) -> usize {
        self.selection.len()
    }

    /// The raw selection set (for renderer access).
    pub fn selection(&self) -> &HashSet<SelectableEntity> {
        &self.selection
    }

    /// How selections are highlighted.
    pub fn selection_style(&self) -> &SelectionStyle {
        &self.selection_style
    }

    /// Set how selections are highlighted.
    pub fn set_selection_style(&mut self, style: SelectionStyle) {
        self.selection_style = style;
    }
}
