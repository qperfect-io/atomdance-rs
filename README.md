# AtomDance

AtomDance draws neutral-atom quantum computing scenes: traps, atoms, tweezers,
AODs, zones and gates, animated along a schedule. It is a renderer, not a
simulator: your code says what happens, and AtomDance draws it, live in a
window, offscreen to PNG or video, or as SVG.

This repository holds the Rust core. The same library is available from
[Python](https://github.com/qperfect-io/atomdance-python) and
[the browser](https://github.com/qperfect-io/atomdance-web).

## Install

```sh
cargo add atomdance
```

## Example

```rust
use atomdance::glam::Vec3;
use atomdance::{Atom, Scene, Trap, TrapKind};

let mut scene = Scene::new();

// One world unit is one micrometre.
scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
scene.add_atom(Atom::new(Vec3::ZERO));

atomdance::render::render_png(&scene, std::path::Path::new("scene.png"), 800, 600)?;
```

## Crates

| Crate | What it is |
|-------|------------|
| `atomdance` | The entry point: re-exports the crates below, selected by feature |
| `atomdance-scene` | The scene model: entities, sequences, timeline. No GPU, no I/O |
| `atomdance-render` | wgpu rendering to RGBA, PNG, video and SVG |
| `atomdance-viewer` | A standalone interactive window |
| `atomdance-app` | Helpers for embedding a scene in an egui/eframe app |
| `atomdance-schedule` | A flat, absolute schedule interchange format |

API documentation is on [docs.rs](https://docs.rs/atomdance).

## Issues and contributing

All AtomDance repositories share one issue tracker:
<https://github.com/qperfect-io/atomdance/issues>. See
[CONTRIBUTING.md](CONTRIBUTING.md) for how to build, test and send changes.

## Citing

If you use AtomDance in your work, please cite it; see
[CITATION.cff](CITATION.cff).

## Licence

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
