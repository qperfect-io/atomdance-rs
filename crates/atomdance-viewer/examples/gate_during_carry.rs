// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Fire gates on traps and on atoms.
//!
//! ```sh
//! cargo run --release -p atomdance-viewer --example gate_during_carry
//! ```
//!
//! A row of atoms sits in static traps. An AOD picks up a second row, carries
//! each atom next to a partner and holds it there while a CZ fires on every
//! pair. The carried atoms are in AOD spots, not in traps, so the CZ names the
//! atoms themselves: its outlines follow wherever the atoms are.
//!
//! Space plays or pauses, ←/→ seek, R rewinds, Esc closes.

use std::sync::{Arc, Mutex};

use atomdance_scene::{Aod, Atom, Gate, GateTarget, Scene, Sequence, Trap, TrapKind};
use atomdance_viewer::Viewer;
use glam::Vec3;

fn main() {
    let mut scene = Scene::new();
    let xs = [0.0, 6.0, 12.0];

    // Bottom row: atoms held in static traps.
    let traps: Vec<_> = xs.iter().map(|&x| scene.add_trap(Trap::new(Vec3::new(x, 0.0, 0.0), TrapKind::Static))).collect();
    let partners: Vec<_> = xs.iter().map(|&x| scene.add_atom(Atom::new(Vec3::new(x, 0.0, 0.0)))).collect();

    // Top row: atoms an AOD will carry. The AOD starts off; its tones sit
    // right under the atoms so the pickup grabs them.
    let carried: Vec<_> = xs.iter().map(|&x| scene.add_atom(Atom::new(Vec3::new(x, 8.0, 0.0)))).collect();
    let mut aod = Aod::new(Vec3::new(0.0, 8.0, 0.0), xs.to_vec(), vec![0.0], Default::default());
    aod.enabled = false;
    let aod = scene.add_aod(aod);

    let sx = scene.add_gate(Gate::new("√X"));
    let cz = scene.add_gate(Gate::new("CZ"));
    scene.fit_to_content(4.0);

    // Velocity budget: 8 µm per time unit.
    let mut seq = Sequence::new(8.0);

    // A single-qubit gate on each static trap: one group per trap. Trap ids
    // convert into gate members, so a plain list of traps works.
    seq.gate(sx, traps.iter().map(|&t| vec![t]).collect(), 1.0).wait_all(0.3);

    // Carry the top row down until each atom sits 2 µm above its partner.
    seq.aod_turn_on_in(aod, xs.to_vec(), vec![0.0], 0.5)
        .aod_pickup(aod, 0.1)
        .aod_sweep(aod, vec![0.0; 3], vec![-6.0], 1.5)
        .wait_all(0.2);

    // CZ on each pair while the AOD still holds the top atoms. Neither atom of
    // a pair can be named by a trap the AOD moves, so the groups name atoms.
    let pairs = carried.iter().zip(&partners).map(|(&c, &p)| vec![c, p]).collect();
    seq.gate(cz, pairs, 1.0).wait_all(0.2);

    // Groups can also mix traps and atoms; spell the members out with
    // `GateTarget`. Here the middle trap and the atom carried above it.
    seq.gate(cz, vec![vec![GateTarget::Trap(traps[1]), GateTarget::Atom(carried[1])]], 1.0).wait_all(0.2);

    // Carry the row back and let go.
    seq.aod_sweep(aod, vec![0.0; 3], vec![6.0], 1.5).aod_release(aod).aod_turn_off_in(aod, 0.5);

    scene.append(&seq).expect("sequence compiles");
    Viewer::open(Arc::new(Mutex::new(scene))).wait();
}
