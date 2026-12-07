# Scene objects

Beyond traps, atoms, and shapes, a scene carries higher-level objects that label
and structure it: zones, axes, scale bars, grids, and gates. Each is a stored,
editable object that manages its own drawing. See the [capability
matrix](./elements.md) for where each operation applies, and
[entities](./entities.md) for the primitives they build on.

Every first-class object follows the same pattern: construct it with
`T::new(...)`, store it with `scene.add_*(obj)` to get an id, mutate it with
`scene.edit_*(id, |obj| ...)` (which rebuilds the object's backing shapes), and
drop it with `scene.remove_*(id)` (which also removes those shapes).

## Zones

A zone is a named region over a set of traps, drawn as a filled area with an
optional label. Build one of three ways: `Zone::new` for an empty rectangle,
`Zone::with_grid` to lay down a grid of static traps inside it, or
`Zone::from_traps` to wrap traps that already exist.

```rust
use atomdance_scene::{Scene, Zone, ZoneStyle, ZoneRole};
use glam::Vec2;

let mut scene = Scene::new();

let style = ZoneStyle { color: atomdance_scene::Color::hex(0x3355ffff), ..Default::default() };
let zone = Zone::with_grid(
    &mut scene,
    Some("storage"),
    Vec2::new(0.0, 0.0),   // min: grid extent
    Vec2::new(4.0, 4.0),   // max
    style,
    4, 4,                  // cols, rows
    atomdance_scene::TrapStyle::default(),
);
let id = scene.add_zone(zone);
```

Stored zones persist in snapshots and re-edit. Zone methods that touch the rest
of the scene (recolouring, renaming, retinting member traps) take `&mut Scene`,
so mutate through `edit_zone`, whose closure receives both the zone and the
scene:

```rust
scene.edit_zone(id, |z, scene| {
    z.set_color(scene, atomdance_scene::Color::hex(0xffaa00ff));
    z.set_role(Some(ZoneRole::Storage));
});
```

Query a zone directly: `zone.contains(x, y)` is a point-in-zone test,
`zone.atoms_inside(&scene)` returns the atoms currently within the region, and
`zone.trap_count()`, `zone.cols()`, `zone.rows()`, `zone.bounds()` report its
geometry. The scene-wide `scene.zone_count()` counts stored zones.

`ZoneRole` (`Storage`, `Entangling`, `Readout`, `Loading`) is a tag for
introspection and host-side theming; the renderer does not treat roles
specially.

## Axes

`Axis::new` draws a measured coordinate frame: a horizontal arm, a vertical arm,
or an L of both sharing an origin, each with evenly spaced ticks and numeric
labels. `AxisKind` selects the form; tick positions are world coordinates.

```rust
use atomdance_scene::{Axis, AxisKind, AxisStyle};
use glam::Vec3;

let axis = Axis::new(
    &mut scene,
    Vec3::ZERO,          // bottom-left origin
    AxisKind::Corner,    // L: +X and +Y arms
    10.0,                // width (+X extent)
    6.0,                 // height (+Y extent)
    2.0,                 // major spacing
    false,               // relative labels?
    AxisStyle::default(),
);
let ax = scene.add_axis(axis);
```

By default labels read absolute scaled world coordinates, so the origin reads
its world x/y. Set `relative` to `true` to make the origin read `0` and count
from there. `AxisStyle::default()` inherits the current theme; edit the
definition and the backing shapes regenerate:

```rust
scene.edit_axis(ax, |a| a.major_spacing = 1.0);
```

## Scale bars

`ScaleBar::new` draws a world-space bar marking a known distance, with end caps
and a numeric label:

```rust
use atomdance_scene::{ScaleBar, ScaleBarStyle};
use glam::Vec3;

let bar = ScaleBar::new(&mut scene, Vec3::new(2.0, -1.0, 0.0), 5.0, ScaleBarStyle::default());
let bid = scene.add_scale_bar(bar);
```

The default stroke width suits µm-scale scenes; widen it through the style for
larger scenes. Remove with `scene.remove_scale_bar(bid)`.

## Grids

`Grid::new` lays down a rectangular grid of overlay lines, useful as a
background reference:

```rust
use atomdance_scene::{Grid, Stroke, Color};
use glam::Vec3;

let grid = Grid::new(
    &mut scene,
    Vec3::ZERO,                         // origin
    8, 8,                               // cols, rows
    1.0,                                // spacing
    Stroke::new(Color::hex(0x333333ff), 0.02),
);
let gid = scene.add_grid(grid);
```

For a grid of *traps* rather than lines, use `Zone::with_grid` (above), which
fills a zone with static traps.

## Gates

A gate is a *type* in the machine's gate set: a name and a dashed-overlay style.
It is static configuration that owns no shapes; you *fire* it on groups of traps
to draw the overlay for a moment. Each group is the traps lit by one
simultaneous gate instance, so one trap for a 1-qubit gate and a pair for a
2-qubit gate.

```rust
use atomdance_scene::{Gate, GateStyle};

let cz = scene.add_gate(Gate::styled("CZ", GateStyle::default()));

// Fire instantly at the cursor (Animate mode):
scene.fire_gate_at(cz, vec![vec![a, b]], None, 1.0);
```

Or fire it as a timeline event inside a sequence (see [sequences](./sequences.md)):

```rust
use atomdance_scene::Sequence;

let mut seq = Sequence::new(5.0);
seq.gate(cz, vec![vec![a, b], vec![c, d]], 1.0);  // two CZ pairs at once
seq.gate_in_zone(cz, vec![vec![a, b]], zone_id, 1.0);  // also light a zone
```

Define each gate type once with `add_gate`, then fire it as often as needed.
`Gate::new(name)` uses the default overlay style; `Gate::styled(name, style)`
sets it explicitly.

While a gate fires, a soft spot of light in the gate's colour swells under
each group and fades again, and a lit zone brightens and dims with it. The
dashed outline stays still. To move it too, pick an animation: `Grow`
scales it up into place, `Bounce` hops up from full size and lands back
in shrinking bounces, `Pulse` breathes. The theme sets the default
(`Theme::gate_animation` and `gate_animation_amplitude`; every built-in theme
keeps outlines still).
`GateStyle::animation` / `animation_amplitude` override it for one gate:

```rust
use atomdance_scene::GateAnimation;

scene.set_gate_animation(GateAnimation::Pulse, 0.3);  // every gate
let grow = GateStyle {
    animation: Some(GateAnimation::Grow),
    animation_amplitude: Some(0.4),
    ..Default::default()
};
let cnot = scene.add_gate(Gate::styled("CNOT", grow));  // just this one
```
