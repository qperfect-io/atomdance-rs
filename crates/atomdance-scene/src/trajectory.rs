// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Versioned, serializable trajectory documents — the playback surface for
//! external simulators.
//!
//! A [`Sequence`](crate::Sequence) is *authored*: it embeds slotmap keys and
//! Rust enums, compiles straight-line moves through motion profiles, and only
//! exists at build time. A simulator can't produce that. What a simulator does
//! produce is **position samples over time**, already physically shaped.
//!
//! A [`Trajectory`] captures exactly that — per-entity `(times, positions)`
//! tracks plus optional semantic [events](DocEvent) (markers, measurements) —
//! in a JSON/postcard-serializable form with a [`schema_version`](Trajectory::schema_version).
//! [`Scene::play_trajectory`](crate::Scene::play_trajectory) plays it back by
//! piecewise-linear interpolation, bypassing the sequence compiler entirely.
//!
//! ```
//! use atomdance_scene::*;
//! use atomdance_scene::trajectory::*;
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! let atom = scene.add_atom(Atom::new(Vec3::ZERO));
//!
//! // A simulator emits where the atom is at each sampled time.
//! let mut doc = Trajectory::new();
//! doc.tracks.push(TrajectoryTrack {
//!     target: EntityId::atom(scene.atom_key(atom)),
//!     times: vec![0.0, 1.0, 2.0],
//!     positions: vec![Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, 5.0, 0.0)],
//! });
//!
//! scene.play_trajectory(&doc).expect("playable");
//! scene.advance(1.0);
//! assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(5.0, 0.0, 0.0));
//! ```

use glam::Vec3;

/// The trajectory schema version this build writes and accepts.
///
/// [`Scene::play_trajectory`](crate::Scene::play_trajectory) rejects documents
/// whose [`schema_version`](Trajectory::schema_version) is newer than this.
pub const TRAJECTORY_SCHEMA_VERSION: u32 = 1;

/// Whether a trajectory target is an atom or a trap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DocEntityKind {
    /// An [`Atom`](crate::Atom).
    Atom,
    /// A [`Trap`](crate::Trap).
    Trap,
}

/// A stable reference to a scene entity inside a trajectory document.
///
/// Trajectories only ever target entities that **already exist** in the scene
/// (they never spawn), so the primary key is the FFI `u64` handle — the value
/// returned by [`Scene::atom_key`](crate::Scene::atom_key) /
/// [`Scene::trap_key`](crate::Scene::trap_key). Insertion order is deliberately
/// *not* used: a [`SlotMap`](slotmap::SlotMap) iterates by internal slot index,
/// so a positional scheme would silently mis-bind after any removal.
///
/// `name` is an optional human label. When `key` is `None`, playback falls back
/// to matching against the entity's label text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EntityId {
    /// Whether the target is an atom or a trap.
    pub kind: DocEntityKind,
    /// FFI key of the entity; takes precedence over `name`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub key: Option<u64>,
    /// Label text to match when `key` is `None`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub name: Option<String>,
}

impl EntityId {
    /// Reference an atom by its FFI key (see [`Scene::atom_key`](crate::Scene::atom_key)).
    pub fn atom(key: u64) -> Self {
        Self { kind: DocEntityKind::Atom, key: Some(key), name: None }
    }

    /// Reference a trap by its FFI key (see [`Scene::trap_key`](crate::Scene::trap_key)).
    pub fn trap(key: u64) -> Self {
        Self { kind: DocEntityKind::Trap, key: Some(key), name: None }
    }

    /// Reference an atom by label text (resolved at playback time).
    pub fn atom_named(name: impl Into<String>) -> Self {
        Self { kind: DocEntityKind::Atom, key: None, name: Some(name.into()) }
    }

    /// Reference a trap by label text (resolved at playback time).
    pub fn trap_named(name: impl Into<String>) -> Self {
        Self { kind: DocEntityKind::Trap, key: None, name: Some(name.into()) }
    }
}

/// Unit metadata carried by a trajectory document.
///
/// Units are presentation-only — the scene always works in dimensionless
/// `Vec3` coordinates. `length` and `time` are display labels (e.g. `"µm"`,
/// `"µs"`); `time_us` is the physical scale (microseconds per scene time-unit)
/// used to drive playback speed. See [`Scene::set_time_unit`](crate::Scene::set_time_unit).
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DocUnits {
    /// Length-unit label, e.g. `"µm"`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub length: Option<String>,
    /// Time-unit label, e.g. `"µs"`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub time: Option<String>,
    /// Microseconds per scene time-unit.
    #[cfg_attr(feature = "serde", serde(default))]
    pub time_us: Option<f32>,
}

/// A single entity's sampled path: `positions[i]` is where `target` is at
/// `times[i]`. `times` should be monotonic non-decreasing and the same length
/// as `positions`; [`Scene::play_trajectory`](crate::Scene::play_trajectory)
/// sorts and validates defensively.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TrajectoryTrack {
    /// The entity this path moves.
    pub target: EntityId,
    /// Sample times, in scene time-units.
    pub times: Vec<f32>,
    /// Position at each sample time.
    pub positions: Vec<Vec3>,
}

pub use crate::generated_enums::EventCategory;

/// An instantaneous semantic moment on the timeline — a marker, a measurement,
/// or a custom host event. Surfaced to the host via
/// [`Scene::drain_timeline_events`](crate::Scene::drain_timeline_events) as
/// playback crosses its `time`.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DocEvent {
    /// Scene time of the event.
    pub time: f32,
    /// The event's label.
    pub label: String,
    /// The entity the event refers to, if any.
    #[cfg_attr(feature = "serde", serde(default))]
    pub target: Option<EntityId>,
    /// What kind of event it is.
    #[cfg_attr(feature = "serde", serde(default))]
    pub category: EventCategory,
}

/// A versioned, serializable record of entity motion over time — what a
/// simulator exports and AtomDance plays back. See the [module docs](self).
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Trajectory {
    /// Schema version of the document (see [`TRAJECTORY_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Unit labels and time scale.
    #[cfg_attr(feature = "serde", serde(default))]
    pub units: DocUnits,
    /// Optional entity table — names/metadata for the targets referenced by
    /// tracks. Purely informational; binding is per-track via `target`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub entities: Vec<EntityId>,
    /// Per-entity sampled paths. Serialized under the key `"trajectories"`.
    #[cfg_attr(feature = "serde", serde(rename = "trajectories", default))]
    pub tracks: Vec<TrajectoryTrack>,
    /// Markers and custom events.
    #[cfg_attr(feature = "serde", serde(default))]
    pub events: Vec<DocEvent>,
    /// Measurement points. Played back identically to [`events`](Self::events);
    /// kept as a separate field so a simulator's measurement record survives
    /// the round-trip distinct from generic markers.
    #[cfg_attr(feature = "serde", serde(default))]
    pub measurements: Vec<DocEvent>,
}

impl Default for Trajectory {
    fn default() -> Self {
        Self {
            schema_version: TRAJECTORY_SCHEMA_VERSION,
            units: DocUnits::default(),
            entities: Vec::new(),
            tracks: Vec::new(),
            events: Vec::new(),
            measurements: Vec::new(),
        }
    }
}

impl Trajectory {
    /// An empty document stamped with the current [`TRAJECTORY_SCHEMA_VERSION`].
    pub fn new() -> Self {
        Self::default()
    }

    /// All events and measurements as a single iterator (both play back the
    /// same way).
    pub fn all_events(&self) -> impl Iterator<Item = &DocEvent> {
        self.events.iter().chain(self.measurements.iter())
    }
}

json_postcard_codec!(Trajectory, "trajectory");

/// Why [`Scene::play_trajectory`](crate::Scene::play_trajectory) rejected a
/// document outright. Per-track problems (an unresolved target, mismatched
/// sample lengths) are *not* errors — they are collected as warnings in the
/// [`TrajectoryReport`] so a partially-applicable document still plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrajectoryError {
    /// The document's `schema_version` is newer than this build understands.
    UnsupportedSchema(u32),
}

impl std::fmt::Display for TrajectoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrajectoryError::UnsupportedSchema(v) => write!(
                f,
                "unsupported trajectory schema version {v} (this build supports up to {TRAJECTORY_SCHEMA_VERSION})"
            ),
        }
    }
}

impl std::error::Error for TrajectoryError {}

/// Outcome of a successful [`Scene::play_trajectory`](crate::Scene::play_trajectory):
/// how many tracks bound to live entities, and human-readable warnings for any
/// that were skipped (unresolved target, empty or mismatched samples).
#[derive(Debug, Clone, Default)]
pub struct TrajectoryReport {
    /// Tracks that resolved to a live scene entity and were installed.
    pub resolved: usize,
    /// Tracks that were skipped; see [`warnings`](Self::warnings) for why.
    pub unresolved: usize,
    /// One message per skipped track, saying why it was skipped.
    pub warnings: Vec<String>,
}
