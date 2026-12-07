# Entities

A scene contains three kinds of entities: **traps**, **atoms**, and **shapes**.
Each is stored in a `SlotMap` and accessed via a typed ID.

## Traps

A trap represents an optical potential site.  It can be **static** (SLM,
lattice, metasurface) or **dynamic** (AOD tweezer — can move and carry atoms).

```rust
use atomdance_scene::{Trap, TrapKind, TrapStyle, Color};
use glam::Vec3;

// Default static trap — all style fields are `None` and resolve to the
// scene's current theme when drawn.
let trap = Trap::new(Vec3::ZERO, TrapKind::Static);

// Dynamic tweezer with a couple of fields overridden. `None` fields still
// track the theme, so radius/glow update automatically when you swap themes.
let mut tw = Trap::new(Vec3::new(5.0, 0.0, 0.0), TrapKind::Dynamic);
tw.style.color = Some(Color::RED);
tw.style.radius = Some(0.4);

let tw_id = scene.add_trap(tw);
```

### Trap properties

| Field | Type | Description |
|-------|------|-------------|
| `position` | `Vec3` | World-space position |
| `intensity` | `f32` | 0.0–1.0 (for dimming effects) |
| `kind` | `TrapKind` | `Static` or `Dynamic` |
| `style` | `TrapStyle` | Per-field `Option<T>` overrides — `None` resolves from the scene's theme |
| `visible` | `bool` | Whether to draw this trap |

## Atoms

An atom is a particle entity.  It has a position, style, and visibility.

```rust
use atomdance_scene::{Atom, AtomStyle, Color};

// Default atom — every style field is `None`; looks like the theme's atom.
let atom1 = scene.add_atom(Atom::new(Vec3::ZERO));

// Override just the colour (e.g. ancilla vs data atoms). Radius, glow, etc.
// still follow the theme.
let mut atom = Atom::new(Vec3::new(1.0, 0.0, 0.0));
atom.style.color = Some(Color::rgb(0.25, 0.85, 0.35));  // green
let atom2 = scene.add_atom(atom);

// Fully-custom style via the builder.
let atom3 = scene.add_atom(
    Atom::new(Vec3::new(2.0, 0.0, 0.0)).with_style(AtomStyle {
        color: Some(Color::RED),
        radius: Some(0.25),
        ..Default::default()
    }),
);
```

### Atom properties

| Field | Type | Description |
|-------|------|-------------|
| `position` | `Vec3` | World-space position |
| `style` | `AtomStyle` | Per-field `Option<T>` overrides — `None` resolves from the scene's theme |
| `visible` | `bool` | Whether to draw this atom |

### Roles

A `Role` is a named `AtomStyle` shared by many atoms, such as "data" and
"ancilla". Editing the role restyles every atom that has it. Each field
resolves atom override → role → theme.

```rust
use atomdance_scene::{AtomStyle, Color, MarkerShape, Role};

let ancilla = scene.add_role(Role::new("ancilla", AtomStyle {
    color: Some(Color::rgb(1.0, 0.6, 0.2)),
    shape: Some(MarkerShape::Square),
    ..Default::default()
}));
scene.set_atom_role(atom_id, Some(ancilla));
scene.set_atom_role(atom_id, None);  // back to the theme's look
```

### Resolving styles

Both `AtomStyle` and `TrapStyle` store per-field `Option<T>` values: `None`
means "resolve from the scene's active theme", `Some(x)` is an explicit
override that won't move when the theme changes.

To get concrete values for rendering, use `Scene::resolve_atom_style` or
`Scene::resolve_trap_style`, which return a
[`ResolvedAtomStyle`](https://docs.rs/atomdance-scene/latest/atomdance_scene/struct.ResolvedAtomStyle.html)
/ [`ResolvedTrapStyle`](https://docs.rs/atomdance-scene/latest/atomdance_scene/struct.ResolvedTrapStyle.html)
with all fields materialised:

```rust
let atom = scene.atom(atom_id).unwrap();
let resolved = scene.resolve_atom_style(atom);
println!("effective colour: {:?}", resolved.color);
```

## Shapes

Shapes are geometric overlays: rectangles, circles, lines, polygons, text,
and arrows.  They don't interact with traps or atoms — they're purely visual.

```rust
use atomdance_scene::{Shape, ShapeStyle, Stroke, Color, Layer};

// A semi-transparent blue rectangle on the background layer.
let style = ShapeStyle::filled(Color::rgba(0.2, 0.5, 1.0, 0.1))
    .with_layer(Layer::Background);
let rect = Shape::rect(
    Vec3::new(-1.0, -1.0, 0.0),
    Vec3::new(5.0, 5.0, 0.0),
    style,
);
let shape_id = scene.add_shape(rect);
```

### Shape kinds

| Variant | Description |
|---------|-------------|
| `Rect { min, max }` | Axis-aligned rectangle |
| `Circle { center, radius }` | Circle |
| `Polygon { vertices }` | Arbitrary polygon |
| `Line { points, closed }` | Polyline or closed loop |
| `Text { position, text, anchor }` | Text label |
| `Arrow { from, to }` | Arrow with head |

### Draw order (back to front)

Background shapes → Traps → Atoms → Foreground shapes → Overlay shapes → Text

## Camera

The camera controls what part of the scene is visible.  The default is an
orthographic (top-down 2D) view.

```rust
use atomdance_scene::CameraMode;
use glam::Vec2;

// Set a specific view.
scene.set_camera(CameraMode::Orthographic {
    center: Vec2::new(5.0, 3.0),
    zoom: 20.0,       // world units visible per screen height
    rotation: 0.0,
});

// Or auto-fit to show everything.
scene.fit_to_content(2.0);
```

A perspective mode is also available for 3D views:

```rust
scene.set_camera(CameraMode::Perspective {
    eye: Vec3::new(0.0, -20.0, 15.0),
    target: Vec3::ZERO,
    up: Vec3::Z,
    fov_y: 0.8,
});
```

## Removing entities

```rust
scene.remove_trap(trap_id);   // returns Option<Trap>
scene.remove_atom(atom_id);   // returns Option<Atom>
scene.remove_shape(shape_id); // returns Option<Shape>
```

After removal the ID becomes invalid.  Accessing it returns `None`.

`remove_*` edits the base frame, so the entity is gone at every time. To end
an entity's presence from a point in the timeline instead, despawn it: it is
gone from there on and seeking earlier shows it again. This works the same for
added and spawned entities:

```rust
use atomdance_scene::{Atom, Scene, Sequence};
use glam::Vec3;

let mut scene = Scene::new();
let a = scene.add_atom(Atom::new(Vec3::ZERO));

let mut seq = Sequence::new(5.0);
let b = seq.spawn_atom(Atom::new(Vec3::X), Some(0.3)); // exists from here on
seq.wait_all(1.0);
seq.despawn_atom(a, Some(0.3)); // added atom: hidden from here on
seq.despawn_atom(b, None);      // spawned atom: leaves the scene
scene.append(&seq).unwrap();
```

See [lifetime](./elements.md#lifetime) for how `remove`, `hide`, `lose` and
`despawn` differ.
