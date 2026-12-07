# Picking & inspection

Tools for reading a scene back: finding entities at a point, selecting them, and
checking a layout for problems. These are queries and do not change the scene,
except selection, which only affects the highlight overlay. They build on the
primitives covered in [entities](./entities.md).

## Picking

`pick` finds the visible entities within a radius of a world position, sorted by
distance (closest first). It returns `HitResult`s, each carrying an `EntityRef`
(`Trap`, `Atom`, or `Shape`) and the `distance`:

```rust
use atomdance_scene::EntityRef;
use glam::Vec2;

for hit in scene.pick(Vec2::new(2.0, 1.0), 0.5) {
    match hit.entity {
        EntityRef::Atom(id) => println!("atom {id:?} at {}", hit.distance),
        EntityRef::Trap(id) => println!("trap {id:?} at {}", hit.distance),
        EntityRef::Shape(id) => println!("shape {id:?} at {}", hit.distance),
    }
}
```

`nearest_atom(point)` is a shortcut for the single closest visible atom,
returning `(AtomId, squared_distance)`. To turn a mouse click into world
coordinates first, use `screen_to_world(sx, sy, viewport_w, viewport_h)`; the
inverse, `world_to_screen`, places an overlay at a world point.

```rust
let world = scene.screen_to_world(mouse_x, mouse_y, 800.0, 600.0);
if let Some((atom, _d2)) = scene.nearest_atom(world) {
    scene.select_atom(atom);
}
```

## Selection

Selection marks traps and atoms with a highlight ring. It is independent of
picking; you choose what goes in the selection. Atoms and traps are selected
separately:

```rust
scene.select_atom(atom);
scene.select_trap(trap);
scene.toggle_select_atom(atom);

scene.is_atom_selected(atom);    // true
scene.selected_atoms();          // Vec<AtomId>
scene.selected_traps();          // Vec<TrapId>
scene.selection_count();         // how many in total

scene.deselect_trap(trap);
scene.clear_selection();
```

Style the highlight with `set_selection_style`:

```rust
use atomdance_scene::{SelectionStyle, Color};

scene.set_selection_style(SelectionStyle {
    color: Color::CYAN,
    ring_width: 0.08,
    expansion: 0.15,
    ..Default::default()
});
```

## Validation

These checks help catch layout mistakes before rendering. The library does no
physics, so these are geometric sanity checks, not constraints. They consider
visible entities only.

```rust
use glam::Vec2;

// Pairs closer than a tolerance (likely overlapping). Each tuple is
// (a, b, distance), sorted closest first:
for (a, b, dist) in scene.overlapping_atoms(0.5) {
    println!("too close: {a:?} {b:?} {dist}");
}
scene.overlapping_traps(0.5);

// Entities whose centre lies outside an expected rectangle:
scene.atoms_outside_rect(Vec2::ZERO, Vec2::new(10.0, 10.0));
scene.traps_outside_rect(Vec2::ZERO, Vec2::new(10.0, 10.0));
```

The `*_outside_rect` checks return the offending ids; `atoms_inside_rect` is the
complementary query (the one [`Zone::atoms_inside`](./objects.md) builds on).
