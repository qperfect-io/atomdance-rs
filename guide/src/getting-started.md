# Getting started

## Adding the dependency

The crates are not (yet) published on crates.io.  Add them as path or git
dependencies:

```toml
[dependencies]
atomdance-scene  = { path = "../atomdance-rs/crates/atomdance-scene" }
atomdance-render = { path = "../atomdance-rs/crates/atomdance-render" }
atomdance-viewer = { path = "../atomdance-rs/crates/atomdance-viewer" }
```

## Creating a scene

A `Scene` is the root container for all traps, atoms, shapes, and the camera.

```rust
use atomdance_scene::{Scene, Trap, TrapKind, Atom};
use glam::Vec3;

let mut scene = Scene::new();

// Add a static trap.
let trap_id = scene.add_trap(Trap::new(Vec3::new(2.0, 0.0, 0.0), TrapKind::Static));

// Add an atom at the same position.
let atom_id = scene.add_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0)));
```

Entity creation returns a typed handle (`TrapId`, `AtomId`, `ShapeId`).
These are lightweight `slotmap` keys — O(1) access, safe after removal.

## Accessing entities

```rust
if let Some(trap) = scene.trap(trap_id) {
    println!("position: {:?}", trap.position);
}

// Mutable access for direct modification.
if let Some(trap) = scene.trap_mut(trap_id) {
    trap.position = Vec3::new(5.0, 0.0, 0.0);
}
```

## Iterating

```rust
for (id, trap) in scene.traps() {
    println!("{id:?} at {:?}", trap.position);
}

for (id, atom) in scene.atoms() {
    println!("{id:?} visible={}", atom.visible);
}
```

## Applying a theme

The scene owns a `Theme` that drives every entity's default appearance.
Atoms and traps hold per-field `Option<T>` overrides — `None` fields
resolve from the theme, `Some(x)` fields stay put — so you can let the
theme drive most visuals and only customise what you need.

Two methods swap the theme:

```rust
use atomdance_scene::Theme;

// `set_theme` swaps the theme while **preserving** per-entity overrides.
// Default-styled atoms and traps (and anything a Sequence spawns) pick up
// the new theme automatically. A red ancilla stays red; its radius and
// glow follow the new theme.
scene.set_theme(Theme::light());

// `apply_theme` additionally **clears every override** on existing
// entities — a full reset to the theme's defaults. Use this when you want
// to undo per-entity customisation.
scene.apply_theme(Theme::dark());
```

Schematic presets: `Theme::dark()` (the default for a new `Scene`),
`Theme::light()`, `Theme::tight_dark()`, `Theme::tight_light()`,
`Theme::high_contrast()`.

Camera presets: `Theme::ccd_fluorescence()`, `Theme::ccd_fluorescence_on_white()`,
`Theme::ccd_fluorescence_negative()`, and their EMCCD versions
`Theme::ccd_emccd()`, `Theme::ccd_emccd_on_white()`, `Theme::ccd_emccd_negative()` — see
[Camera simulation](./camera.md).

`Theme::ccd_dark()` and `Theme::ccd_light()` are kept as legacy aliases
(`ccd_dark` → `ccd_fluorescence`, `ccd_light` → `ccd_fluorescence_on_white`).

The background colour and `DrawMode` (schematic vs CCD) are both derived
from the theme, so a single `set_theme` call keeps everything in sync.

## Fitting the camera

`fit_to_content` adjusts the orthographic camera so every visible entity is
in frame.  The padding argument adds extra space around the edges (in world
units).

```rust
scene.fit_to_content(2.0);
```

## Opening the viewer

The viewer opens an interactive window on a background thread.  You share
the scene through `Arc<Mutex<Scene>>` — mutations from the main thread
appear immediately.

```rust
use std::sync::{Arc, Mutex};
use atomdance_viewer::Viewer;

let shared = Arc::new(Mutex::new(scene));
let mut viewer = Viewer::open(shared.clone());

// Mutate the scene while the viewer is open.
{
    let mut scene = shared.lock().unwrap();
    scene.set_atom_position(atom_id, Vec3::new(5.0, 3.0, 0.0));
}

// Block until the user closes the window.
viewer.wait();
```
