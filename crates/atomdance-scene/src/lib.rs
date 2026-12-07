// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Scene model for neutral-atom quantum computing visualisation.
//!
//! `atomdance-scene` is pure Rust: no rendering, no I/O. It holds what a scene
//! contains and how it changes over time; other crates draw it.
//! AtomDance is a renderer, not a simulator: the scene draws what it is told
//! and does not check the physics.
//!
//! ```text
//! atomdance-scene      this crate: Scene, entities, Sequence, Timeline
//!    |      \
//!    |    atomdance-schedule   flat absolute Schedule -> Timeline
//! atomdance-render     wgpu drawing, RGBA and SVG export
//!    |         \
//! atomdance-app   atomdance-viewer   egui helper / standalone window
//!                    |
//!               atomdance-ffi   C ABI for Python, Julia and C++
//! ```
//!
//! This page is a guided tour. Each section links to the types that carry the
//! details.
//!
//! # The scene and its entities
//!
//! A [`Scene`] is a flat collection of entities, each stored in a slot map so
//! its id stays valid after other entities are removed:
//!
//! | Entity | Id | What it is |
//! |--------|----|------------|
//! | [`Trap`] | [`TrapId`] | An optical trap. [`TrapKind::Static`] is a fixed site; [`TrapKind::Dynamic`] is a movable tweezer. |
//! | [`Atom`] | [`AtomId`] | An atom. It has no link to a trap; a tweezer carries it only while a pickup binds them. |
//! | [`Shape`] | [`ShapeId`] | A drawn overlay ([`ShapeKind`]: rect, circle, polygon, line, text, arrow) on a [`Layer`]. |
//!
//! First-class objects sit beside the entities: [`Aod`] (a tone-defined spot
//! array), [`Zone`], [`Gate`], [`Group`], [`Axis`], [`ScaleBar`], [`Grid`],
//! [`Role`] and [`Waypoint`]. All but `Zone` implement the [`SceneObject`]
//! trait.
//!
//! One world unit is one micrometre by convention. Every mutation goes
//! through the `Scene` (`add_*`, `set_*`, `remove_*`, `animate_*`).
//!
//! ```
//! use atomdance_scene::{Atom, Scene, Shape, ShapeStyle, Trap, TrapKind};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//!
//! // A static trap with an atom sitting in it.
//! scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
//! let atom = scene.add_atom(Atom::new(Vec3::ZERO));
//!
//! // A dynamic trap is a tweezer: it can move and carry atoms.
//! let tweezer = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
//!
//! // An overlay rectangle around the work area.
//! scene.add_shape(Shape::rect(Vec3::new(-2.0, -2.0, 0.0), Vec3::new(12.0, 2.0, 0.0), ShapeStyle::default()));
//!
//! assert_eq!(scene.atom_count(), 1);
//! assert_eq!(scene.trap_count(), 2);
//! # let _ = (atom, tweezer);
//! ```
//!
//! # Styles and themes
//!
//! [`AtomStyle`] and [`TrapStyle`] fields are `Option`s. `None` takes the
//! value from the scene's [`Theme`] when the scene is drawn; `Some` is an
//! explicit override. [`Scene::set_theme`] keeps the overrides,
//! [`Scene::apply_theme`] clears them. [`Scene::resolve_atom_style`] and
//! [`Scene::resolve_trap_style`] give the concrete values. Colours are
//! [`Color`]s; [`Theme`] has presets such as [`Theme::dark`],
//! [`Theme::light`], the publication `tight_*` themes and the `ccd_*`
//! fluorescence-camera themes (see [`DrawMode`] and [`ccd`]).
//!
//! ```
//! use atomdance_scene::{Atom, AtomStyle, Color, Scene, Theme};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! scene.set_theme(Theme::light());
//!
//! // This atom keeps its red colour whatever the theme; its radius still
//! // comes from the theme.
//! let style = AtomStyle { color: Some(Color::RED), ..AtomStyle::default() };
//! let atom = scene.add_atom(Atom::new(Vec3::ZERO).with_style(style));
//! let resolved = scene.resolve_atom_style(scene.atom(atom).unwrap());
//! assert_eq!(resolved.color, Color::RED);
//! ```
//!
//! # Camera
//!
//! The [`Camera`] is orthographic by default ([`CameraMode::Orthographic`]:
//! center, zoom, rotation) or perspective ([`CameraMode::Perspective`]).
//! [`Scene::fit_to_content`] frames everything in the scene, and
//! [`Scene::set_camera`] or [`Scene::camera_mut`] set it directly.
//!
//! # Sequences compile to a timeline
//!
//! A [`Sequence`] is a declarative program of [`Instruction`]s: move a
//! tweezer, pick up and release atoms, drive an AOD, fire a gate, wait, place
//! a marker. [`Scene::append`] compiles it against the end of the current
//! schedule and appends the result, so successive calls chain.
//!
//! The compiled form is a [`Timeline`]: one [`Track`] per entity
//! ([`TrackId`]), each holding independent channels ([`ChannelKind`]) of
//! ordered, non-overlapping [`Segment`]s ([`SegmentKind`]). Motion is stored as
//! displacements (`Move { delta }`) or instant jumps (`Teleport { to }`).
//! Moves follow a physical motion [`Profile`] ([`Curve`] shape plus a
//! [`CjBudget`]); [`Easing`] is only for colour, opacity, intensity and camera
//! changes. Pickup and release markers bind an atom to a [`Carrier`]; while
//! bound, the carrier's displacement is added to the atom's own motion.
//!
//! Most `Sequence` move methods take a displacement; `move_*_to` and the
//! `move_*_path` waypoints are absolute, as are `Scene::move_atom_in` and
//! `Scene::move_trap_in`.
//!
//! ```
//! use atomdance_scene::{Atom, Scene, Sequence, Trap, TrapKind};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! let atom = scene.add_atom(Atom::new(Vec3::ZERO));
//! let tweezer = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
//!
//! // Moves default to a constant-jerk profile capped at 5 units per time-unit.
//! let mut seq = Sequence::new(5.0);
//! seq.pickup(tweezer, 0.1)                           // grab the atom within 0.1 of the tweezer
//!     .move_tweezer(tweezer, Vec3::new(10.0, 0.0, 0.0)) // carry it 10 units to the right
//!     .release(tweezer)
//!     .marker("moved");
//!
//! scene.append(&seq).unwrap();
//! assert!(scene.timeline_duration() > 0.0);
//! ```
//!
//! [`Scene::append_timeline`] appends a timeline built another way, for
//! example from a [`Trajectory`] exported by a simulator (see also
//! [`Scene::play_trajectory`]) or from an `atomdance-schedule` `Schedule`.
//!
//! # Playback: seek and advance
//!
//! What is displayed is a function of time: the authored base [`Frame`] with
//! the timeline applied up to the cursor. Playback never changes the base.
//!
//! - [`Scene::seek`] moves the cursor to any time and recomputes the frame. It
//!   is silent: no events fire.
//! - [`Scene::advance`] steps the cursor forward as a playback step. Markers
//!   crossed during the step are reported once by
//!   [`Scene::drain_timeline_events`] as [`FiredEvent`]s.
//! - [`Scene::cursor`] reads the current time.
//!
//! The scene has no play/pause state. A driver such as the viewer keeps a
//! [`Transport`] (speed, playing) and calls `advance` each frame.
//! [`Scene::commit`] bakes the end state into a new base and clears the
//! timeline; [`Scene::stop`] bakes the state at the cursor;
//! [`Scene::reset_playback`] drops the timeline and returns to the base.
//!
//! ```
//! use atomdance_scene::{Atom, Scene, Sequence};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! let atom = scene.add_atom(Atom::new(Vec3::ZERO));
//!
//! let mut seq = Sequence::new(5.0);
//! seq.move_atom(atom, Vec3::new(4.0, 0.0, 0.0)).marker("arrived");
//! scene.append(&seq).unwrap();
//! let end = scene.timeline_duration();
//!
//! // Seeking is a silent scrub: the atom is at its end position, no events.
//! scene.seek(end);
//! assert!((scene.atom(atom).unwrap().position.x - 4.0).abs() < 1e-4);
//! assert!(scene.drain_timeline_events().is_empty());
//!
//! // Advancing over the marker reports it once.
//! scene.seek(0.0);
//! scene.advance(end + 1.0);
//! let events = scene.drain_timeline_events();
//! assert_eq!(events[0].label, "arrived");
//! ```
//!
//! # Documents
//!
//! A [`Document`] is the saved form of a scene: its base frame, its timeline
//! and [`DocumentMetadata`]. It is versioned ([`DOCUMENT_FORMAT_VERSION`]) and
//! reads older versions. With the `serde` feature it converts to and from JSON
//! and postcard. A [`Frame`] alone is a still: one moment with no timeline.
//!
//! ```
//! # #[cfg(feature = "serde")] {
//! use atomdance_scene::{Atom, Document, Scene};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! scene.add_atom(Atom::new(Vec3::new(1.0, 2.0, 0.0)));
//!
//! let json = scene.to_document().to_json().unwrap();
//! let restored = Scene::from_document(Document::from_json(&json).unwrap());
//! assert_eq!(restored.atom_count(), 1);
//! # }
//! ```
//!
//! # More
//!
//! - [`Hud`], [`Gantt`] and [`PathPreview`]: on-screen clock, schedule lanes and
//!   dashed move paths.
//! - [`EntityRef`] / [`HitResult`]: picking. [`SelectableEntity`]: selection.
//! - [`aod_schedule`]: the AOD on/off and sweep state machine.
//! - [`ticks`]: axis tick and length-label helpers.
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg",
    html_favicon_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg"
)]

// `to_json`, `to_json_pretty`, `from_json`, `to_postcard` and `from_postcard`
// for a plain serde type. `Document` has its own (it checks the version).
macro_rules! json_postcard_codec {
    ($ty:ident, $noun:literal) => {
        #[cfg(feature = "serde")]
        impl $ty {
            #[doc = concat!("Serialise this ", $noun, " to a JSON string.")]
            pub fn to_json(&self) -> Result<String, serde_json::Error> {
                serde_json::to_string(self)
            }

            #[doc = concat!("Pretty-printed variant of [`", stringify!($ty), "::to_json`].")]
            pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
                serde_json::to_string_pretty(self)
            }

            #[doc = concat!("Deserialise a ", $noun, " from a JSON string produced by [`", stringify!($ty), "::to_json`].")]
            pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
                serde_json::from_str(s)
            }

            #[doc = concat!("Serialise this ", $noun, " to a compact binary buffer (postcard wire format, stable since")]
            /// postcard 1.0). Intended for Rust-to-Rust persistence; cross-language
            /// consumers should use JSON.
            pub fn to_postcard(&self) -> Result<Vec<u8>, postcard::Error> {
                postcard::to_stdvec(self)
            }

            #[doc = concat!("Deserialise a ", $noun, " from a buffer produced by [`", stringify!($ty), "::to_postcard`].")]
            pub fn from_postcard(bytes: &[u8]) -> Result<Self, postcard::Error> {
                postcard::from_bytes(bytes)
            }
        }
    };
}

mod color;
mod generated_enums;
mod marker;
mod entity;
mod camera;
/// Easing curves and [`Transition`]s for colour, opacity, intensity and camera changes.
pub mod animation;
mod scene;
/// Layout builders (trap grids and arrays, grid lines, axes, scale bars, random
/// filling), gate outline geometry, and the styles of gates, axes, scale bars and
/// waypoints.
pub mod helpers;
mod theme;
mod zone;
mod objects;
pub mod sequence;
pub mod ticks;
/// The compiled schedule: a [`Timeline`] of per-entity [`Track`]s, each a set of
/// channels holding ordered [`Segment`]s.
pub mod timeline;
pub mod trajectory;
mod compile;
mod playback;
pub mod aod_schedule;
mod frame;
mod document;
mod pick;
mod validate;
mod selection;
mod hud;
mod path_preview;
mod gantt;

pub use color::Color;
pub use marker::{Anchor, Border, DashPattern, EntityLabel, Layer, MarkerShape, Stroke};
pub use entity::{
    AnyRef, Atom, AtomId, AtomRef, AtomStyle, DEFAULT_FONT_WEIGHT, DEFAULT_TEXT_SCALE, ResolvedAtomStyle,
    ResolvedTrapStyle, SeqAtomId, SeqShapeId, SeqTrapId, Shape, ShapeId, ShapeKind, ShapeRef,
    ShapeStyle, Trap, TrapId, TrapKind, TrapRef, TrapStyle, AodId, AxisId, GateId, GridId, GroupId, RoleId, ScaleBarId, WaypointId, ZoneId,
};
pub use objects::{Aod, Axis, AxisKind, Gate, Group, GroupMember, Grid, Role, ScaleBar, SceneObject, Waypoint};
pub use camera::{Camera, CameraMode};
pub use animation::{Easing, Transition};
pub use scene::Scene;
/// How a scene is drawn: the schematic default or a simulated fluorescence camera image.
pub mod draw_mode;
pub mod ccd;
pub use draw_mode::{CcdBackground, CcdForeground, CcdParams, DrawMode, Psf, Sensor};
pub use theme::{Theme, ThemePreset};
pub use sequence::{CjBudget, CompiledMotion, Curve, Instruction, Profile, Sequence};
pub use timeline::{
    BindingConflict, Carrier, ChannelKind, ConstantJerkParams, EventSegment, GateTarget, MotionProfile, Segment, SegmentKind,
    SpawnSegment, SpawnTemplate, StepInfo, Timeline, TimelineError, Track, TrackId,
};
pub use compile::CompileError;
pub use trajectory::{
    DocEntityKind, DocEvent, DocUnits, EntityId, EventCategory, Trajectory, TrajectoryError,
    TrajectoryReport, TrajectoryTrack, TRAJECTORY_SCHEMA_VERSION,
};
pub use playback::{FiredEvent, Playhead, Transport};
pub use aod_schedule::{AodAxis, AodOp, AodScheduleError, AodState};
pub use zone::{
    column_label, convex_hull, expand_polygon, grid_outline, LabelSides, LabelStyle, Zone,
    ZoneRole, ZoneStyle,
};
pub use frame::Frame;
pub use hud::{Hud, HudClock, HudCorner, HudGantt, HudMinimap, HudProgress};
pub use path_preview::PathPreview;
pub use gantt::{Gantt, GanttError, GanttLane, GanttOp, GanttStyle};
pub use document::{Document, DocumentError, DocumentMetadata, DOCUMENT_FORMAT_VERSION};
pub use pick::{EntityRef, HitResult};
pub use selection::{SelectableEntity, SelectionStyle};
pub use helpers::{AxisStyle, GateAnimation, GateStyle, ScaleBarStyle, WaypointStyle};
