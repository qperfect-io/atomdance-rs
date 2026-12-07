# Crate architecture

## Dependency graph

```text
atomdance-scene        pure Rust, no rendering, no I/O
       │
       ▼
atomdance-render       wgpu GPU backend (instanced SDF, offscreen RGBA, SVG)
     │       │
     ▼       ▼
atomdance-  atomdance-viewer   standalone winit window, Arc<Mutex<Scene>>
  app           │
(egui)          ▼
          atomdance-ffi        C-ABI: scene + viewer + offscreen rendering
```

## atomdance-scene

The core crate.  Pure Rust, no dependencies on rendering or windowing.
Contains:

- **Entity types** — `Trap`, `Atom`, `Shape`, `Camera`, with typed IDs.
- **Scene** — a base `Frame` + one append-only session `Timeline` + a cursor; the displayed entities are derived (`base ⊕ timeline @ cursor`), backed by `slotmap`. No deep hierarchy.
- **Frame** — one static moment (entities + camera + theme); the scene's base and the serialisable still.
- **Sequence** — declarative instruction builder for multi-step workflows.
- **Timeline** — the session's timed events: sequences and `animate_*` tweens (`Transition`, `Easing`) both append here. Seekable, with motion profiles.
- **First-class objects** — `Aod`, `Zone`, `Axis`, `ScaleBar`, `Grid` (the `SceneObject` trait, `objects.rs`). `Aod` is a tone-defined spot overlay: an `anchor` plus `x_tones`/`y_tones` offsets, drawn through the trap render path. It owns no shapes and generates no traps. Create it with `Scene::add_aod` and drive it on the timeline's Aod channel (`AodTurnOn`, `AodSweepX`/`AodSweepY`/`AodSweep`, `AodTurnOff`), folded by `aod_schedule`.
- **Helpers** — `Theme`, validation, hit testing, selection.

This crate is the one you use if you're building a custom Rust application
on top of atomdance.

## atomdance-render

GPU rendering via wgpu.  Completely decoupled from windowing — it renders to
any `wgpu::TextureView`.

- `SceneRenderer` manages GPU pipelines and instance buffers.
- `RenderData::extract(&scene, w, h)` prepares draw data from a Scene.
- `render_frame()` draws to a provided texture view.
- `render_to_rgba()` renders to an offscreen RGBA pixel buffer.
- `create_headless_device()` creates a GPU device without a window.
- SVG export via `export_svg()`.

Rendering uses instanced SDF (signed distance field) primitives.  Each entity
is a single instanced quad evaluated in the fragment shader — circles, rings,
squares, diamonds, and text glyphs are all drawn this way.

## atomdance-viewer

Opens an interactive window on a **background thread**.  The caller and the
viewer share the scene through `Arc<Mutex<Scene>>`.

- Built-in camera controls (pan, zoom, scroll).
- Built-in timeline scrubber (play/pause/seek/speed).
- Event polling for clicks and hover.
- Keyboard shortcuts for playback control.

The viewer acquires the scene lock briefly each frame to extract render data,
so the main thread can mutate the scene freely between frames.

## atomdance-ffi

C-ABI layer wrapping `Scene` in `Arc<Mutex<Scene>>` (`SharedScene`).  Every
FFI function locks the scene, calls the corresponding Rust method, and
returns.  This is what Python (ctypes) and Julia (ccall) bind to.

The FFI crate is not meant for direct Rust consumption — use `atomdance-scene`
and `atomdance-viewer` directly instead.

## atomdance-app

A demo application that opens the viewer with an egui sidebar for
interactive experimentation.  Not a library crate.
