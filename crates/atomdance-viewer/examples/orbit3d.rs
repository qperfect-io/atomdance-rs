// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Orbit around a scene in 3D.
//!
//! ```sh
//! cargo run --release -p atomdance-viewer --example orbit3d [document.adm|.adm.json]
//! ```
//!
//! Without a document it plays a two-layer demo of everything the 3D renderer
//! draws: ring traps, a tweezer lifting an atom between layers, an AOD
//! rearranging a row, atom styles, a colour change and an atom loss.
//!
//! It opens the regular viewer in its 3D view, so every viewer control works:
//! Space plays or pauses, ←/→ seek, ↑/↓ change speed, R rewinds, G shows the
//! Gantt chart, V switches between 2D and 3D, Esc closes. In 3D, left drag
//! orbits, right or middle drag pans and the wheel zooms; the button in the
//! top-right corner returns to the scene camera. The axes in the top-left
//! corner show which way x, y and z point.

use std::sync::{Arc, Mutex};

use atomdance_scene::{
    Anchor, Aod, Atom, Border, Color, Document, DrawMode, EntityLabel, Gate, Hud, HudClock, HudProgress, MarkerShape, Scene, Sequence, Shape,
    ShapeKind, ShapeStyle, Theme, Trap, TrapKind, Zone, ZoneStyle,
};
use atomdance_viewer::{Viewer, ViewerConfig};
use glam::{Vec2, Vec3};

fn main() {
    let scene = match std::env::args().nth(1) {
        Some(path) => load(&path).unwrap_or_else(|e| {
            eprintln!("cannot load {path}: {e}");
            std::process::exit(1);
        }),
        None => demo(),
    };
    // The regular viewer, opened in its 3D view.
    let config = ViewerConfig { title: "AtomDance 3D".into(), view_3d: true, ..ViewerConfig::default() };
    let viewer = Viewer::open_full(Arc::new(Mutex::new(scene)), config, DrawMode::Default);
    viewer.wait();
}

/// `.adm` documents are postcard, `.json` ones JSON.
fn load(path: &str) -> Result<Scene, Box<dyn std::error::Error>> {
    let doc = if path.ends_with(".json") {
        Document::from_json(&std::fs::read_to_string(path)?)?
    } else {
        Document::from_postcard(&std::fs::read(path)?)?
    };
    Ok(Scene::from_document(doc))
}

/// A tour of what the 3D renderer draws today, on two layers 6 µm apart.
///
/// Lower layer (`z = 0`): a 4×4 storage array of ring traps, partly loaded.
/// Upper layer (`z = 6`): three empty target traps, a gallery of atom styles
/// and two traps that stay flat (a glowing one and a square marker).
///
/// The animation, act by act:
/// 1. a tweezer picks an atom up and lifts it into an upper-layer trap;
/// 2. an AOD fades in under the top storage row, picks it up, squeezes the
///    row together, spreads it back out, drops it and fades out;
/// 3. a CZ gate fires on two neighbouring storage sites, one atom changes
///    colour (say, it got excited) and another is lost.
///
/// Atoms leave fading trails, the storage array sits in a zone, and the lifted
/// atom and both layers are labelled.
fn demo() -> Scene {
    let mut scene = Scene::new();
    scene.set_theme(Theme::dark());
    scene.set_record_trajectories(true);
    // The HUD's clock and progress bar sit over the 3D view as in 2D.
    scene.set_hud(Hud { clock: Some(HudClock::default()), progress: Some(HudProgress::default()), ..Hud::default() });

    // Lower layer: storage array in a zone. Every site gets a ring trap; a
    // few are empty.
    let zone = Zone::new(&mut scene, Some("storage"), Vec2::splat(-6.5), Vec2::splat(6.5), ZoneStyle::default());
    scene.add_zone(zone);
    let grid = [-4.5, -1.5, 1.5, 4.5];
    let mut storage = Vec::new();
    let mut sites = Vec::new();
    for (j, &y) in grid.iter().enumerate() {
        for (i, &x) in grid.iter().enumerate() {
            let site = Vec3::new(x, y, 0.0);
            sites.push(((i, j), scene.add_trap(Trap::new(site, TrapKind::Static))));
            if (i + 2 * j) % 5 != 4 {
                let mut atom = Atom::new(site);
                if (i, j) == (0, 0) {
                    let mut label = EntityLabel::new("q0");
                    label.scale = 0.45;
                    label.offset = [0.25, 0.25];
                    atom.style.label = Some(label);
                }
                storage.push(((i, j), scene.add_atom(atom)));
            }
        }
    }
    let atom_at = |i, j| storage.iter().find(|(at, _)| *at == (i, j)).map(|(_, id)| *id);
    let trap_at = |i, j| sites.iter().find(|(at, _)| *at == (i, j)).map(|(_, id)| *id);

    // Upper layer: empty targets for the tweezer.
    for x in [-3.0, 0.0, 3.0] {
        scene.add_trap(Trap::new(Vec3::new(x, 0.0, 6.0), TrapKind::Static));
    }

    // Upper layer: atom styles. Plain circles become lit spheres; glowing
    // atoms and marker shapes keep their 2D look on a camera-facing quad.
    let styled = |x: f32, f: &dyn Fn(&mut Atom)| {
        let mut atom = Atom::new(Vec3::new(x, 4.0, 6.0));
        f(&mut atom);
        atom
    };
    for atom in [
        styled(-5.0, &|a| a.style.color = Some(Color::rgb(0.95, 0.75, 0.2))),
        styled(-3.0, &|a| a.style.radius = Some(0.35)),
        styled(-1.0, &|a| a.style.border = Some(Border::new(Color::WHITE, 0.05))),
        styled(1.0, &|a| {
            a.style.glow = Some(0.45);
            a.style.glow_radius = Some(2.5);
        }),
        styled(3.0, &|a| a.style.shape = Some(MarkerShape::Star)),
        styled(5.0, &|a| a.style.shape = Some(MarkerShape::Square)),
    ] {
        scene.add_atom(atom);
    }

    // Upper layer: trap markers. Outlined ones are hollow, filled ones solid,
    // the AOD cross is a faint disc with raised bars; a glow stays flat.
    let marker = |x: f32, kind: TrapKind, shape: MarkerShape| {
        let mut trap = Trap::new(Vec3::new(x, -4.0, 6.0), kind);
        trap.style.shape = Some(shape);
        trap
    };
    let mut glowing = marker(-4.5, TrapKind::Static, MarkerShape::Circle);
    glowing.style.glow = Some(0.5);
    glowing.style.glow_radius = Some(2.5);
    for trap in [
        glowing,
        marker(-1.5, TrapKind::Static, MarkerShape::Square),
        marker(1.5, TrapKind::Dynamic, MarkerShape::Star),
        marker(4.5, TrapKind::Dynamic, MarkerShape::Cross),
    ] {
        scene.add_trap(trap);
    }

    // Each layer's name, at its own height.
    for (z, name) in [(0.0, "storage layer"), (6.0, "upper layer")] {
        scene.add_shape(Shape {
            kind: ShapeKind::Text { position: Vec3::new(-6.0, 7.5, z), text: name.into(), anchor: Anchor::BottomLeft, rotation: 0.0, scale: 0.8, font: None, weight: atomdance_scene::DEFAULT_FONT_WEIGHT },
            style: ShapeStyle { fill: Some(Color::rgb(0.75, 0.8, 0.9)), stroke: None, ..ShapeStyle::default() },
            visible: true,
        });
    }
    let cz = scene.add_gate(Gate::new("CZ"));

    // A tweezer (drawn as a solid cylinder) waiting on a corner atom, and an
    // AOD under the top storage row, off until act 2.
    let tweezer = scene.add_trap(Trap::new(Vec3::new(-4.5, -4.5, 0.0), TrapKind::Dynamic));
    let mut aod = Aod::new(Vec3::new(-4.5, 4.5, 0.0), vec![0.0, 3.0, 6.0, 9.0], vec![0.0], Default::default());
    aod.enabled = false;
    let aod = scene.add_aod(aod);

    // Velocity budget: 4 µm per time unit.
    let mut seq = Sequence::new(4.0);

    // Act 1: lift the corner atom into the left upper-layer target.
    seq.pickup(tweezer, 0.1)
        .move_tweezer(tweezer, Vec3::new(1.5, 4.5, 6.0))
        .release(tweezer)
        .move_tweezer(tweezer, Vec3::new(-1.5, -4.5, -6.0))
        .wait_all(0.5);

    // Act 2: AOD rearrangement of the top storage row.
    seq.aod_turn_on_in(aod, vec![0.0, 3.0, 6.0, 9.0], vec![0.0], 0.6)
        .aod_pickup(aod, 0.1)
        .aod_sweep_x(aod, vec![2.0, 0.7, -0.7, -2.0], 1.5)
        .aod_sweep_x(aod, vec![-2.0, -0.7, 0.7, 2.0], 1.5)
        .aod_release(aod)
        .aod_turn_off_in(aod, 0.6)
        .wait_all(0.5);

    // Act 3: a CZ on two neighbours, then one atom changes colour and
    // another is lost.
    if let (Some(a), Some(b)) = (trap_at(1, 1), trap_at(2, 1)) {
        seq.gate(cz, vec![vec![a, b]], 1.0).wait_all(0.3);
    }
    if let Some(id) = atom_at(1, 1) {
        seq.set_color(id, Color::rgb(1.0, 0.55, 0.1), Some(1.0));
    }
    if let Some(id) = atom_at(2, 2) {
        seq.lose(id, 1.0);
    }

    scene.append(&seq).expect("demo sequence compiles");
    scene
}
