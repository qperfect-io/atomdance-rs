# Animation

atomdance has **one animation system**: a single append-only session timeline.
The displayed state is a pure function of time — a base `Frame` plus the
timeline applied up to the current cursor — so everything scrubs, replays, and
exports together.

Two APIs feed that one timeline:

1. **Per-property tweens** — `animate_*` methods append a timed entry at the
   cursor.  Good for interactive, one-off transitions.
2. **Sequences** — declare multi-step workflows that compile into timeline
   entries.  Covered in the [next chapter](./sequences.md).

This chapter covers per-property tweens.

## Transitions

Every animated mutation takes a `Transition` that specifies the duration and
easing curve:

```rust
use atomdance_scene::{Transition, Easing};

// 0.5 seconds, smooth acceleration.
let t = Transition::new(0.5, Easing::CubicInOut);

// Instant (jump to target immediately).
let instant = Transition::instant();

// With a delay before starting.
let delayed = Transition::new(1.0, Easing::Linear).with_delay(0.3);
```

The default transition is 0.3 seconds with `CubicInOut` easing.

## Easing curves

| Variant | Effect |
|---------|--------|
| `Linear` | Constant speed |
| `CubicInOut` | Smooth acceleration and deceleration (default) |
| `CubicIn` | Slow start, fast end |
| `CubicOut` | Fast start, slow end |
| `Step` | Instant jump at the end of the duration |

## Animating entity properties

```rust
use glam::Vec3;
use atomdance_scene::{Transition, Easing, Color};

let t = Transition::new(0.5, Easing::CubicInOut);

// Position
scene.animate_atom_position(atom_id, Vec3::new(5.0, 3.0, 0.0), t);
scene.animate_trap_position(trap_id, Vec3::new(10.0, 0.0, 0.0), t);

// Colour
scene.animate_atom_color(atom_id, Color::RED, t);

// Trap intensity (0.0 = off, 1.0 = full)
scene.animate_trap_intensity(trap_id, 0.5, t);
```

## Animating the camera

```rust
use glam::Vec2;

scene.animate_camera_center(Vec2::new(5.0, 3.0), t);
scene.animate_camera_zoom(20.0, t);
```

## Advancing time

The timeline doesn't progress on its own.  Call `tick(dt)` each frame to
advance the cursor and derive the displayed frame:

```rust
// In a game loop:
scene.advance(0.016);  // ~60 FPS

// Check whether the timeline is still playing toward unfinished entries.
if scene.is_animating() {
    // keep ticking
}
```

When you open a `Viewer`, the viewer owns the clock and ticks each frame, so you
do **not** tick yourself while it is open — driving both would double-advance
time. Headless (offscreen render, video export) you drive `tick` in the loop.

## Trajectory recording

Enable trajectory recording to capture the path atoms take over time.
Trajectories are rendered as fading trails behind atoms.

```rust
scene.set_record_trajectories(true);

// Later, read recorded positions:
for (atom_id, positions) in scene.trajectories() {
    println!("{atom_id:?}: {} samples", positions.len());
}

// Clear when done.
scene.clear_trajectories();
```
