# Changelog

## v1.0.1 - 2026-12-08

### Changed
- The crates are published to crates.io from GitHub Actions with Trusted
  Publishing. No change to the code.

## v1.0.0 - 2026-12-07

### Changed
- First stable release. From here on, breaking changes to the public Rust API
  or the saved document format come only with a new major version.
- AtomDance is open source under the Apache-2.0 licence.

### Added
- `atomdance`, a top-level crate that re-exports the scene model and, by
  feature, the renderer, viewer, app helpers and schedule format.
- `atomdance_app::run_with` launches like `run` and lets the caller adjust the
  window first, for example to set its icon and app id.

## v0.24.1 - 2026-12-06

### Changed
- A gate fire names the gate above every group it acts on, not once per
  fire, so each pair says which gate it is wherever one looks. A fire in a
  zone still lights the zone.

### Fixed
- Translucent dashed strokes draw each dash as one strip, so the joints
  inside a dash no longer overlap and show darker spots.

## v0.24.0 - 2026-12-03

### Added
- C API: `atomdance_scene_render_png` renders like
  `atomdance_scene_render_to_buffer` and returns PNG bytes (free with
  `atomdance_bytes_free`), so the wrappers need no PNG encoder of their own.
  `atomdance_render::encode_png` encodes an RGBA buffer in memory.
- C API: `atomdance_scene_set_theme_name` and
  `atomdance_scene_apply_theme_name` pick a preset by name through
  `Theme::by_name`, aliases included; an unknown name returns 0 with an
  `InvalidArg` status. The wrappers use them instead of their own name tables.
- `atomdance_render::read_rgba` and `readback_buffer` copy a texture back to
  the CPU as tightly packed RGBA rows, the readback the 2D and 3D renderers
  use, for hosts that render into their own textures.
- `atomdance_render::pick_surface_format` chooses a window surface format the
  way the viewer does: non-sRGB first, so on-screen blending matches the PNG,
  video and SVG exports.
- `Layer::draws_under_entities` says whether a shape layer draws before
  traps and atoms; the 2D, 3D and SVG renderers share it.
- `atomdance_render::clear_color` turns a scene colour into a render target's
  clear colour, and `atomdance_render::request_gpu` requests an adapter (able
  to present to a given surface) and a device on it, returning an error when
  there is no suitable GPU.
- `CameraMode::pan_pixels` drags an orthographic view by a pixel delta,
  following the camera's rotation, and `CameraMode::zoom_by` scales its zoom
  within one clamp. `FreeCamera` (viewer, Composer) uses both.
- `Scene::member_exists` tells whether a group member (atom, trap or group) is
  in the scene. The C API's group calls use it.
- `atomdance_render::NO_GPU` starts the export error for a missing GPU, so a
  caller can tell it from an ffmpeg or file error.
- `Scene::resolve_doc_track` resolves a document target (`EntityId`) to a
  live entity's track, by key and then by label. Schedule ops use it, so a
  schedule can now target an atom or trap by its label
  (`EntityId::atom_named`), as trajectories already could.
- `Theme::PRESETS` lists the bundled themes with their names and menu labels,
  and `Theme::by_name` looks one up by name or alias.
- `atomdance_viewer::hud_menu`, the egui menu that toggles and places the HUD
  parts, shared by the player and the Composer.
- `Transport::play` and `play_pause` rewind a finished timeline before playing.
  `Scene::seek_step` (the arrow-key seek amount) and `Scene::format_time` (a
  time with the scene's unit) are the viewer's rules, public so other apps
  share them.
- `atomdance_scene::ticks`: the 1/2/5 tick step, label precision and nm/µm/mm/m
  length labels used by the viewer's rulers and Gantt panel, for other apps to
  share.
  `ticks::format_length_fine` labels a cursor readout in the axis's unit with
  finer precision.
- `Scene::fit_to_content_in` and `Camera::fit_to_bounds_in` fit the camera to a
  viewport of a given shape. The viewer fits to its window, so wide content no
  longer gets cut off in a portrait window.
- `Document::from_bytes` opens a saved document in either format, picked from
  its content rather than the file extension. JSON saved with a UTF-8
  byte-order mark loads too.
- `atomdance_render::scene_labels` lists the scene's world-space text (text
  shapes, gate labels, atom and trap labels) as the renderers place it.
  `atomdance-app` paints its text from it.
- `atomdance_render::export_video` and `render_png` (with the `native`
  feature) export a scene to video through ffmpeg and to PNG, in the scene's
  own draw mode with 4× MSAA. `FfmpegSink` is the ffmpeg pipe they share with
  the C API. `atomdance_app::export_video` now calls `export_video`.
- `ViewerConfig::show_inspector` (off by default; `I` toggles the dock) and
  `ViewerConfig::show_mark`, which hides the small AtomDance mark for
  embedders.
- `?` opens the list of keyboard shortcuts and clicking the mark opens an
  About dialog; Escape closes them first.
- `Sequence::move_tweezer_to`, `move_atom_to` and `move_trap_to` move an entity
  to an absolute position. They take an optional `Profile` and compile to an
  ordinary relative move, with the delta taken from the entity's position at
  that point of its lane. `move_atom_to` on an atom whose position is decided
  at playback (bound to an AOD tone, or after a smart pickup) fails with the new
  `CompileError::UnknownPosition`.
- FFI: `atomdance_sequence_move_tweezer_to`, `atomdance_sequence_move_atom_to`,
  `atomdance_sequence_move_trap_to`, with the same arguments as the relative
  moves.
- FFI: perspective camera and camera read-back,
  `atomdance_scene_set_camera_perspective` (validates its arguments and
  reports `InvalidArg`) and `atomdance_scene_get_camera`.
- FFI: custom themes as JSON, `atomdance_scene_theme_json`,
  `atomdance_scene_set_theme_json` and `atomdance_scene_apply_theme_json`; and
  the background colour, `atomdance_scene_set_background` and
  `atomdance_scene_get_background`.
- FFI: resolved entity styles as JSON, `atomdance_scene_atom_style_json` and
  `atomdance_scene_trap_style_json` (null and `InvalidId` for a missing
  entity). `ResolvedAtomStyle` and `ResolvedTrapStyle` are serialisable.
- FFI: instruction stepping, `atomdance_scene_instruction_starts`,
  `atomdance_scene_timeline_step_starts`, `atomdance_scene_next_instruction`
  and `atomdance_scene_prev_instruction`.
- FFI: `atomdance_scene_stop` bakes the frame at the cursor into the base
  (`Scene::stop`). `atomdance_scene_stop_timeline` keeps its behaviour: it
  drops the timeline and rewinds to the base.
- FFI: `atomdance_{scene,sequence,timeline}_spawn_{atom,trap,shape}_from[_at]`
  spawn a copy of an entity from any scene, so a spawned atom, trap or shape
  takes the full style, label and role of an added one, and every shape kind
  can be spawned. `atomdance_scene_despawn_{atom,trap,shape}_ref_at` and
  `atomdance_timeline_despawn_{atom,trap,shape}_ref` take a ref kind, so they
  also despawn scene-owned entities.

### Changed
- `Timeline::tracks` is a `BTreeMap` (and `TrackId`, `AtomRef`, `TrapRef`,
  `ShapeRef` implement `Ord`), so tracks iterate and save in a fixed order.
- The CCD diffraction kernel is built with a complex matrix product
  (`matrixmultiply`), 2-3x faster for the same result.
- C API: sequence, timeline, AOD and gate calls given a null handle record an
  `InvalidHandle` status, as scene calls already did.
- C API: the `atomdance_timeline_*` insert calls clear the status first, so a
  `false` with an OK status is always an overlap.
- C API: `atomdance_scale_bar_create` takes `center_z` and a separate label
  colour (`label_r..label_a`, before `label_offset`), and
  `atomdance_grid_create` takes `origin_z`. ABI break for C callers;
  the next `AtomDance_jll` built from this must be 0.3.0, since released
  AtomDance.jl versions accept any 0.2.x artifact.
- `EventCategory`, `ZoneRole`, `AxisKind`, `CcdBackground` and
  `CcdForeground` are generated from `enums.toml`, like `TrapKind` and
  `Easing`. They now derive `Default`, `Hash` and `Ord` and convert from
  their `u32` wire value with `From<u32>`. The manifest also lists the wire
  values of `Curve`, `Sensor`, the move budget kind and the C API status
  codes, which the Python and Julia wrappers generate from it.
- The viewer closes its window and logs an error when there is no suitable
  GPU, instead of panicking on its event-loop thread.
- `atomdance_app::color_to_egui` rounds and clamps like the viewer, so a
  channel of 0.5 becomes 128 instead of 127.
- Gantt bar text in the viewer picks black or white with the same rule as
  `Color::contrast_ink`, so mid-light bars switch to black ink a little
  sooner.
- `atomdance_scene_export_video` no longer sets up the off-screen GPU used by
  `render_to_buffer` just to check for a GPU. The exporter's own device
  creation reports a missing GPU (`GpuFailure`).
- Atom and trap labels in the viewer, PNG and video export and the 3D view
  honour their `anchor`, so a default label is centred on its entity instead
  of starting at it, as the Composer already drew it. This moves every label
  made through the C API, Python or Julia, which create centred labels with no
  offset and can't set either yet.
- The viewer window is redesigned to match the web player. A context line
  on top shows the scene counts, the view, what is under the cursor, and
  buttons for the view toggles. An inspector dock on the right shows the
  selection and the operations running now and next, plus the scene's facts
  and display settings. At the bottom, a transport row (step, play, time,
  scrub bar with instruction ticks, speed presets) sits over the Gantt chart
  lanes. Lane bars are tinted while idle and fill solid while running. The
  playhead is a blue line with its time on the ruler. Click an atom, a trap
  or a lane bar to inspect it.
- The chrome is dark or light to match the scene's background, and its text
  is 13 px (Ctrl +/- scales it).
- The status bar became the context line; `ViewerConfig::show_status_bar`
  still turns it off.
- Selecting in the viewer: hovering an atom, trap or shape frames it in
  quiet corner brackets and shows a pointing cursor; the selection is framed
  in blue and, while the inspector is hidden, an atom or trap is named
  beside it. Clicking the
  selection again selects what lies beneath it (the trap under an atom).
  Escape clears the selection before it closes the window. Hovering a lane
  bar outlines it.
- Hover and click find an entity within 6 px of its edge at any zoom, and
  use the camera on screen, so they stay right after a pan or zoom in 2D.
- `despawn` works on any atom, trap or shape. A scene-owned one is hidden from
  that time on (with the same optional fade) and stays in the base frame, so
  seeking earlier shows it again. `Timeline::despawn_*` and
  `Scene::despawn_*_at` take `impl Into<AtomRef>` (etc.), so they accept scene
  ids as well as spawn handles; existing calls compile unchanged.
- Smart pickups, gate overlays and trajectory trails skip hidden atoms (and
  gate overlays hidden traps), as picking and the spatial queries already did.
- CCD noise is sampled with `rand_distr`. Statistics and per-seed
  determinism are unchanged, but a given seed now draws a different noise
  pattern than before.

### Fixed
- An atom lost (or hidden after a fade) at the very end of a sequence is
  hidden when the cursor is at the end. `total_duration` now rounds up when
  narrowed to `f32`, so seeking to it passes every segment. Timelines loaded
  from older files are raised to their last segment too.
- Sequence-spawned entities get the same ids, iteration order and draw order
  on every run, and when two carriers grab the same atom at the same instant
  the same one wins every run. Both depended on hash-map order.
- FFI list getters (`atomdance_scene_pick`, `get_selected`, `overlapping_*`,
  `*_outside_rect`, `atoms_inside_rect`, `get_entity_ids`,
  `get_binding_conflicts`, `atomdance_zone_atoms_inside`, the zone label and
  grid calls) accept null output buffers: nothing is written and they return 0.
  They used to write through the null pointer.
- `atomdance_waypoint_create` and `atomdance_waypoint_set_label` treat an empty
  label as no label, like zone and entity labels. They used to store an empty one.
- The viewer's rulers show their tick marks. They were drawn on the scene
  side of the ruler's edge and clipped away, leaving only the labels.
- Dragging a rotated 2D camera in the viewer and the Composer moves the
  scene with the pointer; it used to slide along the unrotated axes.
- Group calls record why they did nothing. An unknown group or member sets
  `InvalidId` (`atomdance_scene_create_group`, `add_to_group`,
  `remove_from_group`, `set_group_anchor`, `move_group_in`, the group
  turn-on/off and pickup calls, `group_anchor_position`); an empty member list,
  a member that would form a cycle, or anchoring to a non-member sets
  `InvalidArg`. Adding an existing member or removing a non-member stays a
  no-op with status `Ok`.
- `atomdance_scene_export_video` (Python and Julia `export_video`) renders
  through `atomdance_render::export_video`: playback advances instead of
  seeking, so trajectory trails show in the video, and frames get 4× MSAA like
  the player's exports. `set_render_msaa` no longer applies to video. The video
  is made from a copy of the scene, which keeps its cursor, queued events and
  trails, and stays unlocked while the video encodes.
  `atomdance_render::export_video_on` takes the clear colour the C call passes.
- `atomdance_render::export_video` covers the whole timeline when the scene's
  time scale is not 1. It used to stop early or pad with a still frame. Trails
  in the video start empty.
- A negative or non-finite `Sequence::wait` / `wait_all` duration is treated
  as no wait. It used to move the entity's lane back in time, or (NaN) make
  every later time and the timeline duration NaN.
- `.adm` files saved by v0.12 to v0.15 load again. They fail with "Option
  discriminant" since v0.16, which changed the binary layout without a format
  version bump. JSON files were not affected.
- `atomdance_scene_export_svg` records an `Internal` status when the SVG
  contains a NUL byte from a text shape, instead of returning null with the
  status still `Ok`.
- SVG export draws what the screen draws: polygon shapes (zone outlines), trap
  marker shapes, AOD spots and tone lines, atom and trap labels, and text
  anchors. An atom border is as wide as on screen (its width is in world
  units, not a fraction of the radius), and a translucent waypoint is no
  longer faded twice.
- Video export from `atomdance_app::export_video` and
  `atomdance_scene_export_video` rounds an odd width or height down to even.
  libx264 rejects odd sizes, so these exports used to fail with only
  "ffmpeg exited with an error".
- Hidden atoms and traps no longer show their labels in the viewer, PNG and
  video export, the 3D view or `atomdance-app`.
- `Sequence::move_trap` and `move_trap_path` carry a bound atom the way
  `move_tweezer` does. The atom used to stay bound after `unbind` and follow
  later moves of the trap.
- FFI: `atomdance_helpers_create_trap_tensor_grid` accepts null position
  arrays instead of building a slice from a null pointer.
- FFI: `atomdance_scene_export_video` rejects a speed or duration that is not
  positive and finite (a zero speed used to render for hours), renders the last
  partial frame, restores the cursor, and sets an error status on every
  failure.
- FFI: the AOD, gate, axis, scale bar, grid and waypoint setters and
  removals, `atomdance_scene_remove_group`, `atomdance_scene_remove_role`,
  `atomdance_zone_remove` and the entity label setters set `InvalidId` on a
  stale id. They returned `false` (or nothing) with the status left at `Ok`.
- A sequence now tracks a bound atom through `tweezer_on`, so later moves on
  that atom start from where the tweezer took it.
- Guide: sequence snippets that used a relative move as if it were absolute,
  and the removed `pickup(tweezer, atom)` / `drop` calls.
- `Scene::clear` also removes groups, waypoints and roles. They used to
  survive, with groups pointing at removed atoms.
- `Scene::stop`, `commit`, `reset_playback` and `restore` drop the gate
  overlays of the old cursor. They stayed in `gate_overlays()`, and were
  drawn, until the next `seek` or `advance`.
- `Sequence` spawn, despawn, show, hide and `lose` treat a fade that is zero,
  negative or NaN as no fade, as `Timeline` and `Scene` already did. A
  negative fade moved the entity's lane back in time, and a NaN one made the
  timeline duration NaN.
- An AOD added with a timeline attached carries the atoms bound to its tones
  and shows in the path preview. Its tones used to grow by the sweep again
  on every seek, and the atoms stayed put.
- `edit_aod` and `edit_group` with a timeline attached edit the authored
  object, so the next seek keeps the edit instead of reverting it.
- `Scene::base_frame` (and so `to_document`) keeps edits made after the
  timeline attached to fields the timeline does not animate, such as an
  atom's radius. It used to save the values from when the timeline attached.
- An animated trap colour rewinds on seek: seeking back before the animation
  shows the authored colour again, and saving no longer stores the animated
  colour as the trap's own.
- `add_to_group`, `remove_from_group` and `set_group_anchor` with a timeline
  attached update the group that carry reads, so a later move of the group
  carries the new members.
- Recorded atom trails in the 2D view follow diagonal moves. Each segment
  used to be drawn as a horizontal or vertical bar along its longer axis.

### Removed
- C API: the legacy shape-only helpers. Use the stored objects instead:
  - `atomdance_zone_create_with_grid` → `atomdance_helpers_create_trap_grid`
    + `atomdance_zone_from_traps` (or `atomdance_zone_create_grid`).
  - `atomdance_zone_create_from_traps` → `atomdance_zone_from_traps`.
  - `atomdance_zone_recompute_area` → stored zones recompute their outline
    on every edit.
  - `atomdance_zone_add_labels` → no C replacement; it had no callers.
    `Zone::add_labels` remains in Rust.
  - `atomdance_helpers_create_axis` → `atomdance_axis_create`.
  - `atomdance_helpers_create_scale_bar` → `atomdance_scale_bar_create`.
  - `atomdance_helpers_create_grid_lines` → `atomdance_grid_create`.
- `CompileError::CannotDespawnSceneOwned`: despawning a scene-owned entity no
  longer fails.

### Fixed
- Default stroke widths are sized in world units, as the renderer draws
  them: 0.03 for a shape's default stroke, 0.04 for an axis and 0.05 for a
  scale bar. They were 1.0, 1.5 and 2.0, which drew an axis or a line as a
  band wider than a trap.

### Fixed
- `Sequence::from_json` loads a sequence that spawns entities. It failed
  with "inconsistent occupation in Slot"; the JSON it reads is unchanged.

## v0.23.0 - 2026-11-27

### Added
- `Sequence::set_shape_color` and `Sequence::set_shape_opacity`: animate a
  shape from a sequence, for example to flash a zone on a global pulse. The
  colour change recolours fill and stroke: each starts from its own colour
  and keeps its own alpha.
- Rounded rectangles: `ShapeKind::Rect::corner_radius`.
- Dashed strokes now draw on rects and polygons in the GPU renderers (they
  already did on lines, circles and in SVG).
- Text fonts: `ShapeKind::Text::{font, weight}` pick a family and a CSS-style
  weight. `atomdance_render::register_font` makes a font file available to
  every renderer and returns `false` for bytes that hold no font; native
  builds also find installed system fonts. SVG export writes `font-family`
  and `font-weight`.
- AOD tone lines: `Aod::tone_lines` draws a faint line across the view along
  each tone while the array is on.
- `GateAnimation::Ripple`: a ring on each target that grows and fades over
  the fire, in place of the outline and glow.
- FFI: `atomdance_sequence_set_shape_color`,
  `atomdance_sequence_set_shape_opacity`, `atomdance_scene_set_shape_dash`,
  `atomdance_scene_set_shape_corner_radius`, `atomdance_scene_set_shape_font`,
  `atomdance_register_font_file`, `atomdance_scene_aod_set_tone_lines`.

### Changed
- Document postcard format v9. Files from v8 and older still load, with square
  corners, Inter regular and no tone lines. JSON documents gain the
  `corner_radius`, `font`, `weight` and `tone_lines` fields; older JSON loads
  with the same defaults.
- `ShapeKind::Rect` and `ShapeKind::Text` have new fields; code that builds
  them with struct literals must set them (`corner_radius: 0.0`, `font: None`,
  `weight: DEFAULT_FONT_WEIGHT`). The same goes for the renderer's `TextItem`,
  which gains `font` and `weight`.
- Every stroke on a rect or polygon now sits outside the outline, dashed or
  not, including the stroke of a rounded rect.

## v0.22.0 - 2026-11-26

### Added
- **Gates on atoms.** A gate group can name atoms as well as traps, and can mix
  both (`GateTarget::{Trap, Atom}`). Use it for gates during an AOD carry, where
  the moving atom sits in an AOD spot rather than a trap. `Sequence::gate`,
  `Sequence::gate_in_zone` and `Scene::fire_gate_at` take any
  `Into<GateTarget>`, so trap ids still work as before.
- FFI: `atomdance_scene_fire_gate_members_at`, `atomdance_sequence_gate_members`
  and `atomdance_sequence_gate_members_in_zone` take a member-kind array next to
  the ids. The trap-only entry points are unchanged.
- Example `gate_during_carry`.

### Changed
- `SegmentKind::GateFire::groups` and `Instruction::GateFire::groups` hold
  `GateTarget`s instead of trap ids.
- Document postcard format v8. Files from v7 and older still load. JSON is
  unchanged for trap members; an atom member is written as `{"atom": key}`.

## v0.21.0 - 2026-11-20

### Added
- **3D view.** Scenes can be drawn in 3D, with atoms, traps, shapes and text
  at their real height:
  - `atomdance-render`, feature `3d`, module `scene3d`:
    `RenderData3d::extract` and `Renderer3d::render`, from any `Camera3d`
    (view and projection matrices; the view may scale the scene). Atoms are
    lit spheres with true sphere depth; traps of every marker shape are solid
    bodies (hollow when outlined) that match the 2D look from above; shapes,
    zones, move paths and gate outlines lie at their height; labels face the
    viewer; trails are lines. Translucent bodies are drawn back to front.
  - `Renderer3d::render_with` draws a host's own surroundings in the same
    render pass, sharing depth and anti-aliasing.
  - The viewer has a 3D view: `V` switches, `ViewerConfig::view_3d` opens in
    it. Navigation follows Blender (middle drag orbits, Shift + middle drag
    pans, wheel zooms; numpad 1/3/7 views, 5 perspective/orthographic, 0
    scene camera, Home frames the scene), with a navigation gizmo, a floor
    grid with x/y axis lines, the scene camera drawn as a camera outline
    while navigating freely, the HUD, and picking (hover, click, status bar).
  - `RenderData::hud_only` and `SceneRenderer::render_over` draw just the
    HUD over a frame made another way. `TextItem` is exported.
- FFI: `atomdance_viewer_open_3d`.

### Changed
- Viewer: a real play/pause button; the scrubber fills the width with the
  shortcuts behind a `?`; the status bar shortens on narrow windows; the UI
  is 20% larger (Ctrl +/- adjusts it); labels are not selectable text; a
  minimum window size.

### Fixed
- Viewer: a drag that starts on a panel no longer moves the camera.
- The circle shader takes its derivatives in uniform control flow.

## v0.20.0 - 2026-11-16

### Added
- **Move-path preview.** While an entity moves, a dashed line shows its whole
  route, from the first move of the run to the last. Moves on one entity with
  no pause between them make one path; a pause or a teleport starts a new one.
  A carried atom's path follows its carrier (tweezer, AOD tone or group).
  `Scene::set_path_preview` takes a `PathPreview` with per-kind flags
  (`atoms`, `tweezers`, `aods`) and an optional stroke. It is off by default,
  costs nothing while off, and is saved with the scene.
- `Scene::overlays`: every transient overlay for the current cursor (move
  paths, then gate outlines). The wgpu and SVG renderers draw it.
- FFI: `atomdance_scene_set_path_preview`.

### Changed
- Document format v7. Older `.adm` files still load, with the preview off;
  files saved by this version do not load in older releases.

## v0.19.1 - 2026-11-08

### Fixed
- The C header `atomdance.h` declares the Gantt functions added in v0.19.0
  (`atomdance_scene_set_gantt_json`, `atomdance_scene_gantt_json`,
  `atomdance_scene_set_hud_gantt`).

## v0.19.0 - 2026-11-07

### Added
- **Gantt charts.** `Scene::set_gantt` attaches a user-supplied chart (lanes
  of timed operations with title, description and per-operation colours) to
  show a scheduler's program next to the scene. It is saved with the scene.
- **Viewer: a Gantt panel** under the view when the scene has a chart, with a
  time ruler, hover details and click-to-seek; `G` shows or hides it.
- **`HudGantt`: the chart as a HUD strip** in exports, fitting the whole
  program or scrolling with the cursor over a time window.
- FFI: `atomdance_scene_set_gantt_json`, `atomdance_scene_gantt_json`,
  `atomdance_scene_set_hud_gantt`.

### Changed
- Document format v6. Older `.adm` files still load; files saved by this
  version do not load in older releases.

### Fixed
- **Viewer: the free camera's scripted-frame outline stays off the panels**
  (scrubber, rulers, status bar) instead of being drawn over them.
  `FreeCamera::end_clipped` takes the uncovered area to clip to.

## v0.18.1 - 2026-11-07

### Fixed
- **Viewer: click or drag the timeline bar to seek.** It was a progress bar
  that ignored the mouse; it now seeks and pauses, like `Viewer::seek`.
- **Viewer: Left/Right step half a second of playback**, scaled by
  `time_scale`, instead of a fixed 0.5 scene units. Shift steps 5 % of the
  timeline.
- **Viewer: times are labelled in the scene's time unit** in the scrubber and
  the status bar, as the HUD clock does, instead of always in seconds.

### Changed
- **Viewer: stepping to the previous or next instruction plays the motion in
  between** at 5× speed (at most one second per step) instead of cutting to
  it. Pressing again during a step continues to the following instruction.

## v0.18.0 - 2026-11-06

### Added
- **Viewer: `H` shows or hides the HUD.** A scene without a HUD gets the
  default clock, progress bar and minimap; a hidden HUD comes back as it was.

### Changed
- **Timeline segment times are `f64`.** `Segment::start`/`duration` (and
  `AodOp` times) are `f64`, so ordering, overlap and touching boundaries stay
  exact on long programs. Before, an `f32` step reached 62.5 ns at 1 s (in µs),
  and a segment whose start and duration were rounded separately could be
  refused as overlapping its predecessor. The time arguments of the timeline
  queries (`motion_at`, `active_at`, `ops_in`, `aod_schedule::state_at`, …) and
  `TimeModel::to_scene`/`span_to_scene`/`to_ticks` take or return `f64`;
  `Timeline::end` gives the exact schedule end. The scene cursor and values
  inside a segment stay `f32`. Rust code that builds segments needs updating.
- **C ABI: timeline segment times are `double`.** `atomdance_timeline_move`,
  `_color`, `_opacity`, `_intensity`, `_visibility`, `_camera_center`,
  `_camera_zoom` and `_camera_rotation` take `start`/`duration` (or `time`) as
  `double`; `atomdance_timeline_track_duration` returns `double` and
  `atomdance_timeline_ops_count` takes `double` bounds. The Python and Julia
  wrappers update in lockstep.
- **Document format v5.** JSON documents are unchanged; `.adm` (postcard) files
  now store segment times as `f64`. v4 files of both kinds still load.

### Fixed
- **The viewer crashed on its first frame in debug builds** (egui 0.37 asserts
  that texture updates are not dropped unapplied), and showed boxes instead of
  text: egui 0.37 no longer bundles fonts by default. The workspace now enables
  egui's `monochrome_emoji_fonts`, which brings back the text and symbol fonts
  of egui 0.34.

## v0.17.0 - 2026-11-03

### Changed
- **Dependencies updated:** egui/eframe 0.37, wgpu 30, glam 0.34, glyphon
  0.12 (cosmic-text 0.19), rand 0.10, pollster 1.0. glam types appear in the
  public API, so downstream crates move to glam 0.34 with it. A
  `ViewerUiHook` that adds panels now goes through the root `Ui`:
  `ctx.root_ui(|ui| egui::Panel::left("id").show(ui, …))`.

## v0.16.0 - 2026-11-03

### Changed
- **The camera mode is a microscope model with physical parameters.**
  `CcdParams` now describes the optics (`wavelength`, `numerical_aperture`,
  `magnification`, `transmission`, `psf`, `aberrations`, `focus_z`), the
  emission (`scattering_rate`, `exposure`) and the sensor (`sensor`,
  `pixel_pitch`, `quantum_efficiency`, `read_noise`, `background_level`,
  `well_depth`); the pixel size, the photoelectrons per atom and the spot
  width derive from them. `pixel_size`, `psf_sigma`, `atom_brightness` and
  `excess_noise_factor` are gone. Defaults describe Rb at 780 nm through an
  NA 0.5 objective onto a qCMOS camera; `CcdParams::emccd()` is an EMCCD
  preset. The C ABI `atomdance_scene_set_draw_mode_ccd` /
  `atomdance_scene_get_ccd_params` change with it.
- **The PSF is computed by diffraction.** `Psf::Diffraction` (default) takes
  the Fourier transform of the objective pupil with Zernike aberrations
  (Noll 4–11) and the exact defocus of each atom's `z` relative to
  `focus_z`, so atoms out of the focal plane blur. `Psf::Gaussian { sigma }`
  matches a measured spot width. The PSF is integrated exactly over each
  pixel instead of sampled at pixel centres.
- **EMCCD noise follows the gain register.** `Sensor::Emccd { em_gain }`
  samples the avalanche gain as a Gamma distribution, doubling the shot-noise
  variance at every signal level (previously only above 15 e⁻) and dividing
  the read noise by the gain.
- **Counts map linearly to display values**, as an image viewer shows a raw
  frame. Previously the sRGB encoding brightened the background (a 6 % level
  read as 28 %). Empty pixels scatter around zero instead of being clipped.
- **The camera image is anchored to the atom plane.** It is computed on the
  CPU by the new `atomdance_scene::ccd` module (`CcdImager`, usable on its
  own for analysis) and drawn as a world-space texture: it pans, zooms and
  rotates with the view, and a sensor pixel keeps its noise as the view
  moves. Sensor pixels smaller than a screen pixel are binned, exactly.

### Added
- **Roles: named atom styles.** `Role { name, style }` objects stored in the
  scene (`add_role`, `role`, `roles`, `edit_role`, `remove_role`) and
  `Atom::role`. `Scene::set_atom_role` gives an atom a role; its style
  resolves field by field from the atom's own overrides, then the role, then
  the theme, so editing a role restyles all its atoms. Saved with the scene.
  New `AtomStyle::or`. C ABI: `atomdance_scene_add_role`, `_set_role_style`,
  `_remove_role`, `_role_count`, `_set_atom_role` (styles via the atom-style
  builder).
- **Atom loss and heralding.** `Sequence::lose(atom, fade)` drops the atom off
  its carrier, fades it out and leaves a ghost (a dashed ring with a cross)
  where it was lost; `Sequence::herald(atoms, success, duration)` syncs the
  atoms and flashes a ring on each. Both emit `Measurement` events (`"loss"`,
  `"herald: success"` / `"herald: failure"`). `Scene::lose_atom_at` /
  `herald_at` are the cursor forms. New `ChannelKind::Outcome` with
  `SegmentKind::Loss` / `Herald`, and theme colours `herald_success_color` /
  `herald_failure_color`. C ABI: `atomdance_sequence_lose`, `_herald`,
  `atomdance_scene_lose_atom_at`, `_herald_at`.
- **HUD**: a clock (`t = 12.50 µs`), a progress bar and a minimap with the
  camera's view outlined, drawn in screen space on top of the scene. The
  minimap has a fixed field of view, `HudMinimap::region` or by default the
  authored figure, and the view outline moves across it. Configure with
  `Scene::set_hud` (`Hud`, `HudClock`, `HudProgress`, `HudMinimap`,
  `HudCorner`); it is saved with the scene and appears in the live view and in
  exported images and videos. `Scene::hud_overlays(w, h)` gives the geometry
  for a viewport, `hud_overlays_in(w, h, area)` lays it out inside the part a
  host's chrome leaves visible (`RenderData::extract_with_hud_area`); the
  viewer keeps it clear of its rulers, scrubber and status bar. C ABI:
  `atomdance_scene_set_hud_clock`, `_progress`, `_minimap`.
- **Step per instruction.** `Scene::instruction_starts`, `next_instruction`
  and `prev_instruction` give the start times of the timeline's operations
  (parallel operations count once). The viewer steps to the previous / next
  instruction with `,` / `.` or PageUp / PageDown, and pauses there.
- **Gate light pulse.** While a gate fires, a soft spot of light in its colour
  swells under each group and fades again (`sin(π·phase)`), drawn under the
  atoms, and a lit zone brightens and dims with it. The dashed outline stays
  still. New `helpers::gate_pulse` and `gate_pulse_shapes`.
- **Animated gate outlines.** A firing gate's outline can grow in, bounce
  (hop up from full size and land back, three times), or pulse, scaled about
  its group's centre. The theme sets the default
  (`Theme::gate_animation`, `gate_animation_amplitude`); every built-in theme
  keeps outlines still.
  `Scene::set_gate_animation` changes it; `GateStyle::animation` /
  `animation_amplitude` override it per gate. New `GateAnimation` enum and
  `helpers::gate_animation_scale`. C ABI:
  `atomdance_scene_set_gate_animation`, `atomdance_scene_gate_set_animation`.
- **EMCCD camera themes**: `Theme::ccd_emccd()`, `ccd_emccd_on_white()` and
  `ccd_emccd_negative()`, the three fluorescence looks with the EMCCD camera
  (`CcdParams::emccd()`), selected by the new `Theme::ccd_emccd` field. FFI
  theme ids 10, 11, 12.

### Removed
- **Absorption imaging** (`ImagingMode`, `CcdParams::absorption`,
  `Theme::ccd_absorption`). Single atoms in tweezers are not imaged in
  absorption. FFI theme id 5 now falls back to dark.
- `CcdParams::fluorescence` and `CcdParams::fluorescence_negative`; use
  `CcdParams::default()` and the `invert_colors` field.

### Fixed
- **PNG, video and viewer colours were lighter than authored.** Geometry was
  drawn into sRGB targets without decoding the colours, so every fill and
  stroke came out lighter than in the SVG export or the composer. Off-screen
  renders and the viewer now use non-sRGB targets, so colours land as written
  and blend the way SVG viewers and browsers blend. A host that draws into an
  sRGB target still gets correct colours: geometry, clear colour and text
  decode for it. The dark theme's background is now stored as its sRGB value
  (`#2b2f34`) instead of a pre-converted linear one.
- **Zone labels sat inside grid-shaped zones.** The label was placed from the
  trap extent plus padding, while a grid outline runs half a trap spacing
  further out. Labels now sit just above the drawn outline's top-left corner,
  and follow it on `set_padding` / `recompute_area`.
- **Irregular zones hugged their traps.** A zone whose traps are not on a
  regular grid (drawn as a hull) now gets the same half-spacing margin as a
  grid zone, so both kinds look alike.
- **Zone queries used the wrong area.** `Zone::contains` and `atoms_inside`
  tested the trap extent plus padding, not the drawn outline. They now use the
  outline's bounding box. `Zone::visual_min` / `visual_max` are replaced by
  `visual_bounds(&scene)`, and `contains` takes the scene.
- **A gate fire in a zone lit the trap extent**, not the zone. The glow now
  fills the zone's outline.
- **Gate labels repeated and collided.** A fire is labelled once (it was once
  per group), above its groups, or above the zone's own label when it lights a
  zone.
- **Off-screen renders ignored the theme background.** A negative alpha in the
  clear colour of `atomdance_scene_render_to_buffer`, `_export_video` and
  `_export_svg` now uses the scene's background, as the viewer does; the
  wrappers default to it.
- The viewer's scrubber hint showed missing-glyph boxes for the arrow keys.
- `Scene::world_to_screen` / `screen_to_world` used the wrong rotation for a
  rotated orthographic camera, so picking and egui labels missed what was
  drawn. They now use the render projection.
- Editing a gate or zone while paused updates a fired gate's overlay right
  away instead of at the next seek.
- **Camera images in tall, rotated or panned views.** The noise pass used a
  screen-anchored grid sized from the vertical zoom: a viewport taller than
  wide got pixels too fine, a rotated camera mis-sized and misaligned them
  (and fell back to a fixed size at ±90°), and panning shifted atoms by up to
  half a pixel from their traps. Sensor pixels smaller than a screen pixel
  were dropped.

## v0.15.0 - 2026-09-24

### Added
- **Diagonal AOD sweeps.** `Sequence::aod_sweep(aod, dx, dy, duration)` (and
  `aod_sweep_with_profile`) moves the x- and y-tones together over one
  duration, so a diagonal move is one straight line instead of an x sweep
  followed by a y sweep. An empty list keeps that axis still. Exposed over the
  C ABI as `atomdance_sequence_aod_sweep`.

### Fixed
- **Seeking a scene with AOD smart pickups is fast again.** Each smart capture
  re-sampled every atom's carried position once per tone, each sample replayed
  all of that atom's earlier holds, and each hold re-folded the whole AOD lane,
  so one seek grew with the cube of the number of pickup cycles: about 6 s at 20
  cycles on a 10×10 grid, paid again on every exported frame. Captures at the
  same instant now share one position sample, each atom keeps the offset of its
  finished holds instead of replaying them, the AOD state is folded once per
  instant, and each atom looks up only the tones within reach. A seek now grows
  linearly with the number of cycles: about 2 ms for that scene, and about 5 ms
  for five 10×10 AODs running 20 cycles each over 500 atoms. Explicit tone binds
  get faster too.

## v0.14.3 - 2026-09-19

### Fixed
- **Vulkan drivers are found on NixOS.** The loader looks for ICD manifests in
  a fixed set of directories, none of which exist on NixOS — its manifests live
  under `/run/opengl-driver`, and only the distribution's own patched loader
  knows to look there. Any other loader enumerated zero drivers, so every
  adapter request failed with "no suitable graphics adapter" on a machine with a
  working GPU. Both the headless device and the viewer now point the loader at
  them through `VK_ADD_DRIVER_FILES`, which extends its search rather than
  replacing it, so an explicit `VK_DRIVER_FILES`/`VK_ICD_FILENAMES` still wins
  and nothing changes on any other system.

## v0.14.2 - 2026-09-17

No library changes — released to keep the wrapper versions in lockstep with the
Python v0.14.2 example fixes.

## v0.14.1 - 2026-09-13

No library changes — released to keep the wrapper versions in lockstep with the
Python v0.14.1 fix (`atomdance-player`'s dependency pin was left behind at
0.13.1 in the v0.14.0 release, making the player uninstallable).

## v0.14.0 - 2026-09-13

### Added
- **Selective barriers** — `Sequence::barrier_for(entities)` syncs a subset to
  each other, `Sequence::barrier_after(waiters, signalers)` is one-way: the
  waiters resume at the frontier of both sets while the signalers flow on
  unblocked. Unlike the global `barrier`, a selective one opens no new step and
  leaves every entity outside the two sets untouched. FFI:
  `atomdance_sequence_barrier_between`.

### Fixed
- **The authored base and the live entity maps could drift apart.** The base was
  a second `Frame` carrying its own slotmaps, which allocate independently of
  the live ones — a transient sequence spawn takes and frees a live slot the
  base never sees, and `remove_*` dropped the entity from the live map only. Any
  such churn made the next `add_*` land on a different key in each map, so that
  entity had no baseline to rewind to (its timeline move re-accumulated on every
  seek — it "flew off") and debug builds aborted on the key-alignment assert.
  The base is now keyed by the live entity ids, so a baseline is either present
  for an id or absent, never mismatched.
- **A removed entity came back when the document was reloaded** — it was still
  in the base frame, which is what `base_frame` saves. The saved frame is now
  derived from the live one, so removals, and entities and objects added after
  the timeline attached, are all saved as they actually are. Non-animated scene
  settings (theme, background, units) are likewise saved live instead of frozen
  at the moment the timeline attached.

## v0.13.1 - 2026-08-27

### Added
- **`atomdance_scene_apply_aod_style`** — an AOD's spots now take the full
  `TrapStyle` from the wrappers, not just a colour. Reuses the existing
  `atomdance_trap_style_new` builder (spots are drawn as dynamic tweezers), so
  `radius`, `shape`, `opacity`, `stroke_width`, `glow`, `glow_radius`, and
  `glow_core` are all reachable. A stale AOD id records `InvalidId`.

### Fixed
- **The committed C ABI header was stale.** `crates/atomdance-ffi/atomdance.h`
  was missing `atomdance_render_set_msaa` / `atomdance_render_msaa` /
  `atomdance_render_msaa_mask` and `atomdance_waypoint_set_shape` from v0.13.0,
  so the `abi-header` CI job had been failing on `devel`. Regenerated.
- **The C ABI header did not compile standalone.** `AtomStyle`, `TrapStyle`, and
  `Frame` are opaque types living in a sibling crate, so cbindgen emitted them
  with no declaration — every `atomdance_*_style_*` signature and
  `SnapshotHandle` referenced an unknown type. `cbindgen.toml`'s
  `after_includes` now forward declares them (and drops the stale
  `SceneSnapshot` typedef, renamed to `Frame` some releases ago). The
  `abi-header` CI job compiles the header as C11 and C++17 with `-Werror`, so a
  future opaque handle cannot reintroduce this.

## v0.13.0 - 2026-07-16

### Added
- **`atomdance_zone_atoms_inside` FFI** — the visible atoms inside a first-class
  zone's padded area, so the wrappers' consolidated `Zone` can offer
  `atoms_inside` without a client-side geometry copy.
- **Full `MarkerShape` vocabulary** — the matplotlib marker set (triangles,
  thin-diamond, pentagon, hexagon, star, plus, x, octagon), all filled; `Cross`
  and `Ring` stay the two non-filled tweezer/SLM glyphs. Traps, atoms, and
  waypoints share it, drawn through the SDF path (so also anti-aliased in SVG).
- **MSAA for offscreen rendering** — `atomdance_render_set_msaa` /
  `atomdance_render_msaa` / `atomdance_render_msaa_mask` (and
  `render::usable_msaa_mask`) anti-alias polygon/line geometry in raster renders
  and snapshots. Counts beyond the WebGPU-guaranteed `{1, 4}` are offered only
  where the GPU supports them; requests clamp to the nearest supported.

### Changed
- **Python enum classes `Layer` / `Anchor`** (was `LayerEnum` / `AnchorEnum`):
  dropped the `python_name` overrides in `enums.toml` so the generated Python
  names match Julia. The wrapper keeps the old names as deprecated aliases.
- **Invalid entity ids now surface an error instead of a silent no-op.**
  `move_atom_in`/`move_trap_in`/`animate_atom_color`/`animate_atom_opacity`/
  `animate_trap_color`/`animate_trap_intensity` return `bool` (whether the entity
  existed); the matching FFI calls plus `remove_*` and the zone setters record
  `InvalidId` on a stale id, so wrappers raise rather than silently doing
  nothing. FFI signatures are unchanged (ABI-stable).

### Fixed
- **`cargo xtask gen-enums` wrote the Python enum file to the wrong path.** After
  the wrapper repo was reorganised into `library/`, the generator still targeted
  `atomdance-python/atomdance/…`; it now writes
  `atomdance-python/library/atomdance/_generated_enums.py`.
- **A translucent atom/trap fill colour now renders translucent.** The raster
  renderer dropped an entity's `color` alpha, using only the separate `opacity`
  field, so `set_style(color=(r, g, b, a<1))` / `set_color(…, a<1)` /
  `animate_color(…)` to a transparent target had no visible effect (shapes and
  the SVG export already honoured it). Atom and trap fills now composite
  `color.a * opacity`, matching shapes; opaque colours are unaffected.
- **Entities added while a timeline is attached now anchor to the base frame.**
  `add_atom`/`add_trap` only wrote the evaluated frame, so `seek` had nothing to
  rewind them to and a move authored on such an entity re-accumulated its delta
  every frame (it flew off). They now mirror into the base frame too.
- **A free-camera pan started over the canvas keeps panning when the pointer
  leaves it.** The drag was cancelled the moment the cursor left the viewport;
  it now continues until the button is released (wheel-zoom stays canvas-gated).

## v0.12.1 - 2026-07-14

### Changed
- Internal: the scene's derived (live) frame field is now named `evaluated`
  rather than `frame`, distinguishing it from the authored `base`. Crate-internal
  (`pub(crate)`) — no public API or ABI change.

## v0.12.0 - 2026-07-14

### Changed
- **Playback transport split off the `Scene`.** The scene is now a pure function
  of its cursor: it owns the schedule and cursor, not speed or play/pause. A new
  `Transport { speed, playing }` lives on the driver (the viewer), and the
  `Finished` state is gone — reaching the end just stops the clock. The scene's
  cursor verbs are `seek` (silent scrub) and `advance`/`advance_to` (playback
  step). `Scene::play`→`append`, `play_timeline`→`append_timeline`;
  `Scene::tick`, `pause_timeline`, `resume_timeline`, `set_timeline_speed`, and
  `PlaybackState` are removed. FFI in lockstep: `atomdance_scene_append`
  (no speed/paused), `_append_timeline`, `_seek`, `_advance`; the scene-level
  `_pause_timeline`/`_resume_timeline`/`_set_timeline_speed`/`_is_timeline_playing`
  are removed. The viewer owns the playback clock and drives the scene each frame.

### Fixed
- **`export_video` truncated the movie** after a blocking `play`. The exporter
  now drives each frame by absolute seek, so it renders the whole timeline
  regardless of the playback state left by a prior `play` or an open viewer.

### Added
- **Waypoints** — a first-class `Waypoint` object (`Scene::add_waypoint` &c.): a
  labelled point of interest drawn as a small dot with an optional text label
  beside it (`WaypointStyle`, `show_label`). Like the other standard objects it
  owns derived shapes, so it renders through the normal shape path and
  round-trips in snapshots. Exposed over the C ABI
  (`atomdance_waypoint_create`/`_remove`/`_count`/`_set_position`/`_set_label`/
  `_set_color`/`_set_radius`) and in the Python and Julia wrappers.
- **Viewer hold-Alt labels** — holding Alt in the standalone viewer names every
  visible element (atoms, traps/tweezers, AOD spots, waypoints) beside it, the
  same quick read the composer offers.

### Removed
- **`atomdance-composer`** moved to its own repository. The workspace no longer
  builds the editor; it consumes the `scene`, `viewer`, and `app` crates from
  atomdance-rs as git dependencies, like the other downstream repos.

### Added
- **Schedule interchange** — a new `atomdance-schedule` crate: a flat, absolute,
  serialisable `Schedule` document (per-op `start`/`duration` in scheduler
  ticks) plus a `TimeModel` that maps ticks to f32 scene-time. `Schedule::compile`
  lowers it into a scene `Timeline` for playback, turning absolute move targets
  into the timeline's displacement-native moves. This is the format
  schedulers target; each writes its own adapter to it.

## v0.11.1

### Fixed
- Regenerated the C ABI header (`atomdance.h`) so it declares the new
  spawn/despawn entry points.

## v0.11.0

### Added
- **Spawn/despawn on the timeline** — `Scene::spawn_atom_at`/`spawn_trap_at`/
  `spawn_shape_at` and `despawn_*_at` author entity lifetimes at the cursor:
  a spawned entity does not exist before its time and (when despawned) vanishes
  after, so the live entity count tracks only what is on screen — fit for
  load/measure cycles touching many atoms. `atom_ref`/`trap_ref`/`shape_ref`
  resolve a live id back to its owning track so edits by id reach spawned
  entities too. The hand-built `Timeline` gains the same — `Timeline::spawn_*`/
  `despawn_*` (absolute time) — so all three authoring paths (Sequence, Scene,
  Timeline) can author lifetimes. In the composer: Animate-mode spawn placement
  (Add ▸ Spawn …) and a "Despawn here" inspector button.
- **Groups** — a first-class `Group` object: an explicit ensemble of entities
  (atoms, tweezers, or nested groups) that move together. `create_group`,
  `add_to_group`/`remove_from_group`, `set_group_anchor`, and `move_group_in`
  (one move on the group's track that every member rides via the same
  bind/carry as a tweezer carries an atom — so a tweezer in the group carries
  its atoms, and a nested group rides its parent). Tweezer commands forward to
  members: `group_turn_on_at`/`group_turn_off_at`/`group_pickup_at`. Carry now
  applies to traps, and `carrier_position` resolves recursively (transitive
  binding); membership cycles are rejected. In the composer: make a group from
  the selection, an uncollapsed outline tree, an × at the anchor, and clicking
  a member selects the whole group.

### Fixed
- **Sequence-spawned atoms are now carried.** Bindings resolved before the
  spawn pass ran each tick, so a spawned atom was never in the live-id map when
  its `bind`/`pickup` resolved — its carrier displacement was silently dropped
  and the atom stayed put. Bindings now resolve after spawns materialise, and
  the smart-capture nearest-atom search includes spawned atoms, so both `bind`
  and `pickup` carry them.

### Changed
- **AOD spots inherit the theme tweezer colour by default.** `add_aod` now
  leaves the spot colour unset (resolved through the theme, like a tweezer)
  unless one is given — so spots read red in the dark theme instead of a
  hardcoded white. The FFI signals "inherit" with a negative `color_a` (no
  signature change).

### Breaking
- **Binding model: `bind`/`pickup`/`drop` split mechanism from policy.**
  `bind`/`unbind` name an atom explicitly — it rides the carrier's
  displacements keeping its offset, with no scan. The new `pickup`/`release`
  (and `aod_pickup`/`aod_release`) are smart commands handed to a *carrier*: at
  playback the carrier grabs whatever atom sits within a tolerance, resolved
  against live positions so editing upstream moves changes who is grabbed.
  Replaces the old `pickup(tweezer, atom)` / `drop(tweezer)` /
  `aod_pickup(aod, xi, yi, atom)` / `aod_drop` (which were renamed `bind` /
  `release` / `bind_tone`). One binding per atom — a later grab wins and is
  surfaced via `Scene::binding_conflicts`. `Carrier::Tweezer` is now
  `Carrier::Trap`. The composer's pickup/drop is carrier-centric.
- **Trap helpers are uniform.** `create_aod_grid` is renamed
  `create_trap_tensor_grid`; both it and `create_trap_grid` now take a
  `TrapKind` (default `Static`) and report the created `TrapId`s, matching
  `create_trap_array`. The grid FFI entry points gain `kind` + `out_ids`.
- **Motion: curve shape and timing are now separate.** `MotionProfileSpec` is
  the curve shape only (`ConstantJerk` / `Linear` / `StaPolynomial`); the
  `Fixed` variant and the duplicate `FixedShape` enum are gone. A move's
  duration source is the new `MoveTiming` (`Limit(MotionLimit)` for a
  velocity/accel/jerk budget, or `Duration(f32)` for an exact pinned time).
  Internal model change — the FFI and wrapper move APIs are unchanged.

## v0.10.0

Breaking change (pre-1.0). First-class scene objects, AOD-as-shape, the gate
timeline lane, and the AtomDance Composer.

### Breaking
- **AOD is now a drawn overlay primitive, not a trap manager.** The legacy
  `AodArray` (and its per-trap generation) is gone; an `Aod` is a tone-defined
  spot array (`anchor` + `x_tones`/`y_tones`) rendered via the trap path. The
  per-trap AOD control API is removed.

### Added
- **First-class scene objects** (`objects.rs`, `SceneObject`): `Aod`, `Zone`,
  `Axis`, `ScaleBar`, `Grid`, and `Gate` are owned by the scene, persisted in
  snapshots, and re-editable (`edit_*`), each with a full C-ABI surface.
- **Gate firing is a timeline event.** A `GateFire` segment on a gate track
  lights many trap groups at once; playback derives dashed enclosing overlays
  (circle / stadium / bounding circle) and an optional zone glow into the
  transient `Scene::gate_overlays`, tracking live trap positions.
- `atomdance-viewer`: **free camera** over the canvas (middle-drag pan, wheel
  zoom) independent of the scripted camera, whose framing is drawn as an
  overlay; a button returns to it.
- Composer UI redesign (in progress, Blender-inspired). A unified *active
  selection* drives a selection-driven **Properties** panel: click a timeline
  segment to inspect/retime/resize/delete it, click an entity to edit its
  position/visibility, or the camera to see its framing. Backed by new
  `Scene::replace_segment` / `remove_segment`.
- **`atomdance-composer`** — a standalone editor binary
  (`cargo run -p atomdance-composer`). The editor widgets (`TimelineView`,
  `ActionPalette`, `SceneSelect`, `FreeCamera`) moved here from `atomdance-app`,
  which is once again just the shared eframe/wgpu framework. The Composer has a
  menu bar (File: Save / Quit; Help: About) and an About splash with the
  QPerfect logo.
- **Movies can carry a compiled timeline.** `Movie` gains an optional
  `timeline` field (`Movie::with_timeline`), so a directly-edited schedule —
  not just declarative sequences — saves to `.adm` / `.adm.json`. The whole
  `Timeline` graph is now `serde`-serializable (track/channel maps stored as
  sequences for JSON). `MOVIE_FORMAT_VERSION` is now 2; older files still load.
  `Scene::base_frame` returns the figure a timeline animates. The Composer
  example saves via a native file dialog.
- `atomdance-app`: **`FreeCamera`**, free canvas navigation — middle-drag pans,
  wheel zooms, independent of the scripted (timeline-driven) camera, which keeps
  advancing and whose framing is drawn as a white rectangle while free; a button
  returns to it.
- `atomdance-app`: **`ActionPalette`**, authoring of timeline segments — select
  an entity, pick an action (move / colour / intensity / visibility), fill in
  the details (typed, or for coordinates by clicking a grid-snapped point on the
  canvas), and add it at the cursor. Grid snapping targets the trap lattice or a
  fixed step. `Scene::world_to_screen` supports the canvas overlay.
- Interactive timeline editing on `Scene`: `retime_segment` / `resize_segment`
  (overlap-checked, refitting a move's profile to the new duration),
  `add_segment`, plus `timeline_mut` / `reapply_timeline`. `TimelineView` uses
  them to drag bars to move or resize segments in the Gantt.
- `atomdance-app`: **`TimelineView`**, a Gantt-style panel for the active
  timeline — one row per entity, expandable into channels, segments as bars on
  a shared time axis, with a draggable playback cursor, time-axis zoom, and
  pan. Bars show their detail (e.g. a move's coordinates and duration) inline
  when wide enough, and a pointer-following tooltip otherwise. The
  `timeline_demo` example adds Space to play/pause. `Scene::track_label` names
  a track for the row headers. A toolbar filters tracks by name (substring or
  regex), by entity kind, and by the current selection.
- `atomdance-app`: **`SceneSelect`**, mouse selection of scene entities —
  click to pick the nearest, Shift+click to add or remove, drag a box to select
  a region. Selected entities are highlighted and drive the timeline's
  selection filter.
- C-ABI surface for **direct `Timeline` construction** (`atomdance_timeline_*`):
  build a schedule by hand — `move`, `color`, `opacity`, `intensity`,
  `visibility`, camera, and event segments at absolute start/duration — query
  it (`total_duration`, `track_duration`, `ops_count`), and play it with
  `atomdance_scene_play_timeline`. The second authoring entry point alongside
  `Sequence`, now reachable from the wrappers.

### Changed
- Zone labels use a fixed text size (`DEFAULT_TEXT_SCALE`) instead of scaling
  with trap spacing, which read erratically across zones of different densities.

## v0.9.0

Breaking change (pre-1.0). First step of the schedule integration.

### Schedule model
- `Timeline` is now a **schedule**: a map of per-entity `Track`s, each holding
  independent channels (motion, colour, opacity, intensity, visibility, plus
  camera) of disjoint, ordered, binary-searchable `Segment`s. `TimelineEntry`
  is renamed to `Segment`; `TimelinePlayback` is retained.
- **Positions are physical.** An entity's position always follows a motion
  profile (constant-jerk by default), never a visual easing. `Easing` now
  applies only to colour / opacity / intensity / camera.

### Added
- `Sequence::wait` / `wait_all` — idle/dwell and a timed barrier.
- Explicit-duration moves: `move_*_in`, `MotionProfileSpec::Fixed`.
- Duration queries (no scene needed): `MotionLimit::move_duration`,
  `MotionProfileSpec::duration_for`, `Sequence::duration`.
- `Timeline` manipulation API: `insert` (rejects within-channel overlap),
  `active`, `ops_in`, `duration_of`; `Scene::timeline`/`track`.
- `Scene::move_atom_in` / `move_trap_in`.

### Removed
- `Scene::animate_atom_position` / `animate_trap_position` — use `move_*_in`.

### FFI
- Updated in lockstep; `atomdance.h` regenerated (cbindgen 0.29.2).
  `animate_atom_position`/`animate_trap_position` replaced by `move_atom_in`/
  `move_trap_in`; added `animate_atom_opacity`,
  `atomdance_sequence_{wait,wait_all,move_*_in,duration}`, and
  `atomdance_motion_limit_duration`.
