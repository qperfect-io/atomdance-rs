# Rendering & viewer

## Interactive viewer

The `atomdance-viewer` crate opens a winit + wgpu window on a background
thread.  The scene is shared through `Arc<Mutex<Scene>>`.

```rust
use std::sync::{Arc, Mutex};
use atomdance_viewer::Viewer;

let shared = Arc::new(Mutex::new(scene));
let mut viewer = Viewer::open(shared.clone());

// The viewer renders the scene continuously.  Any mutation you make
// through the Arc<Mutex> appears on the next frame.
```

### Blocking until close

```rust
viewer.wait();   // consumes the handle, blocks until the window closes
```

### Polling events

```rust
use atomdance_viewer::ViewerEvent;

while viewer.is_open() {
    for event in viewer.drain_events() {
        match event {
            ViewerEvent::EntityClicked(entity_ref) => { /* ... */ }
            ViewerEvent::BackgroundClicked { world_x, world_y } => { /* ... */ }
            ViewerEvent::EntityHovered(entity_ref) => { /* ... */ }
            ViewerEvent::HoverCleared => { /* ... */ }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(16));
}
```

### Keyboard shortcuts

| Key | Action |
|-----|--------|
| Space | Play / pause timeline |
| Left / Right | Seek ±0.5 seconds |
| Up / Down | Change playback speed |
| , / . (or Page Up / Page Down) | Pause and step to the previous / next instruction |
| R | Seek to start |
| C | Clear playback |
| Escape | Close window |

### Draw modes

The viewer supports different draw modes.  The default is flat schematic
rendering.  Camera mode (`DrawMode::Ccd`) replaces the atoms by a simulated
fluorescence image — see [Camera simulation](./camera.md):

```rust
use atomdance_scene::{DrawMode, Theme};

// Bright atoms on dark, as a fluorescence camera records them.
let draw_mode = Theme::ccd_fluorescence().draw_mode();
let viewer = Viewer::open_with_mode(shared.clone(), draw_mode);
```

Camera presets via `Theme`: `ccd_fluorescence()`,
`ccd_fluorescence_on_white()` (white background, same physics — useful for
papers), `ccd_fluorescence_negative()` (colour-inverted frame) and
`ccd_emccd()`, `ccd_emccd_on_white()`, `ccd_emccd_negative()` (the same
looks with an EMCCD camera instead of the default qCMOS). For full
control, build a `CcdParams` and wrap it with `DrawMode::Ccd(params)`.

### Custom UI (`ui_hook`)

The viewer uses egui internally for the timeline scrubber.  External
crates can layer on their own menus, side panels, or modal windows by
passing a callback in [`ViewerConfig::ui_hook`]:

```rust
use std::sync::Arc;
use atomdance_viewer::{egui, Viewer, ViewerConfig};

let config = ViewerConfig {
    ui_hook: Some(Arc::new(|ctx: &egui::Context, scene: &mut Scene| {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("Reset camera").clicked() {
                        scene.fit_to_content(1.0);
                        ui.close();
                    }
                });
            });
        });
    })),
    ..ViewerConfig::default()
};

let viewer = Viewer::open_full(shared.clone(), config, DrawMode::Default);
```

The hook runs once per frame, **before** the built-in scrubber, while
holding the scene lock — so it can freely mutate the scene.  Use
`atomdance_viewer::egui` as shown above to ensure you pin exactly the
egui version the viewer was built against (different versions give
opaque type-mismatch errors).

The [`atomdance-player`][player] binary in `atomdance-utils` is built
on top of this hook — look there for a larger worked example (File
menu, floating Info window, sequence picker, status ribbon for
background export threads).

[`ViewerConfig::ui_hook`]: https://docs.rs/atomdance-viewer/latest/atomdance_viewer/struct.ViewerConfig.html#structfield.ui_hook
[player]: https://gitlab.com/qperfect/atomdance-utils

## Off-screen rendering

Render without opening a window using the `atomdance-render` crate directly.

```rust
use atomdance_render::{SceneRenderer, RenderData, create_headless_device, OFFSCREEN_FORMAT};
use atomdance_scene::{Scene, Color, DrawMode};

let (device, queue) = create_headless_device();
let mut renderer = SceneRenderer::new(&device, OFFSCREEN_FORMAT);

let data = RenderData::extract(&scene, 1920.0, 1080.0);
let rgba: Vec<u8> = renderer.render_to_rgba(
    &device, &queue, &data,
    &DrawMode::default(),
    1920, 1080,
    Color::rgb(0.12, 0.12, 0.14),
);
// rgba is a 1920×1080×4 RGBA pixel buffer.
```

## HUD: clock, progress bar, minimap

`Scene::set_hud` adds screen-space overlays that the viewer and the off-screen
renderer draw on top of the scene: an elapsed-time clock, a progress bar and a
schematic minimap with the camera's view outlined. The minimap has a fixed
field of view, `HudMinimap::region` or by default the authored figure, and the
view outline moves across it. The HUD is saved with the scene; SVG export
leaves it out.

```rust
use atomdance_scene::{Hud, HudClock, HudCorner, HudMinimap, HudProgress};

scene.set_hud(Hud {
    clock: Some(HudClock { show_total: true, ..Default::default() }),
    progress: Some(HudProgress::default()),
    minimap: Some(HudMinimap { corner: HudCorner::BottomRight, ..Default::default() }),
});
```

A host that draws chrome over the edges of the scene passes the part left
visible, so the HUD stays clear of it: `Scene::hud_overlays_in(w, h, area)` or
`RenderData::extract_with_hud_area`. The viewer does this for its rulers,
scrubber and status bar.

## SVG export

```rust
use atomdance_render::{export_svg, SvgOptions};

let svg_string = export_svg(&scene, &SvgOptions {
    width: 800.0,
    height: 600.0,
    ..Default::default()
});

std::fs::write("scene.svg", &svg_string).unwrap();
```

## Video export

Video export works by ticking playback at a fixed dt, rendering each
frame to an RGBA buffer, and piping the raw bytes into `ffmpeg`.  Two
ready-made paths:

- **From the FFI / language wrappers** — `export_video()` on the
  Python / Julia `Scene` class runs the loop end to end. See the
  wrapper documentation for arguments (output path, width, height, fps,
  duration, speed).
- **From a saved document** — `atomdance-player --export-video` in
  [atomdance-utils] takes a `.adm` file and produces an MP4 with no
  user code required. This is usually the easiest path for publishing
  a finished animation.

To roll your own loop in Rust, the ingredients are
[`SceneRenderer::render_to_rgba`] (one frame → one RGBA buffer) and
`scene.advance(dt)` in between, with `ffmpeg -f rawvideo -pix_fmt rgba …`
consuming the bytes over a pipe.

[atomdance-utils]: https://gitlab.com/qperfect/atomdance-utils
[`SceneRenderer::render_to_rgba`]: https://docs.rs/atomdance-render/latest/atomdance_render/struct.SceneRenderer.html#method.render_to_rgba
