# Sequences & timeline

For multi-step transport workflows — pickup, move, drop, repeat — the library
provides a declarative `Sequence` that compiles into a seekable `Timeline`.

## Building a sequence

```rust
use atomdance_scene::Sequence;
use glam::Vec3;

let mut seq = Sequence::new(5.0);  // default max velocity (world units / sec)

// Tweezer-centric workflow: bind, move, unbind.
seq.bind(atom_id, tweezer_id);
seq.move_tweezer(tweezer_id, Vec3::new(5.0, 3.0, 0.0)); // by (5, 3)
seq.unbind(atom_id);
```

### Pickup and drop

Carry is derived from `Pickup` / `Drop` markers, not from baked moves.
`seq.bind(atom, tweezer)` records that the tweezer is carrying the atom;
`seq.unbind(atom)` releases it.  Between the two, the tweezer's displacement
is added to the atom's own motion, so it tracks the tweezer.

```rust
seq.bind(atom_id, tweezer_id);
seq.move_tweezer(tweezer_id, Vec3::new(5.0, 3.0, 0.0));  // atom follows
seq.unbind(atom_id);
```

There are no pickup modes.  The tweezer is not snapped onto the atom: whatever
offset exists between them at pickup is preserved for the whole pickup-to-drop
interval.

### By a delta or to a position

There are two animated moves, and they read the vector differently:

- `move_tweezer` / `move_atom` / `move_trap` move **by** `delta`: a
  displacement added to wherever the entity is at that point of the sequence.
- `move_tweezer_to` / `move_atom_to` / `move_trap_to` move **to** `to`: an
  absolute position.

```rust
// The tweezer starts at (3, 0, 0).
seq.move_tweezer(tw, Vec3::new(4.0, 0.0, 0.0));         // by (4, 0): now at (7, 0)
seq.move_tweezer_to(tw, Vec3::new(3.0, 0.0, 0.0), None); // back to (3, 0)
seq.move_tweezer(tw, Vec3::ZERO);                        // by zero: does not move
```

The compiler lowers a `_to` move to an ordinary relative move, with the delta
taken from the entity's position after its earlier instructions (moves,
teleports, turn-ons). The timeline stays displacement-native, and the move
times and chains exactly like the relative one. The last argument is an
optional `Profile`: `None` uses the sequence default, and
`Some(profile.with_duration(d))` pins the time. `place_atom` /
`teleport_tweezer` are the instant versions.

The compiler has to know where the entity is. An atom whose position is only
decided at playback, because it is bound to an AOD tone (`bind_tone`) or because
a smart `pickup` / `aod_pickup` came earlier in the sequence, makes
`move_atom_to` fail with `CompileError::UnknownPosition`; use `move_atom` for
it. An atom attached with `bind` is fine: its tracked position includes the
tweezer's moves.

### Chaining

Consecutive instructions on the **same entity** chain automatically — the
second starts when the first finishes.  Instructions on **different entities**
run in parallel.

```rust
// These two moves happen simultaneously (different atoms):
seq.move_atom_to(atom_a, target_a, None);
seq.move_atom_to(atom_b, target_b, None);

// This move waits for atom_a's first move to finish:
seq.move_atom_to(atom_a, target_c, None);
```

### Barriers

A `barrier()` synchronises all entities.  Nothing after the barrier begins
until everything before it has finished.

```rust
seq.move_atom_to(atom_a, target_a, None);   // takes 1.0s
seq.move_atom_to(atom_b, target_b, None);   // takes 0.3s
seq.barrier();                               // waits for atom_a (the slower one)
seq.move_atom_to(atom_b, target_c, None);   // starts at t=1.0s
```

### Instant positioning

```rust
// Zero-duration positioning (no animation).
seq.place_atom(atom_id, Vec3::new(0.0, 0.0, 0.0));
seq.teleport_tweezer(tw_id, Vec3::new(5.0, 0.0, 0.0));
```

### Property changes

```rust
use atomdance_scene::Color;

seq.set_color(atom_id, Color::RED, Some(0.5));  // fade to red over 0.5s
seq.set_opacity(atom_id, 0.5, None);            // instant opacity change
seq.set_intensity(trap_id, 0.3, Some(1.0));     // dim trap over 1.0s
```

### Loss and heralding

`lose` drops an atom off whatever carries it, fades it out and leaves a ghost
(a dashed ring with a cross). `herald` flashes a ring on atoms, in the theme's
`herald_success_color` or `herald_failure_color`. Both emit `Measurement`
events (`"loss"`, `"herald: success"`, `"herald: failure"`).

```rust
seq.lose(atom_id, 0.3);                                // fade over 0.3s
seq.herald(vec![a.into(), b.into()], true, 0.5);       // success flash
```

A loss happens at the atom's own cursor. A smart `pickup` does not advance it,
so put a `wait_all` before losing an atom picked up that way.

### Spawn and despawn

`spawn_atom` / `spawn_trap` / `spawn_shape` add an entity from the current
cursor on and return a handle that later instructions take like any id. The
template is a full `Atom`, `Trap` or `Shape`, so style, label and role carry
over. `despawn_*` ends any entity from the cursor on: a spawned one leaves the
scene, an added one is hidden.

```rust
use atomdance_scene::{Atom, AtomStyle, Sequence};
use glam::Vec3;

let mut seq = Sequence::new(5.0);
let style = AtomStyle { glow: Some(0.5), ..Default::default() };
let fresh = seq.spawn_atom(Atom::new(Vec3::ZERO).with_style(style), Some(0.3));
seq.move_atom(fresh, Vec3::new(4.0, 0.0, 0.0));
seq.despawn_atom(fresh, Some(0.3));
```

See [lifetime](./elements.md#lifetime) for the full rule.

### Camera

Camera center, zoom, and rotation can be scripted in a sequence.  They
participate in barriers and timeline seeking.

```rust
use glam::Vec2;

// Pan and zoom simultaneously — each has its own time cursor.
seq.set_camera_center(Vec2::new(5.0, 3.0), Some(1.0));
seq.set_camera_zoom(20.0, Some(1.0));
seq.barrier();

// With explicit easing (default is CubicInOut).
use atomdance_scene::Easing;
seq.set_camera_zoom_eased(10.0, Some(0.5), Easing::CubicOut);
```

Camera center, zoom, and rotation each have **independent time cursors**, so
they animate in parallel.  This is different from entity properties (colour,
opacity, intensity), which share the entity's cursor and chain sequentially.

## Motion profiles

Moves use a constant-jerk profile by default (smooth trapezoidal velocity).
Alternative profiles are available:

```rust
use atomdance_scene::MotionProfileSpec;

// Set for all subsequent moves.
seq.set_default_profile(MotionProfileSpec::sta_min_jerk());

// Available profiles:
// - MotionProfileSpec::ConstantJerk     (default, smooth trapezoidal)
// - MotionProfileSpec::Linear           (constant velocity)
// - MotionProfileSpec::sta_min_jerk()   (5th-order minimum-jerk polynomial)
// - MotionProfileSpec::sta_smooth_7()   (7th-order smooth polynomial)
// - MotionProfileSpec::StaPolynomial { coeffs }  (custom polynomial)
```

## Compiling and playing

`Scene::append` compiles a sequence from the timeline's **end-state** and appends
it, so chained calls continue from one another — the whole session is one
timeline you can scrub, replay, and export. Appending starts no clock:

```rust
// Compile from the end-state and append (the recommended entry point).
scene.append(&seq)?;

// A second append continues from where the first ended.
scene.append(&seq2)?;
```

To append a pre-compiled timeline directly (e.g. one loaded from a `Document`),
use `append_timeline`:

```rust
let timeline = seq.compile(&scene)?;   // compiles against the current state
scene.append_timeline(timeline);
```

## Cursor and transport

The scene is a pure function of its cursor — it has no play/pause/speed. Those
live on a driver (the viewer); the scene only seeks:

```rust
scene.seek(1.5);         // silent scrub anywhere in the session
scene.advance(0.1);      // one playback step (fires crossed events)
scene.cursor();          // current time
scene.reset_playback();  // drop the timeline, rewind to the base figure
scene.commit();          // bake the end-state into a fresh base, clear history
scene.stop();            // commit at the current cursor instead

// Transport (play/pause/speed) is on the viewer:
let viewer = Viewer::open(scene.clone());
viewer.pause();  viewer.resume();  viewer.set_speed(2.0);  viewer.seek(1.5);

// Queries
scene.has_timeline();             // timeline loaded?
scene.timeline_progress();        // 0.0 – 1.0
scene.timeline_duration();        // total seconds

// Instruction stepping: every distinct segment, event or step start
scene.next_instruction(scene.cursor());   // Option<f32>
scene.prev_instruction(scene.cursor());
```

Seeking restores the scene to its pre-timeline state and then re-applies the
timeline up to the seek time.  This ensures correct positions even for
entities that aren't touched by the timeline.

## Saving for later

Sequences serialise to JSON or postcard when `atomdance-scene` is built
with the `serde` feature.  But a sequence is transient authoring sugar:
to persist an animation, let `scene.play` compile it into the scene's
timeline, then save the scene as a [`Document`](./persistence.md) —
base frame + timeline + metadata, one animation per file.  See
**Saving and loading** for details.
