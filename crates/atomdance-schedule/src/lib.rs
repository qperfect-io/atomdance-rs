// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Flat, absolute **schedule** interchange format.
//!
//! A schedule is *what runs on what, starting when, for how long*. Compilers
//! and schedulers for neutral-atom hardware produce one; AtomDance renders it.
//! This crate is the shared format they target — it does not schedule, route,
//! or validate.
//!
//! A [`Sequence`](atomdance_scene::Sequence) is *authored* (cursor-relative,
//! nested) and a [`Timeline`] is *displacement-native*
//! (relative moves, per-entity channels). A scheduler produces neither. What it
//! produces is a flat list of operations, each with an **absolute start**, in
//! its own integer **tick** clock. A [`Schedule`] captures exactly that;
//! [`Schedule::compile`] lowers it into a `Timeline` for playback, using a
//! [`TimeModel`] to map ticks onto AtomDance's scene-time.
//!
//! The crate sits between producers and `atomdance-scene`: it depends only on
//! the scene crate, and its output is an ordinary
//! [`Timeline`] that [`Scene::append_timeline`] plays like any other.
//!
//! Overlap — "start B partway through A" — is the norm in a real schedule and
//! cannot be expressed by a seq/par tree; a flat list of absolutely-timed ops
//! can, which is why the interchange document is flat.
//!
//! ```
//! use atomdance_schedule::{Schedule, ScheduledOp, OpKind, TimeModel};
//! use atomdance_scene::{Scene, Atom, EntityId, Profile};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! let atom = scene.add_atom(Atom::new(Vec3::ZERO));
//!
//! // 100 ticks at 0.01 scene-time/tick = a 1.0-scene-time move to (5, 0, 0).
//! let mut sched = Schedule::new(TimeModel::new(0, 0.01));
//! sched.ops.push(ScheduledOp {
//!     target: EntityId::atom(scene.atom_key(atom)),
//!     start: 0,
//!     duration: 100,
//!     kind: OpKind::MoveTo { to: Vec3::new(5.0, 0.0, 0.0), profile: Profile::constant_jerk_v(100.0) },
//! });
//!
//! scene.append_timeline(sched.compile(&scene).expect("compiles"));
//! scene.advance(1.0);
//! assert!((scene.atom(atom).unwrap().position.x - 5.0).abs() < 1e-3);
//! ```
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg",
    html_favicon_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg"
)]

use atomdance_scene::{
    AnyRef, AtomRef, ChannelKind, CompileError, EntityId, EventCategory, EventSegment,
    Profile, Scene, Segment, SegmentKind, Timeline, TimelineError, TrackId, TrapRef,
};
use glam::Vec3;
use std::collections::HashMap;

/// The schedule schema version this build writes and accepts.
/// [`Schedule::compile`] rejects a document newer than this.
pub const SCHEDULE_SCHEMA_VERSION: u32 = 1;

/// Maps an integer scheduler **tick** to **scene-time**, and back.
///
/// Schedulers count in integer ticks; AtomDance plays in floating-point
/// scene-time.
/// The bridge is linear: `scene = (tick - origin) * scene_per_tick`. A
/// microsecond-based producer sets `scene_per_tick` to its µs-to-scene factor
/// and treats µs as ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TimeModel {
    /// The tick that maps to scene-time 0.
    pub origin: i64,
    /// Scene-time units per tick.
    pub scene_per_tick: f32,
}

impl TimeModel {
    /// A model mapping `origin` to scene-time 0 with `scene_per_tick` scale.
    pub fn new(origin: i64, scene_per_tick: f32) -> Self {
        Self { origin, scene_per_tick }
    }

    /// Absolute scene-time of `tick`.
    pub fn to_scene(&self, tick: i64) -> f64 {
        (tick - self.origin) as f64 * f64::from(self.scene_per_tick)
    }

    /// Scene-time span of a tick *count* (no origin offset — for durations).
    pub fn span_to_scene(&self, ticks: i64) -> f64 {
        ticks as f64 * f64::from(self.scene_per_tick)
    }

    /// The tick nearest to absolute scene-time `t` (inverse of [`to_scene`](Self::to_scene)).
    pub fn to_ticks(&self, t: f64) -> i64 {
        if self.scene_per_tick == 0.0 {
            return self.origin;
        }
        self.origin + (t / f64::from(self.scene_per_tick)).round() as i64
    }
}

/// Identity mapping (tick == scene-time).
impl Default for TimeModel {
    fn default() -> Self {
        Self { origin: 0, scene_per_tick: 1.0 }
    }
}

/// What a scheduled operation does. Each maps to a single scene-`Timeline`
/// segment; positions are **absolute** (the scheduler's frame), not deltas.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum OpKind {
    /// Move the target to absolute position `to` over the op's duration, shaped
    /// by `profile`. The op's duration is honoured as the move's (pinned)
    /// duration; a duration too short for the profile's budget is reported as
    /// [`ScheduleError::Motion`].
    MoveTo {
        /// Absolute target position, in world units.
        to: Vec3,
        /// Motion profile (curve shape and kinematic budget) of the move.
        profile: Profile,
    },
    /// Instantly place the target at `to` (zero duration).
    Teleport {
        /// Absolute position to jump to.
        to: Vec3,
    },
    /// Flip the target's visibility at the op's start.
    SetVisible {
        /// `true` shows the target, `false` hides it.
        visible: bool,
    },
    /// Emit a semantic marker on the events lane at the op's start; `measurement`
    /// tags a mid-circuit readout.
    Marker {
        /// Text reported with the fired event.
        label: String,
        /// Report the event as [`EventCategory::Measurement`] instead of a plain marker.
        measurement: bool,
    },
}

/// One operation in a [`Schedule`]: an absolute `start` and `duration` (in ticks)
/// on a `target`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScheduledOp {
    /// The atom or trap the op acts on, by its FFI key.
    pub target: EntityId,
    /// Absolute start, in scheduler ticks (mapped to scene-time via the
    /// schedule's [`TimeModel`]).
    pub start: i64,
    /// Duration in ticks (`0` for instantaneous ops).
    pub duration: i64,
    /// What the op does.
    pub kind: OpKind,
}

/// A flat, absolute, serialisable schedule — the interchange document.
///
/// Ops target entities that **already exist** in the scene (like a
/// [`Trajectory`](atomdance_scene::Trajectory), a schedule never spawns), keyed
/// by [`EntityId`]'s FFI handle. See the [module docs](self) for the model.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Schedule {
    /// Schema version of the document; [`SCHEDULE_SCHEMA_VERSION`] when built here.
    pub schema_version: u32,
    /// Mapping from scheduler ticks to scene-time.
    pub time: TimeModel,
    /// The operations, in any order; each carries its own absolute start.
    pub ops: Vec<ScheduledOp>,
}

impl Schedule {
    /// An empty schedule with the given tick↔scene-time mapping.
    pub fn new(time: TimeModel) -> Self {
        Self { schema_version: SCHEDULE_SCHEMA_VERSION, time, ops: Vec::new() }
    }

    /// Lower this schedule into a scene [`Timeline`] for playback.
    ///
    /// Absolute [`MoveTo`](OpKind::MoveTo)/[`Teleport`](OpKind::Teleport) targets
    /// are turned into the timeline's displacement-native moves by accumulating
    /// each entity's position from its scene base, so ops must be resolvable
    /// against `scene`. Fails if a target is missing, an op overlaps another on
    /// the same entity channel, or a pinned move duration is infeasible.
    pub fn compile(&self, scene: &Scene) -> Result<Timeline, ScheduleError> {
        if self.schema_version > SCHEDULE_SCHEMA_VERSION {
            return Err(ScheduleError::UnsupportedSchema(self.schema_version));
        }

        // Sort by start so each entity's running position accumulates in order;
        // ties keep input order. Original indices ride along for error messages.
        let mut order: Vec<usize> = (0..self.ops.len()).collect();
        order.sort_by_key(|&i| self.ops[i].start);

        let mut timeline = Timeline::new();
        let mut pos: HashMap<TrackId, Vec3> = HashMap::new();

        for i in order {
            let op = &self.ops[i];
            let owner = scene.resolve_doc_track(&op.target).ok_or(ScheduleError::Unresolved { index: i })?;
            let start = self.time.to_scene(op.start);
            let dur = self.time.span_to_scene(op.duration);

            match &op.kind {
                OpKind::MoveTo { to, profile } => {
                    let from = *pos.entry(owner).or_insert_with(|| base_position(scene, owner));
                    let delta = *to - from;
                    let motion = profile.clone().with_duration(dur as f32).trajectory(delta.length())?;
                    // The pinned span, exact, rather than its f32 copy in `motion`.
                    timeline.insert(owner, ChannelKind::Motion, Segment {
                        start,
                        duration: dur,
                        kind: SegmentKind::Move { delta, profile: motion.profile },
                    })?;
                    pos.insert(owner, *to);
                }
                OpKind::Teleport { to } => {
                    timeline.insert(owner, ChannelKind::Motion, Segment {
                        start,
                        duration: 0.0,
                        kind: SegmentKind::Teleport { to: *to },
                    })?;
                    pos.insert(owner, *to);
                }
                OpKind::SetVisible { visible } => {
                    timeline.insert(owner, ChannelKind::Visibility, Segment {
                        start,
                        duration: 0.0,
                        kind: SegmentKind::Visibility { visible: *visible },
                    })?;
                }
                OpKind::Marker { label, measurement } => {
                    timeline.push_event(EventSegment {
                        time: start as f32,
                        label: label.clone(),
                        target: as_any(owner),
                        category: if *measurement { EventCategory::Measurement } else { EventCategory::Marker },
                    });
                }
            }
        }

        timeline.recompute_duration();
        Ok(timeline)
    }

    /// Serialise to JSON.
    #[cfg(feature = "serde")]
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parse from JSON.
    #[cfg(feature = "serde")]
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
}

/// Scene base position of a resolved track (its `t = 0` anchor for accumulation).
fn base_position(scene: &Scene, owner: TrackId) -> Vec3 {
    match owner {
        TrackId::Atom(AtomRef::Scene(a)) => scene.atom(a).map_or(Vec3::ZERO, |e| e.position),
        TrackId::Trap(TrapRef::Scene(t)) => scene.trap(t).map_or(Vec3::ZERO, |e| e.position),
        _ => Vec3::ZERO,
    }
}

fn as_any(owner: TrackId) -> Option<AnyRef> {
    match owner {
        TrackId::Atom(a) => Some(AnyRef::Atom(a)),
        TrackId::Trap(t) => Some(AnyRef::Trap(t)),
        _ => None,
    }
}

/// A schedule could not be lowered into a timeline.
#[derive(Debug)]
pub enum ScheduleError {
    /// The document's schema is newer than this build supports.
    UnsupportedSchema(u32),
    /// The op at `index` targets an entity not present in the scene.
    Unresolved {
        /// Position of the op in [`Schedule::ops`].
        index: usize,
    },
    /// A move's pinned duration is infeasible for its profile (see [`CompileError`]).
    Motion(CompileError),
    /// Two ops overlap on the same entity channel (a channel is single-valued).
    Overlap(TimelineError),
}

impl std::fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScheduleError::UnsupportedSchema(v) => write!(f, "unsupported schedule schema version {v}"),
            ScheduleError::Unresolved { index } => write!(f, "op {index}: target not found in scene"),
            ScheduleError::Motion(e) => write!(f, "{e}"),
            ScheduleError::Overlap(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ScheduleError {}

impl From<CompileError> for ScheduleError {
    fn from(e: CompileError) -> Self {
        ScheduleError::Motion(e)
    }
}

impl From<TimelineError> for ScheduleError {
    fn from(e: TimelineError) -> Self {
        ScheduleError::Overlap(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomdance_scene::Atom;

    #[test]
    fn time_model_maps_and_inverts() {
        let tm = TimeModel::new(100, 0.5);
        assert_eq!(tm.to_scene(100), 0.0);
        assert_eq!(tm.to_scene(102), 1.0);
        assert_eq!(tm.span_to_scene(4), 2.0);
        assert_eq!(tm.to_ticks(1.0), 102);
    }

    #[test]
    fn compiles_and_plays_absolute_move() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut sched = Schedule::new(TimeModel::new(0, 0.01));
        sched.ops.push(ScheduledOp {
            target: EntityId::atom(scene.atom_key(atom)),
            start: 0,
            duration: 100,
            kind: OpKind::MoveTo { to: Vec3::new(5.0, 0.0, 0.0), profile: Profile::constant_jerk_v(100.0) },
        });

        scene.append_timeline(sched.compile(&scene).expect("compiles"));
        scene.advance(1.0);
        assert!((scene.atom(atom).unwrap().position.x - 5.0).abs() < 1e-3);
    }

    #[test]
    fn accumulates_absolute_targets_into_deltas() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0)));
        let mut sched = Schedule::new(TimeModel::default());
        // Two absolute hops from a non-origin base; deltas must chain correctly.
        for (start, x) in [(0, 5.0), (1, 8.0)] {
            sched.ops.push(ScheduledOp {
                target: EntityId::atom(scene.atom_key(atom)),
                start,
                duration: 1,
                kind: OpKind::MoveTo { to: Vec3::new(x, 0.0, 0.0), profile: Profile::constant_jerk_v(100.0) },
            });
        }
        scene.append_timeline(sched.compile(&scene).expect("compiles"));
        scene.advance(10.0);
        assert!((scene.atom(atom).unwrap().position.x - 8.0).abs() < 1e-3);
    }

    #[test]
    fn resolves_targets_by_label() {
        let mut scene = Scene::new();
        let mut a = Atom::new(Vec3::ZERO);
        a.style.label = Some(atomdance_scene::EntityLabel::new("q0"));
        let atom = scene.add_atom(a);
        let mut sched = Schedule::new(TimeModel::default());
        sched.ops.push(ScheduledOp {
            target: EntityId::atom_named("q0"),
            start: 0,
            duration: 0,
            kind: OpKind::Teleport { to: Vec3::new(3.0, 0.0, 0.0) },
        });
        scene.append_timeline(sched.compile(&scene).expect("label resolves"));
        scene.seek(1.0);
        assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(3.0, 0.0, 0.0));
    }

    #[test]
    fn missing_target_errors() {
        let scene = Scene::new();
        let mut sched = Schedule::new(TimeModel::default());
        sched.ops.push(ScheduledOp {
            target: EntityId::atom(0xDEAD),
            start: 0,
            duration: 1,
            kind: OpKind::Teleport { to: Vec3::ZERO },
        });
        assert!(matches!(sched.compile(&scene), Err(ScheduleError::Unresolved { index: 0 })));
    }

    #[test]
    fn infeasible_pinned_duration_errors() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut sched = Schedule::new(TimeModel::default());
        // 100 units in 1 tick at a velocity-1 budget is far too fast.
        sched.ops.push(ScheduledOp {
            target: EntityId::atom(scene.atom_key(atom)),
            start: 0,
            duration: 1,
            kind: OpKind::MoveTo { to: Vec3::new(100.0, 0.0, 0.0), profile: Profile::constant_jerk_v(1.0) },
        });
        assert!(matches!(sched.compile(&scene), Err(ScheduleError::Motion(_))));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn json_round_trips() {
        let mut sched = Schedule::new(TimeModel::new(10, 0.25));
        sched.ops.push(ScheduledOp {
            target: EntityId::atom(42),
            start: 5,
            duration: 20,
            kind: OpKind::MoveTo { to: Vec3::new(1.0, 2.0, 3.0), profile: Profile::min_jerk(4.0) },
        });
        let json = sched.to_json().unwrap();
        assert_eq!(Schedule::from_json(&json).unwrap(), sched);
    }
}
