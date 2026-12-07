// Copyright (c) 2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! AtomDance draws neutral-atom quantum computing scenes: traps, atoms,
//! tweezers, AODs, zones and gates, and animates them along a schedule.
//! It is a renderer, not a simulator: it draws what it is told and does not
//! check the physics.
//!
//! This crate is the single entry point. It re-exports the scene model at the
//! top level and the other parts as modules, each behind a feature:
//!
//! | Feature | Module | What it adds |
//! |---------|--------|--------------|
//! | always on | crate root | [`Scene`], entities, [`Sequence`], [`Timeline`] (from `atomdance-scene`) |
//! | `render` (default) | [`render`] | offscreen rendering to RGBA, PNG and SVG |
//! | `viewer` (default) | [`viewer`] | a standalone interactive window |
//! | `app` | `app` | helpers for embedding a scene in an egui/eframe app |
//! | `schedule` | `schedule` | the flat, absolute schedule interchange format |
//! | `serde` | — | JSON and postcard save/load on the scene types |
//!
//! Turn off the defaults (`default-features = false`) to use only the scene
//! model, with no GPU dependencies.
//!
//! ```
//! use atomdance::glam::Vec3;
//! use atomdance::{Atom, Scene, Trap, TrapKind};
//!
//! let mut scene = Scene::new();
//!
//! // A static trap with an atom in it, one micrometre = one world unit.
//! scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
//! scene.add_atom(Atom::new(Vec3::ZERO));
//!
//! assert_eq!(scene.atom_count(), 1);
//!
//! // With the `render` feature, write the scene to a PNG:
//! // atomdance::render::render_png(&scene, std::path::Path::new("scene.png"), 800, 600)?;
//! ```

pub use atomdance_scene::*;
pub use glam;

#[cfg(feature = "app")]
pub use atomdance_app as app;
#[cfg(feature = "render")]
pub use atomdance_render as render;
#[cfg(feature = "schedule")]
pub use atomdance_schedule as schedule;
#[cfg(feature = "viewer")]
pub use atomdance_viewer as viewer;
