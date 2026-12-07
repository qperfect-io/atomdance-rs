# Elements and operations

This page is the map of the library: every kind of thing you can put on a
scene (an *element*) and every kind of thing you can do to it (an *operation*).

Read a **row** to see everything you can do to one element. Read a **column**
to see how one operation behaves across elements. Exact signatures live on
`Scene` and the object types in `atomdance-scene`; the linked chapters explain
each area in depth. This page explains what each operation means and where it
applies.

## Capability matrix

| Element | Create | Query | Remove | Move | Colour | Opacity / intensity | Visibility | Style / label | Carry | Activate | Select / pick |
|---|:--:|:--:|:--:|:--:|:--:|:--:|:--:|:--:|:--:|:--:|:--:|
| [Trap](#trap) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | | | ✓ |
| [Tweezer](#tweezer) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| [Atom](#atom) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | carried | | ✓ |
| [Shape](#shape) | ✓ | ✓ | ✓ | | fill / stroke | opacity | ✓ | ✓ | | | |
| [Aod](#aod) | ✓ | ✓ | ✓ | sweep | ✓ | alpha | ✓ | ✓ | ✓ | ✓ | |
| [Zone](#zone) | ✓ | ✓ | ✓ | with traps | ✓ | | ✓ | name / role | | | |
| [Axis](#axis) | ✓ | ✓ | ✓ | | ✓ | | ✓ | ticks / labels | | | |
| [ScaleBar](#scalebar) | ✓ | ✓ | ✓ | | ✓ | | ✓ | label | | | |
| [Grid](#grid) | ✓ | ✓ | ✓ | | ✓ | | ✓ | | | | |
| [Gate](#gate) | ✓ | ✓ | ✓ | | ✓ | | | name | | fire | |
| [Group](#group) | ✓ | ✓ | ✓ | ✓ | | | | members | carrier | forwarded | ✓ |
| [Camera](#camera) | configured | ✓ | | pan / zoom | | | | | | | |

A blank cell means the operation does not apply to that element. Notes such as
"sweep" or "with traps" mark an operation that applies in a specific form,
explained in the element's section below.

## Elements

### Trap

A fixed optical site that can hold an atom. Build a `Trap` and insert it with
`scene.add_trap(Trap::new(pos, TrapKind::Static))`. Traps come in two kinds; a
`TrapKind::Static` trap never moves, a `TrapKind::Dynamic` trap is a
[tweezer](#tweezer).

```rust
use atomdance_scene::{Scene, Trap, TrapKind};
use glam::Vec3;

let mut scene = Scene::new();
let trap = scene.add_trap(Trap::new(Vec3::new(0.0, 0.0, 0.0), TrapKind::Static));
```

- **Move**: `scene.set_trap_position(trap, pos)` (instant) or
  `scene.move_trap_in(trap, to, duration)` (animated physical motion profile).
  In a [sequence](./sequences.md), `seq.move_trap(trap, delta)` moves **by** a
  displacement and `seq.move_trap_to(trap, to, profile)` moves **to** a
  position.
- **Colour / style**: build with `Trap::new(..).with_style(TrapStyle { .. })`,
  or recolour with `scene.set_trap_color(trap, color)` /
  `scene.animate_trap_color(trap, to, transition)`.
- **Intensity**: `scene.animate_trap_intensity(trap, intensity, transition)`.
- **Visibility**: `scene.set_trap_visible(trap, true)`, or
  `scene.set_trap_visible_at(trap, ..)` during a timeline.
- **Label**: set `TrapStyle.label` to an `EntityLabel`.
- **Select / pick**: `scene.select_trap(trap)`, `scene.pick(point, radius)`.

See [entities](./entities.md).

### Tweezer

A `TrapKind::Dynamic` trap. Add it the same way:
`scene.add_trap(Trap::new(pos, TrapKind::Dynamic))`. A tweezer has every trap
operation plus two it alone supports:

- **Carry**: in a [sequence](./sequences.md), `seq.bind(atom, tweezer)` then
  `seq.unbind(atom)`. The tweezer-to-atom offset at the bind is preserved; the
  atom moves with the tweezer until released. Move the tweezer with
  `seq.move_tweezer(tweezer, delta)` (by a displacement) or
  `seq.move_tweezer_to(tweezer, to, profile)` (to a position).
- **Activate**: `scene.turn_trap_on_at(trap, to, duration)` teleports the trap
  on and enables it; `scene.turn_trap_off_at(trap, duration)` disables it. In a
  sequence use `seq.tweezer_on(tweezer, to, duration)` /
  `seq.tweezer_off(tweezer, duration)`. A non-zero duration fades.

See [sequences](./sequences.md).

### Atom

A particle drawn at a position. Add with
`scene.add_atom(Atom::new(pos))`. Atoms are the element you animate most.

```rust
use atomdance_scene::{Atom, Scene};
use glam::Vec3;

let mut scene = Scene::new();
let atom = scene.add_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)));
scene.move_atom_in(atom, Vec3::new(3.0, 0.0, 0.0), 1.0); // animate to (3,0,0)
```

- **Move**: `scene.set_atom_position(atom, pos)` (instant),
  `scene.move_atom_in(atom, to, duration)` (animated), or
  `scene.teleport_atom(atom, to)` (instant at the cursor on the timeline). In a
  sequence, `seq.move_atom(atom, delta)` moves **by** a displacement and
  `seq.move_atom_to(atom, to, profile)` moves **to** a position.
- **Colour**: `scene.set_atom_color(atom, color)` (instant) or
  `scene.animate_atom_color(atom, to, transition)`.
- **Opacity**: `scene.animate_atom_opacity(atom, opacity, transition)`.
- **Style / label**: build with `Atom::new(pos).with_style(AtomStyle { .. })`;
  set `AtomStyle.label` for text.
- **Carried**: an atom is the target of a tweezer or AOD [carry](#tweezer); bind
  outside a sequence with `scene.bind_atom_at(atom, carrier)`.
- **Select / pick**: `scene.select_atom(atom)`, `scene.pick(point, radius)`,
  `scene.nearest_atom(point)`.

See [entities](./entities.md).

### Shape

A drawn overlay primitive. One constructor per kind on `Shape`: `Shape::rect`,
`Shape::circle`, `Shape::polygon`, `Shape::line`, `Shape::text`, `Shape::arrow`.
Each style carries a `Layer` (background / default / foreground / overlay) that
fixes draw order. Insert with `scene.add_shape(..)`.

```rust
use atomdance_scene::{Color, Scene, Shape, ShapeStyle};
use glam::Vec3;

let mut scene = Scene::new();
let style = ShapeStyle::filled(Color::from_rgb(0.2, 0.6, 1.0));
let s = scene.add_shape(Shape::circle(Vec3::ZERO, 1.5, style));
```

- **Colour**: set `ShapeStyle.fill` / `ShapeStyle.stroke`, or
  `scene.set_shape_fill(shape, fill)` / `scene.set_shape_stroke(shape, stroke)`.
- **Opacity**: `scene.set_shape_opacity(shape, opacity)`.
- **Visibility**: `scene.set_shape_visible(shape, true)`.
- Shapes have no position operation; geometry is set at creation.

See [entities](./entities.md).

### Aod

A tone-defined spot overlay. Build with
`Aod::new(anchor, x_tones, y_tones, style)` (or `Aod::grid(anchor, cols, rows,
spacing, style)`) and insert with `scene.add_aod(..)`. The AOD draws one spot at
each `(anchor + x_tones[i], anchor + y_tones[j])`, a tensor-product grid. It
draws spots only; it does not create trap entities and has no per-spot trap
handles.

```rust
use atomdance_scene::{Aod, Scene, TrapStyle};
use glam::Vec3;

let mut scene = Scene::new();
let aod = scene.add_aod(Aod::new(
    Vec3::ZERO,
    vec![0.0, 2.0, 4.0],
    vec![0.0, 2.0],
    TrapStyle::default(),
));
```

- **Tones**: edit the definition with `scene.edit_aod(aod, |a| { a.x_tones = ..;
  a.y_tones = ..; })`.
- **Activate**: `scene.aod_turn_on_at(aod, x_tones, y_tones, duration)` /
  `scene.aod_turn_off_at(aod, duration)`, or in a sequence
  `seq.aod_turn_on(aod, x_tones, y_tones)` / `seq.aod_turn_off(aod)`.
- **Move (sweep)**: in a sequence, `seq.aod_sweep_x(aod, deltas, duration)` and
  `seq.aod_sweep_y(aod, deltas, duration)` shift the tones along a motion
  profile; `seq.aod_sweep(aod, dx, dy, duration)` moves both axes at once for a
  straight diagonal. `scene.aod_sweep_at(aod, dx, dy, duration, profile)` does
  it at the cursor.
- **Carry**: `seq.bind_tone(atom, aod, xi, yi)` glues an atom to one spot
  (0-based tone indices) through a sweep, or `seq.aod_pickup(aod, tol)` grabs
  one atom per occupied tone; `seq.aod_release(aod)` releases them all.
- **Colour / visibility**: `scene.animate_aod_color(aod, to, transition)`,
  `scene.set_aod_visible_at(aod, true)`.

See [sequences](./sequences.md).

### Zone

A named region over a set of traps, drawn as an area with an optional label.
Build with `Zone::new(scene, label, min, max, style)`,
`Zone::with_grid(scene, ..)` (pre-fills a grid of static traps), or
`Zone::from_traps(scene, ..)`, then store with `scene.add_zone(zone)`.

- **Colour**: `scene.edit_zone(id, |z, scene| z.set_color(scene, color))`;
  `z.tint_traps(scene, color)` recolours member traps.
- **Metadata**: name (`z.set_name(scene, name)`) and `role`
  (`z.set_role(Some(ZoneRole::Storage))`, also Entangling / Readout / Loading).
- **Query**: `z.trap_count()`, `z.trap_at(col, row)`, `z.contains(x, y)`,
  `z.atoms_inside(scene)`; scene-level `scene.zone_count()`, `scene.zone(id)`.

See [entities](./entities.md).

### Axis

A coordinate frame with ticks and numeric labels. Build with
`Axis::new(scene, origin, kind, width, height, major_spacing, relative, style)`
where `kind` is `AxisKind::{Horizontal, Vertical, Corner}`, then store with
`scene.add_axis(axis)`.

- **Labels / ticks**: edit via `scene.edit_axis(id, |a| { .. })` to change the
  origin, extents, `major_spacing`, `relative` flag, or `AxisStyle`; the backing
  shapes regenerate.
- **Query / remove**: `scene.axis_count()`, `scene.axis(id)`,
  `scene.remove_axis(id)` (drops the object and its backing shapes).

See [entities](./entities.md).

### ScaleBar

A world-space bar showing a known distance, with caps and a label. Build with
`ScaleBar::new(scene, center, length, style)` and store with
`scene.add_scale_bar(bar)`. Edit with `scene.edit_scale_bar(id, |b| { .. })`;
remove with `scene.remove_scale_bar(id)` (which also drops its backing shapes).

See [entities](./entities.md).

### Grid

A rectangular grid of overlay lines. Build with
`Grid::new(scene, origin, cols, rows, spacing, stroke)` and store with
`scene.add_grid(grid)`. Edit with `scene.edit_grid(id, |g| { .. })`; remove with
`scene.remove_grid(id)`.

See [entities](./entities.md).

### Gate

A gate *type* in the machine's gate set: a name and a dashed-overlay colour.
A gate is static configuration; you *fire* it on groups of traps to draw the
overlay for a moment. Build with `Gate::new(name)` (or `Gate::styled(name,
style)`) and store with `scene.add_gate(gate)`.

```rust
use atomdance_scene::{Gate, Scene, Trap, TrapKind};
use glam::Vec3;

let mut scene = Scene::new();
let cz = scene.add_gate(Gate::new("CZ"));
let a = scene.add_trap(Trap::new(Vec3::new(0.0, 0.0, 0.0), TrapKind::Static));
let b = scene.add_trap(Trap::new(Vec3::new(2.0, 0.0, 0.0), TrapKind::Static));
scene.fire_gate_at(cz, vec![vec![a, b]], None, 0.5); // one 2-qubit instance
```

- **Style**: edit with `scene.edit_gate(id, |g| { g.name = ..; g.style = ..; })`.
- **Fire (instant)**: `scene.fire_gate_at(gate, groups, zone, duration)` draws
  the overlay at the cursor. Each group is the traps lit by one simultaneous
  gate instance: one trap for a 1-qubit gate, a pair for a 2-qubit gate.
- **Fire (timeline)**: in a sequence, `seq.gate(gate, groups, duration)` or
  `seq.gate_in_zone(gate, groups, zone, duration)` to also illuminate a zone.
- **Query / remove**: `scene.gate_count()`, `scene.gate(id)`,
  `scene.remove_gate(id)`.

See [sequences](./sequences.md).

### Group

An ensemble of entities — atoms, tweezers, or other groups — that move together
and forward commands as one. Anchored to one member. Build with
`scene.create_group(members)`.

```rust
use atomdance_scene::{GroupMember, Scene, Atom};
use glam::Vec3;

let mut scene = Scene::new();
let a = scene.add_atom(Atom::new(Vec3::new(0.0, 0.0, 0.0)));
let b = scene.add_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0)));
let g = scene.create_group(vec![GroupMember::Atom(a), GroupMember::Atom(b)]).unwrap();
scene.move_group_in(g, Vec3::new(0.0, 5.0, 0.0), 1.0); // both atoms shift up together
```

- **Move**: `scene.move_group_in(id, delta, duration)` moves the whole group by
  one displacement. Every member rides it through the same bind/carry a tweezer
  uses to carry an atom — so a tweezer in the group carries the atoms it holds
  (transitive), and a group nested as a member rides its parent.
- **Membership**: `scene.add_to_group(id, member)`,
  `scene.remove_from_group(id, member)`, `scene.set_group_anchor(id, member)`.
  An entity belongs to at most one group at a time; cycles are rejected.
- **Activate (forwarded)**: `scene.group_turn_on_at`/`group_turn_off_at`/
  `group_pickup_at` apply to the group's tweezers.
- **Query / remove**: `scene.group_count()`, `scene.group(id)`,
  `scene.group_anchor_position(id)`, `scene.remove_group(id)`.

### Camera

The view. Configure the orthographic camera with
`scene.set_camera(CameraMode::Orthographic { center, zoom, rotation })`, or
auto-frame content with `scene.fit_to_content(padding)`. For a 3D view, set
`CameraMode::Perspective { eye, target, up, fov_y }` (`fov_y` in radians);
off-screen renders and the viewer draw through it. Read the camera back with
`scene.camera().mode`.

- **Pan / zoom**: `scene.animate_camera_center(to, transition)` and
  `scene.animate_camera_zoom(to, transition)`.

See [animation](./animation.md).

## Lifetime

One rule decides when an atom, trap or shape exists:

- **`add_*`**: the entity exists from the start (it is in the base frame).
- **`spawn_*`**: it exists from the spawn time on (`Sequence::spawn_atom`,
  `Timeline::spawn_atom`, `scene.spawn_atom_at`). It takes a full template
  (`Atom`, `Trap`, any `Shape`), so it can carry any style, label or role.
- **`despawn_*`**: it is gone from that time on, whatever its origin.

There are four ways to make an entity go away. Pick by what should happen when
you seek back in time:

| Verb | Meaning |
|---|---|
| `scene.remove_*` | Edits the base frame: gone at all times. |
| `hide_*` / `set_*_visible` | Still exists, not drawn. A later `show_*` brings it back. |
| `seq.lose` | The loss effect: drops off its carrier, fades out, leaves a ghost marker and a `"loss"` event. |
| `despawn_*` | Gone from this time on. Seeking earlier shows it again. |

`despawn` works on any entity. A spawned one leaves the scene's entity map, so
it costs no memory once gone. An added one stays in the base frame and is
hidden instead, so it still counts in `atom_count()`, iterates in `atoms()`,
and `scene.atom(id)` returns it with `visible == false`. Picking,
`nearest_atom`, zone `atoms_inside`, overlap checks, smart `pickup`, gate
overlays and trajectory trails all skip hidden entities, so for those it
behaves as gone. If it was being carried when despawned, it keeps following
its carrier while hidden (use `lose` to drop it off). `commit` keeps it, hidden.

## Operations

A short definition of each column. The element sections above list the exact
method for each element; this is the cross-element view.

- **Create**: add the element to the scene. Entities go in with
  `scene.add_trap` / `add_atom` / `add_shape`, or join mid-timeline with
  `spawn_*` (see [lifetime](#lifetime)); first-class objects are built
  against the scene (`Aod::new`, `Zone::new`, `Axis::new`, `ScaleBar::new`,
  `Grid::new`, `Gate::new`) and stored with the matching `scene.add_*`.
- **Query**: read state. Scene-level: `scene.traps()`, `scene.atoms()`,
  `scene.*_count()`, `scene.nearest_atom(point)`. Spatial:
  `scene.pick(point, radius)`, `scene.overlapping_atoms(tol)`,
  `scene.atoms_outside_rect(min, max)`.
- **Remove**: delete the element. Entities: `scene.remove_trap` /
  `remove_atom` / `remove_shape`, or `despawn_*` to end it from a point in the
  timeline (see [lifetime](#lifetime)). Objects: `scene.remove_*`, which also drops
  any backing shapes.
- **Move**: change position. Instant via `scene.set_*_position` /
  `scene.teleport_*`; animated via `scene.move_*_in(id, to, duration)` (physical
  motion profile). For an AOD, movement is a tone *sweep*; a zone moves when its
  member traps move.
- **Colour**: set or animate colour. Atoms and traps take a colour directly
  (`set_*_color`, `animate_*_color`); shapes split into fill and stroke; AODs and
  zones recolour their spots/area.
- **Opacity / intensity**: fade an element (atom opacity, shape opacity, AOD
  alpha) or ramp a trap's beam intensity (`animate_trap_intensity`).
- **Visibility**: show or hide. Instant via `scene.set_*_visible`; at a point in
  a timeline via `scene.set_*_visible_at`.
- **Style / label**: appearance not covered by colour (radius, glow, border,
  ticks) set through the element's `*Style` struct, and text via `EntityLabel`.
- **Carry**: bind an atom to a tweezer (`seq.pickup` / `seq.drop`) or to an AOD
  spot (`seq.aod_pickup` / `seq.aod_drop`) so it follows the carrier's motion.
- **Activate**: turn a tweezer or AOD on/off, with an optional fade duration.
- **Select / pick**: mark traps/atoms as selected (`select_*` / `deselect_*` /
  `toggle_select_*`) or hit-test the scene at a point (`pick`).
- **Fire**: draw a [gate](#gate)'s overlay on groups of traps for a duration,
  instantly (`scene.fire_gate_at`) or as a timeline event (`seq.gate` /
  `seq.gate_in_zone`).

Operations that act on the scene as a whole rather than one element, such as
building [sequences and timelines](./sequences.md), [saving and
loading](./persistence.md), and [rendering or export](./rendering.md), have
their own pages.
