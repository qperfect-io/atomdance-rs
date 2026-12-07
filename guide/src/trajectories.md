# Trajectories

A trajectory is a record of sampled entity motion over time: per-entity
`(times, positions)` samples that an external simulator already produced.
Playing it interpolates linearly between the samples.

This is the counterpart to a [sequence](./sequences.md). A sequence is something
you *author*, and it compiles straight-line moves through motion profiles. A
trajectory is something you *import*, carrying the exact path a simulator
computed.

## Replaying a simulator path

Build a `Trajectory`, push a `TrajectoryTrack` per entity, then play it. Tracks
target entities that already exist in the scene by their FFI key
(`scene.atom_key` / `scene.trap_key`), so create the entity first:

```rust
use atomdance_scene::{Scene, Atom};
use atomdance_scene::trajectory::{Trajectory, TrajectoryTrack, EntityId, DocEvent, EventCategory};
use glam::Vec3;

let mut scene = Scene::new();
let atom = scene.add_atom(Atom::new(Vec3::ZERO));

let mut doc = Trajectory::new();
doc.units.time = Some("µs".into());
doc.units.time_us = Some(1.0);
doc.tracks.push(TrajectoryTrack {
    target: EntityId::atom(scene.atom_key(atom)),
    times: vec![0.0, 100.0],
    positions: vec![Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0)],
});
doc.measurements.push(DocEvent {
    time: 100.0,
    label: "readout".into(),
    target: Some(EntityId::atom(scene.atom_key(atom))),
    category: EventCategory::Measurement,
});

let report = scene.play_trajectory(&doc)?;
println!("{} tracks resolved, {} skipped", report.resolved, report.unresolved);
```

`play_trajectory` returns a `TrajectoryReport`: how many tracks bound to live
entities, how many were skipped, and human-readable `warnings` for each skip (an
unresolved target, empty or mismatched samples). Only a newer
`schema_version` than this build understands is a hard `TrajectoryError`; a
partially-applicable document still plays. Targets can also be matched by label
text with `EntityId::atom_named` / `trap_named`. The `units` are presentation
metadata; `time_us` drives the playback cursor and labels (see also
`scene.set_time_scale`).

A trajectory serialises to JSON when `atomdance-scene` is built with the `serde`
feature, so a simulator can export one and you replay it directly:

```rust
let doc = Trajectory::from_json(&std::fs::read_to_string("run.json")?)?;
scene.play_trajectory(&doc)?;
```

## Events during playback

`drain_timeline_events` returns the events crossed since the last call, each a
`FiredEvent` with `time`, `label`, `category`, and an optional `target`. Events
fire once as playback advances past their time during `tick`, never on a seek.
Poll it each frame to react to markers and measurements:

```rust
scene.advance(dt);
for ev in scene.drain_timeline_events() {
    println!("{} {} {:?}", ev.time, ev.label, ev.category);
}
```

Both `Trajectory::events` (generic markers) and `Trajectory::measurements` play
back the same way and surface through this drain.

## Recording paths

The inverse direction: have the scene record where atoms go as a timeline plays,
then read the captured paths.

```rust
scene.set_record_trajectories(true);
scene.play(&seq, 1.0, false)?;
// advance playback; each tick samples every atom's position
scene.advance(dt);

for (atom, path) in scene.trajectories() {
    println!("{atom:?}: {} samples", path.len());
}

scene.clear_trajectories();
```

`trajectories()` returns a map of `AtomId` to the sampled `Vec3` path; the
renderer also draws these as fading trails behind atoms. Use this to turn an
authored sequence into sampled tracks, for handing motion back to a simulator or
another tool.
