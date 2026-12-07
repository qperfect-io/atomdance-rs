// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use glam::{Vec2, Vec3};

use crate::animation::Easing;
use crate::trajectory::EventCategory;
use crate::{
    AnyRef, Atom, AtomId, AtomRef, Color, GateId, SeqAtomId, SeqShapeId, SeqTrapId, Shape, ShapeRef, Trap,
    TrapId, TrapRef, ZoneId,
};

// Constant-jerk physics

/// Pre-computed parameters for a 1D constant-jerk move.
///
/// The motion is symmetric about the midpoint:
///
/// ```text
/// s(t) = -j₀/6 · t³ + v₀ · t + s₀      t ∈ [-T/2, T/2]
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ConstantJerkParams {
    /// Jerk magnitude `j₀`.
    pub j0: f32,
    /// Peak velocity `v₀`, reached at the midpoint.
    pub v0: f32,
    /// Displacement at the midpoint `s₀` (half the distance).
    pub s0: f32,
    /// Move time `T`.
    pub duration: f32,
}

impl ConstantJerkParams {
    /// Derive params from max velocity (peak velocity at midpoint).
    ///
    /// - `distance`: signed 1D displacement (can be negative).
    /// - `max_velocity`: unsigned peak speed (must be > 0).
    pub fn from_max_velocity(distance: f32, max_velocity: f32) -> Self {
        let abs_dist = distance.abs();
        if abs_dist < 1e-9 || max_velocity <= 1e-9 {
            return Self::zero();
        }
        let v0 = max_velocity;
        let duration = 1.5 * abs_dist / v0;
        let j0 = 8.0 * v0 / (duration * duration);
        let s0 = abs_dist / 2.0;
        Self { j0, v0, s0, duration }
    }

    /// Derive params from peak acceleration — the quantity that actually
    /// bounds atom transport (it sets the trap force the atom must follow).
    ///
    /// For this symmetric constant-jerk profile the peak acceleration occurs
    /// at the endpoints; `a_max = (8/3)·v0²/distance`, so a fixed `max_velocity`
    /// gives very different accelerations for short vs long moves. Prefer this
    /// when you know the apparatus's acceleration budget.
    ///
    /// - `distance`: signed 1D displacement (can be negative).
    /// - `max_acceleration`: unsigned peak acceleration (must be > 0).
    pub fn from_max_acceleration(distance: f32, max_acceleration: f32) -> Self {
        let abs_dist = distance.abs();
        if abs_dist < 1e-9 || max_acceleration <= 1e-9 {
            return Self::zero();
        }
        // a_max = (8/3)·v0²/d  ⇒  v0 = sqrt(3·a_max·d / 8)
        let v0 = (3.0 * max_acceleration * abs_dist / 8.0).sqrt();
        Self::from_max_velocity(distance, v0)
    }

    /// Derive params from peak jerk (the third derivative — increasingly the
    /// budgeted quantity for STA-style shuttling).
    ///
    /// - `distance`: signed 1D displacement (can be negative).
    /// - `max_jerk`: unsigned peak jerk (must be > 0).
    pub fn from_max_jerk(distance: f32, max_jerk: f32) -> Self {
        let abs_dist = distance.abs();
        if abs_dist < 1e-9 || max_jerk <= 1e-9 {
            return Self::zero();
        }
        // j0 = 8·v0³/(2.25·d²)  ⇒  v0 = (9·j0·d² / 32)^(1/3)
        let v0 = (9.0 * max_jerk * abs_dist * abs_dist / 32.0).cbrt();
        Self::from_max_velocity(distance, v0)
    }

    /// Derive params for a move of `distance` pinned to an exact `duration`.
    ///
    /// Inverts the duration relation `T = 1.5·d/v₀` so a schedule's stated
    /// duration is honoured exactly while the motion stays a physical S-curve.
    ///
    /// - `distance`: signed 1D displacement (can be negative).
    /// - `duration`: target move time (must be > 0).
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn from_duration(distance: f32, duration: f32) -> Self {
        let abs_dist = distance.abs();
        // `!(duration > 1e-9)` also rejects NaN (every comparison with NaN is
        // false), keeping a NaN out of the velocity division below.
        if !abs_dist.is_finite() || !(abs_dist >= 1e-9) || !(duration > 1e-9) {
            return Self::zero();
        }
        Self::from_max_velocity(distance, 1.5 * abs_dist / duration)
    }

    /// The empty move: zero distance and duration.
    pub fn zero() -> Self {
        Self { j0: 0.0, v0: 0.0, s0: 0.0, duration: 0.0 }
    }

    /// Evaluate the 1D position at normalised fraction `frac ∈ [0, 1]`.
    ///
    /// Returns a value in `[0, distance]` (unsigned displacement from start).
    pub fn eval_frac(&self, frac: f32) -> f32 {
        if self.duration <= 0.0 {
            return 0.0;
        }
        let frac = frac.clamp(0.0, 1.0);
        let t = (frac - 0.5) * self.duration; // centered time
        -self.j0 / 6.0 * t.powi(3) + self.v0 * t + self.s0
    }
}

// Motion profiles

/// A compiled motion profile that maps a normalised fraction `[0, 1]` to
/// a 1D displacement `[0, distance]`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MotionProfile {
    /// Constant jerk: a parabolic velocity profile peaking at the midpoint.
    ConstantJerk(ConstantJerkParams),
    /// Straight linear interpolation.
    Linear {
        /// Move time.
        duration: f32,
    },
    /// STA polynomial: `f(s) = Σ coeffs[i] * s^i`, scaled by distance.
    ///
    /// The polynomial must satisfy `f(0) = 0` and `f(1) = 1`.
    StaPolynomial {
        /// Polynomial coefficients, lowest power first.
        coeffs: Vec<f32>,
        /// Move time.
        duration: f32,
    },
}

impl MotionProfile {
    // The trajectory shape, without its fit to a distance and duration.
    pub(crate) fn curve(&self) -> crate::Curve {
        match self {
            MotionProfile::ConstantJerk(_) => crate::Curve::ConstantJerk,
            MotionProfile::Linear { .. } => crate::Curve::Linear,
            MotionProfile::StaPolynomial { coeffs, .. } => crate::Curve::StaPolynomial { coeffs: coeffs.clone() },
        }
    }

    /// Duration of the move in scene time-units.
    pub fn duration(&self) -> f32 {
        match self {
            MotionProfile::ConstantJerk(p) => p.duration,
            MotionProfile::Linear { duration } => *duration,
            MotionProfile::StaPolynomial { duration, .. } => *duration,
        }
    }

    /// Evaluate the 1D displacement at normalised fraction `frac ∈ [0, 1]`.
    ///
    /// Returns a value in `[0, distance]`.
    pub fn eval_frac(&self, frac: f32, distance: f32) -> f32 {
        let frac = frac.clamp(0.0, 1.0);
        match self {
            MotionProfile::ConstantJerk(p) => p.eval_frac(frac),
            MotionProfile::Linear { .. } => frac * distance,
            MotionProfile::StaPolynomial { coeffs, .. } => {
                // f(s) = Σ coeffs[i] * s^i
                let mut s_pow = 1.0f32;
                let mut val = 0.0f32;
                for &c in coeffs {
                    val += c * s_pow;
                    s_pow *= frac;
                }
                val * distance
            }
        }
    }
}

// Schedule model: a `Timeline` is a set of per-entity `Track`s; each `Track`
// holds independent `Channel`s (motion, colour, …); each channel is a list of
// disjoint, ordered `Segment`s — a single-valued function of time that supports
// binary search. A `wait` is simply a gap between segments.

/// Identifies the owner of a [`Track`] — a scene/sequence entity, the camera,
/// or the global events lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TrackId {
    /// An atom, scene-owned or sequence-spawned.
    Atom(AtomRef),
    /// A trap, scene-owned or sequence-spawned.
    Trap(TrapRef),
    /// A shape, scene-owned or sequence-spawned.
    Shape(ShapeRef),
    /// The orthographic camera (center/zoom/rotation channels).
    Camera,
    /// The global lane of instantaneous semantic markers.
    Events,
    /// A first-class AOD array (its on/off + tone-sweep lane).
    Aod(crate::AodId),
    /// A gate type's lane — one track per gate, carrying its fire events.
    Gate(GateId),
    /// A group's lane — its Motion channel holds the group's moves (members ride
    /// them via [`Carrier::Group`]); its Binding channel binds it to a parent
    /// group when nested.
    Group(crate::GroupId),
}

/// One independent stream within a [`Track`]. Each channel is single-valued in
/// time, so within a channel segments are disjoint and ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ChannelKind {
    /// Position over time (moves, sampled paths). Atoms and traps.
    Motion,
    /// Atom, trap or shape colour.
    Color,
    /// Atom or shape opacity.
    Opacity,
    /// Trap intensity.
    Intensity,
    /// Visibility flips.
    Visibility,
    /// Orthographic camera center (pan).
    CameraCenter,
    /// Orthographic camera zoom (world units per screen height).
    CameraZoom,
    /// Orthographic camera rotation (radians).
    CameraRotation,
    /// AOD on/off + tone-sweep lane (a single ordered stream of AOD ops).
    Aod,
    /// Binding events: pickup/drop instants marking that this entity rides a
    /// carrier (a trap, an AOD tone or a group). Playback derives the carried
    /// motion from these markers and the carrier's own track, and adds it to
    /// the entity's [`Motion`](ChannelKind::Motion).
    Binding,
    /// Carrier capture lane (a trap's or AOD's track): smart pickup/release
    /// commands ([`PickupHere`](SegmentKind::PickupHere) / [`Release`](SegmentKind::Release))
    /// resolved against live atom positions at playback, where they desugar into
    /// derived bindings on the grabbed atoms.
    Capture,
    /// Tweezer power: turn-on (teleport to a position + enable) / turn-off, the
    /// trap analogue of an AOD's on/off lane. A turn-on with `duration > 0`
    /// fades the trap in (intensity ramp); the teleport itself is realized on
    /// the [`Motion`](ChannelKind::Motion) channel.
    Power,
    /// Gate applications: each segment lights one or more groups of traps or
    /// atoms for its duration (see [`SegmentKind::GateFire`]).
    Gate,
    /// Measurement outcomes on an atom: [`Loss`](SegmentKind::Loss) and
    /// [`Herald`](SegmentKind::Herald). They drive overlays only; the fade and
    /// the release from the carrier live on the usual channels.
    Outcome,
}

/// One member of a gate instance: a trap, or an atom.
///
/// The gate's outline follows the member's live position. Name an atom when no
/// trap holds it, for example while an AOD carries it next to its partner. A
/// group may mix both kinds.
///
/// ```
/// use atomdance_scene::{Atom, Gate, GateTarget, Scene, Sequence, Trap, TrapKind};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
/// let a = scene.add_atom(Atom::new(Vec3::new(5.0, 0.0, 0.0)));
/// let cz = scene.add_gate(Gate::new("CZ"));
///
/// let mut seq = Sequence::new(10.0);
/// // Traps and atoms convert into `GateTarget`, so a group of one kind needs
/// // no conversion; a mixed group spells it out.
/// seq.gate(cz, vec![vec![t]], 1.0);
/// seq.gate(cz, vec![vec![GateTarget::Trap(t), GateTarget::Atom(a)]], 1.0);
/// scene.append(&seq).unwrap();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GateTarget {
    /// A trap; the outline follows the trap.
    Trap(TrapId),
    /// An atom; the outline follows the atom.
    Atom(AtomId),
}

impl From<TrapId> for GateTarget {
    fn from(id: TrapId) -> Self { GateTarget::Trap(id) }
}
impl From<AtomId> for GateTarget {
    fn from(id: AtomId) -> Self { GateTarget::Atom(id) }
}

pub(crate) fn gate_groups<T: Into<GateTarget>>(groups: Vec<Vec<T>>) -> Vec<Vec<GateTarget>> {
    groups.into_iter().map(|g| g.into_iter().map(Into::into).collect()).collect()
}

// JSON keeps a trap as a bare key, the shape gate groups had before they could
// name atoms, and writes an atom as `{"atom": key}`. Postcard writes the enum;
// documents older than v8 hold bare trap keys.
#[cfg(feature = "serde")]
mod gate_target_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::GateTarget;
    use crate::{AtomId, TrapId};

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Tagged {
        Trap(TrapId),
        Atom(AtomId),
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Json {
        Bare(TrapId),
        Tagged(Tagged),
    }

    impl From<Tagged> for GateTarget {
        fn from(t: Tagged) -> Self {
            match t {
                Tagged::Trap(id) => GateTarget::Trap(id),
                Tagged::Atom(id) => GateTarget::Atom(id),
            }
        }
    }

    impl Serialize for GateTarget {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            match (*self, s.is_human_readable()) {
                (GateTarget::Trap(id), true) => id.serialize(s),
                (GateTarget::Trap(id), false) => Tagged::Trap(id).serialize(s),
                (GateTarget::Atom(id), _) => Tagged::Atom(id).serialize(s),
            }
        }
    }

    impl<'de> Deserialize<'de> for GateTarget {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            if d.is_human_readable() {
                Ok(match Json::deserialize(d)? {
                    Json::Bare(id) => GateTarget::Trap(id),
                    Json::Tagged(t) => t.into(),
                })
            } else if crate::document::decoding::before(8) {
                TrapId::deserialize(d).map(GateTarget::Trap)
            } else {
                Tagged::deserialize(d).map(Into::into)
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use slotmap::SlotMap;

        use super::*;

        fn ids() -> (TrapId, AtomId) {
            (SlotMap::<TrapId, ()>::with_key().insert(()), SlotMap::<AtomId, ()>::with_key().insert(()))
        }

        #[test]
        fn json_keeps_traps_bare_and_tags_atoms() {
            let (t, a) = ids();
            let groups = vec![vec![GateTarget::Trap(t), GateTarget::Atom(a)]];
            let json = serde_json::to_value(&groups).unwrap();
            assert_eq!(json[0][0], serde_json::to_value(t).unwrap());
            assert_eq!(json[0][1], serde_json::json!({ "atom": serde_json::to_value(a).unwrap() }));
            let back: Vec<Vec<GateTarget>> = serde_json::from_value(json).unwrap();
            assert_eq!(back, groups);
        }

        #[test]
        fn postcard_reads_v7_trap_groups() {
            let (t, a) = ids();
            let old = postcard::to_stdvec(&vec![vec![t]]).unwrap();
            let decoding = crate::document::decoding::set(7, false);
            let back: Result<Vec<Vec<GateTarget>>, _> = postcard::from_bytes(&old);
            drop(decoding);
            assert_eq!(back.unwrap(), vec![vec![GateTarget::Trap(t)]]);

            let groups = vec![vec![GateTarget::Trap(t), GateTarget::Atom(a)]];
            let bytes = postcard::to_stdvec(&groups).unwrap();
            assert_eq!(postcard::from_bytes::<Vec<Vec<GateTarget>>>(&bytes).unwrap(), groups);
        }
    }
}

/// What an entity is bound to by a [`SegmentKind::Pickup`] — the carrier whose
/// moves it rides until the matching [`SegmentKind::Drop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Carrier {
    /// A trap (static or a dynamic tweezer): the bound atom rides its motion.
    Trap(crate::TrapId),
    /// An AOD tone crossing `(xi, yi)`.
    AodTone {
        /// The AOD array.
        aod: crate::AodId,
        /// Index of the x-tone.
        xi: usize,
        /// Index of the y-tone.
        yi: usize,
    },
    /// A group: the bound entity rides the group's move. Resolves recursively,
    /// so a member that is itself carried (a tweezer in the group, the group
    /// nested in another group) composes — see
    /// [`Group`](crate::Group).
    Group(crate::GroupId),
}

/// A binding conflict surfaced while resolving playback: at `time`, `atom` was
/// already held by `dropped` when `kept` grabbed it. An atom holds only one
/// binding, so the later grab wins and the earlier carrier is released at this
/// instant. Recomputed on every seek and exposed via
/// [`Scene::binding_conflicts`](crate::Scene::binding_conflicts) so an editor can
/// warn (e.g. on a tweezer→AOD hand-off).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BindingConflict {
    /// The atom grabbed twice.
    pub atom: crate::AtomId,
    /// Scene time of the second grab.
    pub time: f32,
    /// The carrier that held the atom and lost it.
    pub dropped: Carrier,
    /// The carrier that grabbed it and keeps it.
    pub kept: Carrier,
}

/// One timed item within a channel. `start`/`duration` are absolute
/// scene-time; `kind` carries the per-channel payload.
///
/// ```
/// use atomdance_scene::{ConstantJerkParams, MotionProfile, Segment, SegmentKind};
/// use glam::Vec3;
///
/// // A 3 µm move along x, starting at t = 1 and lasting 2 time-units.
/// let seg = Segment {
///     start: 1.0,
///     duration: 2.0,
///     kind: SegmentKind::Move {
///         delta: Vec3::new(3.0, 0.0, 0.0),
///         profile: MotionProfile::ConstantJerk(ConstantJerkParams::from_duration(3.0, 2.0)),
///     },
/// };
/// assert_eq!(seg.end(), 3.0);
/// assert_eq!(seg.progress(2.0), 0.5);
/// ```
///
/// `start` and `duration` are `f64` so that ordering, overlap and touching
/// boundaries stay exact on long programs, where an `f32` step reaches tens of
/// nanoseconds at one second (in µs). Values inside a segment are evaluated on
/// the time since its start, which is small, so they stay `f32`.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Segment {
    /// Absolute scene time the segment starts.
    #[cfg_attr(feature = "serde", serde(with = "segment_time"))]
    pub start: f64,
    /// Length of the segment; `0` for an instant op.
    #[cfg_attr(feature = "serde", serde(with = "segment_time"))]
    pub duration: f64,
    /// What the segment does.
    pub kind: SegmentKind,
}

// Segment times are f64 on the wire. Binary documents up to format v4 stored
// them as f32, which postcard cannot tell apart, so those reads go by the
// decoded format version.
#[cfg(feature = "serde")]
pub(crate) mod segment_time {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(t: &f64, s: S) -> Result<S::Ok, S::Error> {
        t.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        if crate::document::decoding::before(5) { f32::deserialize(d).map(f64::from) } else { f64::deserialize(d) }
    }
}

/// The payload of a [`Segment`]. The variant must match its channel
/// ([`ChannelKind`]): `Move`/`Sampled` on `Motion`, `Color` on `Color`, etc.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SegmentKind {
    /// Relative position move: displace by `delta` along a motion profile, from
    /// wherever the entity is when this segment starts (the accumulated frontier
    /// — see [`Track::motion_at`]). Distance is `|delta|`, so duration is
    /// intrinsic and the segment composes under timeline editing. This is the
    /// **only** animated move kind; absolute placement is done by `Teleport`.
    Move {
        /// Displacement over the whole move.
        delta: Vec3,
        /// How the displacement is spread over time.
        profile: MotionProfile,
    },
    /// Piecewise-linear playback of pre-shaped samples from a
    /// [`Trajectory`](crate::trajectory::Trajectory). `times` is monotonic
    /// non-decreasing with `times.len() == positions.len()`; the position is the
    /// linear interpolation between bracketing samples (clamped to the
    /// endpoints). Unlike [`Move`](Self::Move) there is no motion profile —
    /// simulator output is already physically shaped.
    Sampled {
        /// Sample times, in absolute scene time.
        times: Vec<f32>,
        /// Position at each sample time.
        positions: Vec<Vec3>,
    },
    /// Atom, trap or shape colour transition.
    Color {
        /// Colour at the segment start.
        from: Color,
        /// Colour at the segment end.
        to: Color,
        /// Easing applied to the progress.
        easing: Easing,
    },
    /// Atom/shape opacity transition.
    Opacity {
        /// Opacity at the segment start.
        from: f32,
        /// Opacity at the segment end.
        to: f32,
        /// Easing applied to the progress.
        easing: Easing,
    },
    /// Trap intensity transition.
    Intensity {
        /// Intensity at the segment start.
        from: f32,
        /// Intensity at the segment end.
        to: f32,
        /// Easing applied to the progress.
        easing: Easing,
    },
    /// Orthographic camera center transition.
    CameraCenter {
        /// Camera center at the segment start.
        from: Vec2,
        /// Camera center at the segment end.
        to: Vec2,
        /// Easing applied to the progress.
        easing: Easing,
    },
    /// Orthographic camera zoom transition.
    CameraZoom {
        /// Camera zoom at the segment start.
        from: f32,
        /// Camera zoom at the segment end.
        to: f32,
        /// Easing applied to the progress.
        easing: Easing,
    },
    /// Orthographic camera rotation transition.
    CameraRotation {
        /// Camera rotation at the segment start.
        from: f32,
        /// Camera rotation at the segment end.
        to: f32,
        /// Easing applied to the progress.
        easing: Easing,
    },
    /// Instantaneous visibility flip.
    Visibility {
        /// Visibility after the flip.
        visible: bool,
    },
    /// Instantaneous absolute placement (the "set position to `to`" anchor in a
    /// displacement-based motion channel). Duration is 0.
    Teleport {
        /// The new absolute position.
        to: Vec3,
    },
    /// Turn an AOD array on with these tone offsets (from its anchor). A
    /// nonzero duration fades the spots in.
    AodTurnOn {
        /// X-tone offsets from the AOD anchor.
        x_tones: Vec<f32>,
        /// Y-tone offsets from the AOD anchor.
        y_tones: Vec<f32>,
    },
    /// Displace each AOD x-tone by `deltas[i]` over the segment's duration,
    /// shaped by `profile` (used as a unit progress curve so all tones arrive
    /// together; this is also the curve a carried atom inherits).
    AodSweepX {
        /// Per-tone displacement, one entry per live x-tone.
        deltas: Vec<f32>,
        /// Unit progress curve of the sweep.
        profile: MotionProfile,
    },
    /// Displace each AOD y-tone by `deltas[i]` over the segment's duration.
    AodSweepY {
        /// Per-tone displacement, one entry per live y-tone.
        deltas: Vec<f32>,
        /// Unit progress curve of the sweep.
        profile: MotionProfile,
    },
    /// Combined sweep: displace x-tones by `dx[i]` and y-tones by `dy[i]` over the
    /// segment's duration (either list may be empty for an axis that doesn't
    /// move). Lets a single op move both axes at once on the AOD channel.
    AodSweep {
        /// Per-x-tone displacement; empty leaves the x axis still.
        dx: Vec<f32>,
        /// Per-y-tone displacement; empty leaves the y axis still.
        dy: Vec<f32>,
        /// Unit progress curve of the sweep.
        profile: MotionProfile,
    },
    /// Turn an AOD array off. A nonzero duration fades the spots out.
    AodTurnOff,
    /// Bind this entity to `carrier` at this instant: it rides the carrier's
    /// moves from here until the next [`Drop`](SegmentKind::Drop). Playback
    /// derives that carried motion from the carrier's track. Lives on the
    /// [`Binding`](ChannelKind::Binding) channel. Duration 0.
    Pickup {
        /// What the entity rides.
        carrier: Carrier,
    },
    /// Release the current binding (see [`Pickup`](SegmentKind::Pickup)). Duration 0.
    Drop,
    /// Smart pickup, on a *carrier's* [`Capture`](ChannelKind::Capture) channel:
    /// at this instant the carrier grabs whatever atom sits within `tol` of it —
    /// a tweezer grabs the atom at its position, an AOD grabs one atom per
    /// occupied tone. Resolved against live positions at playback (so editing
    /// upstream moves changes who is grabbed), desugaring into the same carry as
    /// an explicit [`Pickup`](SegmentKind::Pickup). Duration 0.
    PickupHere {
        /// Capture radius around the carrier.
        tol: f32,
    },
    /// Release every atom this carrier currently holds (the carrier-side analogue
    /// of [`Drop`](SegmentKind::Drop)). Lives on [`Capture`](ChannelKind::Capture). Duration 0.
    Release,
    /// Turn a tweezer on at `to`: it teleports there (via a paired
    /// [`Teleport`](SegmentKind::Teleport) on the Motion channel) and becomes
    /// active. `duration > 0` fades it in. Lives on [`Power`](ChannelKind::Power).
    TurnOn {
        /// Where the tweezer appears.
        to: Vec3,
    },
    /// Turn a tweezer off (`duration > 0` fades it out). On [`Power`](ChannelKind::Power).
    TurnOff,
    /// Fire a gate: light each group in `groups` (one simultaneous gate instance
    /// per inner list of [`GateTarget`]s, traps or atoms) for the segment's
    /// duration, optionally illuminating `zone`. Lives on the
    /// [`Gate`](ChannelKind::Gate) channel of the gate type's track
    /// ([`TrackId::Gate`]).
    GateFire {
        /// One inner list per simultaneous gate instance.
        groups: Vec<Vec<GateTarget>>,
        /// Zone to glow while the gate fires, if any.
        zone: Option<ZoneId>,
    },
    /// The atom is lost at `start`: from then on a ghost marks where it was.
    /// `duration` is the atom's fade-out. Lives on [`Outcome`](ChannelKind::Outcome).
    Loss,
    /// A heralding result on the atom: a ring flash over the segment's
    /// duration, in the theme's success or failure colour. Lives on
    /// [`Outcome`](ChannelKind::Outcome).
    Herald {
        /// Whether the herald reports success.
        success: bool,
    },
}

/// Carries everything needed to materialize a sequence-owned entity at
/// spawn time (initial position, style, kind, visibility).
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SpawnTemplate {
    /// Spawn an atom.
    Atom {
        /// Handle the sequence uses for the atom.
        seq_id: SeqAtomId,
        /// The atom as it appears at spawn.
        atom: Atom,
    },
    /// Spawn a trap.
    Trap {
        /// Handle the sequence uses for the trap.
        seq_id: SeqTrapId,
        /// The trap as it appears at spawn.
        trap: Trap,
    },
    /// Spawn a shape.
    Shape {
        /// Handle the sequence uses for the shape.
        seq_id: SeqShapeId,
        /// The shape as it appears at spawn.
        shape: Shape,
    },
}

impl SpawnTemplate {
    /// The symbolic ID this template will materialize into.
    pub fn any_ref(&self) -> AnyRef {
        match self {
            SpawnTemplate::Atom { seq_id, .. } => AnyRef::Atom(AtomRef::Seq(*seq_id)),
            SpawnTemplate::Trap { seq_id, .. } => AnyRef::Trap(TrapRef::Seq(*seq_id)),
            SpawnTemplate::Shape { seq_id, .. } => AnyRef::Shape(ShapeRef::Seq(*seq_id)),
        }
    }
}

/// A sequence-owned entity's materialization at `time`. The playback layer does
/// the actual `SlotMap::insert` and records the real key in the scene's
/// `live_seq_*` map.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SpawnSegment {
    /// The entity to create.
    pub template: SpawnTemplate,
    /// Scene time it appears.
    pub time: f32,
}

/// An instantaneous semantic marker on the global events lane. Writes nothing
/// to the scene; playback reports it through the event channel as its `time` is
/// crossed (see [`Scene::drain_timeline_events`](crate::Scene::drain_timeline_events)).
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EventSegment {
    /// Scene time of the event.
    pub time: f32,
    /// The event's label.
    pub label: String,
    /// The entity the event refers to, if any.
    pub target: Option<AnyRef>,
    /// What kind of event it is.
    pub category: EventCategory,
}

/// Information about a compiled step (for seeking / UI display). A step is the
/// span between two barriers of a [`Sequence`](crate::Sequence).
#[derive(Debug, Clone, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StepInfo {
    /// Position of the step in the timeline, from 0.
    pub index: usize,
    /// Scene time the step starts.
    pub start_time: f32,
    /// Length of the step.
    pub duration: f32,
}

/// An invariant-preserving edit was rejected.
#[derive(Debug, Clone, PartialEq)]
pub enum TimelineError {
    /// The inserted segment overlaps an existing one in the same channel
    /// (a channel is single-valued in time, so its segments must be disjoint).
    ChannelOverlap {
        /// Track the segment was inserted into.
        owner: TrackId,
        /// Channel the segment was inserted into.
        channel: ChannelKind,
        /// Start of the rejected segment.
        start: f64,
        /// End of the rejected segment.
        end: f64,
    },
}

impl std::fmt::Display for TimelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TimelineError::ChannelOverlap { owner, channel, start, end } => write!(
                f,
                "segment [{start}, {end}] overlaps an existing one in {channel:?} of {owner:?}"
            ),
        }
    }
}

impl std::error::Error for TimelineError {}

/// Sanitize a duration: NaN/∞/negative collapse to 0 (an instant). Keeps a bad
/// value from a wrapper or importer out of playback's segment math.
pub(crate) fn sane_dur(d: f64) -> f64 {
    if d.is_finite() && d > 0.0 { d } else { 0.0 }
}

/// Sanitize a start time: NaN/∞ collapse to 0.
pub(crate) fn sane_time(t: f64) -> f64 {
    if t.is_finite() { t } else { 0.0 }
}

impl Segment {
    /// The absolute time this segment ends (`start + duration`).
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    // A constant-jerk move by `delta` fit to `duration` (0 for a zero-length move).
    pub(crate) fn cj_move(start: f64, delta: Vec3, duration: f32) -> Segment {
        let profile = MotionProfile::ConstantJerk(ConstantJerkParams::from_duration(delta.length(), duration));
        Segment { start, duration: f64::from(profile.duration()), kind: SegmentKind::Move { delta, profile } }
    }

    // A camera-centre change from `from` to `to`. The centre is
    // displacement-native like an entity: a timed pan is a relative
    // constant-jerk `Move`, an instant set a `Teleport`.
    pub(crate) fn camera_center(start: f64, from: Vec2, to: Vec2, duration: f32) -> Segment {
        let kind = if duration <= 0.0 {
            SegmentKind::Teleport { to: to.extend(0.0) }
        } else {
            let delta = (to - from).extend(0.0);
            let profile = MotionProfile::ConstantJerk(ConstantJerkParams::from_duration(delta.length(), duration));
            SegmentKind::Move { delta, profile }
        };
        Segment { start, duration: f64::from(duration.max(0.0)), kind }
    }

    /// Linear progress `0..=1` through the segment at absolute time `t`
    /// (`1` for a zero-duration segment).
    pub fn progress(&self, t: f64) -> f32 {
        if self.duration <= 0.0 {
            return 1.0;
        }
        ((t - self.start) / self.duration).clamp(0.0, 1.0) as f32
    }

    /// Eased interpolation fraction at absolute time `t`.
    fn frac(&self, t: f64, easing: Easing) -> f32 {
        easing.apply(self.progress(t))
    }

    /// Absolute position at `t` for a self-contained `Sampled` segment. `Move`
    /// is *frontier-relative* and resolved by accumulation in
    /// [`Track::motion_at`], so it returns `None` here. `None` for non-motion
    /// kinds.
    pub fn eval_motion(&self, t: f64) -> Option<Vec3> {
        match &self.kind {
            SegmentKind::Sampled { times, positions } => match times.as_slice() {
                [] => None,
                [_only] => Some(positions[0]),
                _ => {
                    // Sample times are absolute f32; fine for evaluating a position.
                    let t = t as f32;
                    let last = times.len() - 1;
                    if t <= times[0] {
                        return Some(positions[0]);
                    }
                    if t >= times[last] {
                        return Some(positions[last]);
                    }
                    let hi = times.partition_point(|&ti| ti <= t).min(last);
                    let lo = hi - 1;
                    let span = times[hi] - times[lo];
                    let f = if span > 1e-9 { (t - times[lo]) / span } else { 0.0 };
                    Some(positions[lo].lerp(positions[hi], f))
                }
            },
            _ => None,
        }
    }

    /// Colour at `t` for a `Color` segment.
    pub fn eval_color(&self, t: f64) -> Option<Color> {
        match &self.kind {
            SegmentKind::Color { from, to, easing } => Some(from.lerp(*to, self.frac(t, *easing))),
            _ => None,
        }
    }

    /// Scalar value at `t` for `Opacity`/`Intensity`/`CameraZoom`/`CameraRotation`.
    pub fn eval_scalar(&self, t: f64) -> Option<f32> {
        let (from, to, easing) = match &self.kind {
            SegmentKind::Opacity { from, to, easing }
            | SegmentKind::Intensity { from, to, easing }
            | SegmentKind::CameraZoom { from, to, easing }
            | SegmentKind::CameraRotation { from, to, easing } => (*from, *to, *easing),
            _ => return None,
        };
        Some(from + (to - from) * self.frac(t, easing))
    }

    /// Camera center at `t` for a `CameraCenter` segment.
    pub fn eval_center(&self, t: f64) -> Option<Vec2> {
        match &self.kind {
            SegmentKind::CameraCenter { from, to, easing } => Some(from.lerp(*to, self.frac(t, *easing))),
            _ => None,
        }
    }

    /// The flag of a `Visibility` segment.
    pub fn visibility(&self) -> Option<bool> {
        match &self.kind {
            SegmentKind::Visibility { visible } => Some(*visible),
            _ => None,
        }
    }

    /// The teleport target of a [`TurnOn`](SegmentKind::TurnOn).
    pub fn turn_on_target(&self) -> Option<Vec3> {
        match &self.kind {
            SegmentKind::TurnOn { to } => Some(*to),
            _ => None,
        }
    }

    /// A `Power` segment evaluated at `t` as `(on, fade)`: whether the tweezer is
    /// on (drawn), and an optional `0..=1` brightness multiplier for a *timed*
    /// turn-on/off (`duration > 0`) — fade-in for a turn-on, fade-out for a
    /// turn-off. `None` fade means full brightness (an instant op, or settled
    /// past the fade). `None` overall for non-`Power` kinds.
    pub fn power_fade(&self, t: f64) -> Option<(bool, Option<f32>)> {
        let on = match self.kind {
            SegmentKind::TurnOn { .. } => true,
            SegmentKind::TurnOff => false,
            _ => return None,
        };
        if self.duration <= 1e-6 || t >= self.end() {
            return Some((on, None)); // instant op, or settled past the fade
        }
        let frac = self.progress(t);
        // On throughout the fade; turn-on ramps 0→1, turn-off ramps 1→0.
        let fade = if on { frac } else { 1.0 - frac };
        Some((true, Some(fade)))
    }
}

/// One entity's row: a set of independent channels plus lifetime bounds.
///
/// ```
/// use atomdance_scene::{ChannelKind, Segment, SegmentKind, Track, TrackId};
/// use glam::Vec3;
///
/// // A camera track with one instant re-centering at t = 1.
/// let mut track = Track::new(TrackId::Camera);
/// track.push(ChannelKind::CameraCenter, Segment {
///     start: 1.0,
///     duration: 0.0,
///     kind: SegmentKind::Teleport { to: Vec3::new(4.0, 2.0, 0.0) },
/// });
/// assert_eq!(track.channel(ChannelKind::CameraCenter).len(), 1);
/// assert!(track.channel(ChannelKind::Motion).is_empty());
/// assert_eq!(track.duration(), 1.0);
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Track {
    /// The entity, camera or lane this track drives.
    pub owner: TrackId,
    // Serialized as a sequence of (channel, segments) pairs: a `ChannelKind`
    // enum can't be a JSON map key.
    /// Segments per channel, each list sorted by start and disjoint.
    #[cfg_attr(feature = "serde", serde(with = "channels_serde"))]
    pub channels: HashMap<ChannelKind, Vec<Segment>>,
    /// Materialization (sequence-owned entities only).
    pub spawn: Option<SpawnSegment>,
    /// Removal time (sequence-owned entities only).
    pub despawn: Option<f32>,
}

// Serialize the per-channel map as an ordered `Vec<(ChannelKind, Vec<Segment>)>`
// so it round-trips through formats (like JSON) that require string map keys.
#[cfg(feature = "serde")]
mod channels_serde {
    use super::*;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(
        m: &HashMap<ChannelKind, Vec<Segment>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        m.iter().map(|(k, v)| (*k, v)).collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<HashMap<ChannelKind, Vec<Segment>>, D::Error> {
        Ok(Vec::<(ChannelKind, Vec<Segment>)>::deserialize(d)?.into_iter().collect())
    }
}

impl Track {
    /// An empty track for `owner`.
    pub fn new(owner: TrackId) -> Self {
        Self { owner, channels: HashMap::new(), spawn: None, despawn: None }
    }

    /// Segments of a channel, sorted by start (empty slice if absent).
    pub fn channel(&self, k: ChannelKind) -> &[Segment] {
        self.channels.get(&k).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The [`ChannelKind::Aod`] channel as on/off and sweep ops, in order: what
    /// [`aod_schedule`](crate::aod_schedule) folds and validates.
    pub fn aod_ops(&self) -> Vec<crate::AodOp> {
        self.channel(ChannelKind::Aod).iter().filter_map(crate::AodOp::from_segment).collect()
    }

    /// Absolute position of this track's [`ChannelKind::Motion`] channel at `t`,
    /// accumulating displacements from `base` (the entity's `t = 0` position).
    ///
    /// Walks the motion segments in order: `Move` adds its delta to the running
    /// value, `Teleport` jumps to an absolute, `Sampled` sets an absolute
    /// (self-contained). Gaps hold the last value. Returns `None` before the
    /// first segment (the entity stays at `base`).
    pub fn motion_at(&self, base: Vec3, t: f64) -> Option<Vec3> {
        self.accumulate_at(ChannelKind::Motion, base, t)
    }

    /// Accumulate `Move`/`Teleport`/`Sampled` displacements on `channel` from
    /// `base` at `t` (see [`motion_at`](Self::motion_at)). Used for the entity
    /// Motion channel and the displacement-native camera-center channel.
    pub fn accumulate_at(&self, channel: ChannelKind, base: Vec3, t: f64) -> Option<Vec3> {
        self.accumulate(channel, base, t, true)
    }

    /// Like [`accumulate_at`](Self::accumulate_at) but evaluates the *half-open*
    /// instant `t`: segments that **begin exactly at** `t` are excluded. Since a
    /// duration move contributes nothing at its own start, this differs from
    /// `accumulate_at` only for zero-duration events (a `Teleport`) landing on
    /// `t`. Carry uses it to read a carrier at a *release* boundary — the drop
    /// happens before any same-instant repositioning, so a teleport on the drop
    /// is not inherited (no arbitrary epsilon needed).
    pub fn accumulate_before(&self, channel: ChannelKind, base: Vec3, t: f64) -> Option<Vec3> {
        self.accumulate(channel, base, t, false)
    }

    fn accumulate(&self, channel: ChannelKind, base: Vec3, t: f64, incl_at_t: bool) -> Option<Vec3> {
        let segs = self.channel(channel);
        if segs.is_empty() || t < segs[0].start {
            return None;
        }
        let mut pos = base;
        for seg in segs {
            // `incl_at_t` decides whether an event *starting at* `t` has happened:
            // inclusive at a grab/live read, exclusive at a release boundary.
            if seg.start > t || (!incl_at_t && seg.start >= t) {
                break;
            }
            let frac = seg.progress(t);
            match &seg.kind {
                // Relative: displace from the running frontier. A completed
                // move applies its full delta (covers zero-duration jumps,
                // where the profile would otherwise evaluate to no motion).
                SegmentKind::Move { delta, profile } => {
                    if t >= seg.end() {
                        pos += *delta;
                    } else {
                        let dist = delta.length();
                        if dist >= 1e-9 {
                            pos += (*delta / dist) * profile.eval_frac(frac, dist);
                        }
                    }
                }
                SegmentKind::Teleport { to } => pos = *to,
                // Sampled is absolute and self-contained.
                _ => {
                    if let Some(p) = seg.eval_motion(t) {
                        pos = p;
                    }
                }
            }
            if t < seg.end() {
                break; // active segment — stop accumulating
            }
        }
        Some(pos)
    }

    /// The segment active at — or most recently ended before — `t` in channel
    /// `k`. Found by binary search; `None` before the channel's first segment.
    /// A `wait` (gap) yields the previous segment, so its end value persists.
    pub fn active_at(&self, k: ChannelKind, t: f64) -> Option<&Segment> {
        let segs = self.channels.get(&k)?;
        let idx = segs.partition_point(|s| s.start <= t);
        (idx > 0).then(|| &segs[idx - 1])
    }

    /// Append a segment to a channel, keeping it ordered by start. Callers that
    /// build a track by walking forward in time stay disjoint by construction;
    /// the validated [`Timeline::insert`] is for external editors.
    ///
    /// `start`/`duration` are sanitized (NaN/∞ → 0, negative duration → 0) so a
    /// bad value from a wrapper or importer can't poison playback's binary
    /// searches. Disjointness is a *caller* invariant here — a debug assertion
    /// catches violations in tests without paying the O(n) scan in release.
    pub fn push(&mut self, k: ChannelKind, mut seg: Segment) {
        seg.start = sane_time(seg.start);
        seg.duration = sane_dur(seg.duration);
        let segs = self.channels.entry(k).or_default();
        debug_assert!(
            !overlaps(segs, seg.start, seg.end(), None),
            "Track::push: overlapping segment on {k:?} — use Timeline::insert for unsorted edits"
        );
        segs.push(seg);
        segs.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    }

    /// Latest end across all channels (and the despawn bound).
    pub fn duration(&self) -> f64 {
        let mut end = self.despawn.map_or(0.0, f64::from);
        for segs in self.channels.values() {
            if let Some(s) = segs.last() {
                end = end.max(s.end());
            }
        }
        if let Some(sp) = &self.spawn {
            end = end.max(f64::from(sp.time));
        }
        end
    }
}

// Timeline

/// A compiled, seekable schedule: a map of per-entity [`Track`]s running in
/// parallel, plus a global events lane.
///
/// A [`Sequence`](crate::Sequence) compiles to one; you can also build one by
/// hand with [`insert`](Self::insert) and hand it to
/// [`Scene::append_timeline`](crate::Scene::append_timeline).
///
/// ```
/// use atomdance_scene::{
///     Atom, ChannelKind, MotionProfile, Scene, Segment, SegmentKind, Timeline, TrackId,
/// };
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let atom = scene.add_atom(Atom::new(Vec3::ZERO));
///
/// // Move the atom 4 µm along x over 2 time-units, linearly.
/// let mut timeline = Timeline::new();
/// timeline
///     .insert(TrackId::Atom(atom.into()), ChannelKind::Motion, Segment {
///         start: 0.0,
///         duration: 2.0,
///         kind: SegmentKind::Move {
///             delta: Vec3::new(4.0, 0.0, 0.0),
///             profile: MotionProfile::Linear { duration: 2.0 },
///         },
///     })
///     .unwrap();
/// assert_eq!(timeline.total_duration, 2.0);
///
/// // The displayed state is a function of the cursor.
/// scene.append_timeline(timeline);
/// scene.seek(1.0);
/// assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(2.0, 0.0, 0.0));
/// ```
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Timeline {
    // Serialized as a `Vec<Track>` (each `Track` carries its owner): a `TrackId`
    // enum can't be a JSON map key.
    /// One track per entity, camera or lane.
    #[cfg_attr(feature = "serde", serde(with = "tracks_serde"))]
    pub tracks: BTreeMap<TrackId, Track>,
    /// Markers on the global events lane.
    pub events: Vec<EventSegment>,
    /// The compiled steps, for stepping and display.
    pub steps: Vec<StepInfo>,
    /// End of the schedule, in scene time-units (see [`end`](Self::end) for
    /// the exact `f64` value).
    pub total_duration: f32,
}

// Serialize the track map as a `Vec<Track>`, rebuilding the map (keyed by each
// track's `owner`) on the way back in.
#[cfg(feature = "serde")]
mod tracks_serde {
    use super::*;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(m: &BTreeMap<TrackId, Track>, s: S) -> Result<S::Ok, S::Error> {
        m.values().collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<TrackId, Track>, D::Error> {
        Ok(Vec::<Track>::deserialize(d)?.into_iter().map(|t| (t.owner, t)).collect())
    }
}

impl Timeline {
    /// An empty timeline.
    pub fn new() -> Self {
        Self::default()
    }

    /// The track for `id`, if any.
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.get(&id)
    }

    /// The track for `id`, creating an empty one if absent.
    pub fn track_mut(&mut self, id: TrackId) -> &mut Track {
        self.tracks.entry(id).or_insert_with(|| Track::new(id))
    }

    /// The segment active at `t` in a given track/channel (binary search).
    pub fn active(&self, id: TrackId, k: ChannelKind, t: f64) -> Option<&Segment> {
        self.tracks.get(&id)?.active_at(k, t)
    }

    /// Every segment of a track that overlaps the half-open window `[from, to)`,
    /// across all channels.
    pub fn ops_in(&self, id: TrackId, from: f64, to: f64) -> Vec<&Segment> {
        let Some(track) = self.tracks.get(&id) else { return Vec::new() };
        track
            .channels
            .values()
            .flatten()
            .filter(|s| s.start < to && s.end() > from)
            .collect()
    }

    /// Latest end of a single track.
    pub fn duration_of(&self, id: TrackId) -> f64 {
        self.tracks.get(&id).map_or(0.0, Track::duration)
    }

    /// Append a segment, rejecting any within-channel overlap (the
    /// invariant-preserving entry point for external editors / importers).
    /// Touching endpoints are allowed; strict overlap is not.
    pub fn insert(&mut self, id: TrackId, k: ChannelKind, seg: Segment) -> Result<(), TimelineError> {
        if let Some(segs) = self.tracks.get(&id).and_then(|t| t.channels.get(&k)) {
            let (s, e) = (seg.start, seg.end());
            if overlaps(segs, s, e, None) {
                return Err(TimelineError::ChannelOverlap { owner: id, channel: k, start: s, end: e });
            }
        }
        let end = end_f32(seg.end());
        self.track_mut(id).push(k, seg);
        self.total_duration = self.total_duration.max(end);
        Ok(())
    }

    /// Append a marker to the global events lane.
    pub fn push_event(&mut self, ev: EventSegment) {
        self.total_duration = self.total_duration.max(ev.time);
        self.events.push(ev);
    }

    // Lifecycle: spawn/despawn on a hand-built timeline. Spawned entities are
    // sequence-owned; their local `SeqXxxId` is remapped into the scene's
    // namespace when the timeline is played (so ids only need to be unique
    // within this timeline). Channel inserts referencing the returned id (with
    // an `AtomRef::Seq` etc.) animate the spawned entity.

    /// Spawn an atom at `time` on a fresh sequence-owned track: it materializes
    /// at playback `time` and does not exist before it. `fade > 0` ramps opacity
    /// 0 → the template's opacity (defaulting to full). Returns the local
    /// [`SeqAtomId`] — pass it to [`despawn_atom`](Self::despawn_atom).
    pub fn spawn_atom(&mut self, template: Atom, time: f32, fade: Option<f32>) -> SeqAtomId {
        let fade = sane_duration(fade);
        let seq_id = SeqAtomId::from(next_seq_key(self.tracks.keys().filter_map(seq_atom_index)));
        let owner = TrackId::Atom(AtomRef::Seq(seq_id));
        let target_op = template.style.opacity.unwrap_or(1.0);
        self.track_mut(owner).spawn =
            Some(SpawnSegment { template: SpawnTemplate::Atom { seq_id, atom: template }, time });
        if let Some(d) = fade {
            self.track_mut(owner).push(ChannelKind::Opacity, fade_segment(ChannelKind::Opacity, time, d, 0.0, target_op));
        }
        self.recompute_duration();
        seq_id
    }

    /// Trap analogue of [`spawn_atom`](Self::spawn_atom): a **new** tweezer/trap
    /// enters the scene. To blink an *existing* tweezer's beam on/off (keeping
    /// its id and track), use the Power lane (`turn_trap_on_at`) instead.
    /// `fade > 0` ramps intensity in over that duration (a linear ramp).
    pub fn spawn_trap(&mut self, template: Trap, time: f32, fade: Option<f32>) -> SeqTrapId {
        let fade = sane_duration(fade);
        let seq_id = SeqTrapId::from(next_seq_key(self.tracks.keys().filter_map(seq_trap_index)));
        let owner = TrackId::Trap(TrapRef::Seq(seq_id));
        let target_i = template.intensity;
        self.track_mut(owner).spawn =
            Some(SpawnSegment { template: SpawnTemplate::Trap { seq_id, trap: template }, time });
        if let Some(d) = fade {
            self.track_mut(owner).push(ChannelKind::Intensity, fade_segment(ChannelKind::Intensity, time, d, 0.0, target_i));
        }
        self.recompute_duration();
        seq_id
    }

    /// Shape analogue of [`spawn_atom`](Self::spawn_atom).
    pub fn spawn_shape(&mut self, template: Shape, time: f32, fade: Option<f32>) -> SeqShapeId {
        let fade = sane_duration(fade);
        let seq_id = SeqShapeId::from(next_seq_key(self.tracks.keys().filter_map(seq_shape_index)));
        let owner = TrackId::Shape(ShapeRef::Seq(seq_id));
        let target_op = template.style.opacity;
        self.track_mut(owner).spawn =
            Some(SpawnSegment { template: SpawnTemplate::Shape { seq_id, shape: template }, time });
        if let Some(d) = fade {
            self.track_mut(owner).push(ChannelKind::Opacity, fade_segment(ChannelKind::Opacity, time, d, 0.0, target_op));
        }
        self.recompute_duration();
        seq_id
    }

    /// Make an atom go away at `time`, whatever its origin. A spawned atom
    /// ([`AtomRef::Seq`]) no longer exists past `time`; a scene-owned atom
    /// ([`AtomRef::Scene`]) is hidden instead, so it stays in the base frame and
    /// seeking before `time` shows it again. `fade > 0` ramps opacity out first
    /// (linear), then it goes. The cut is unconditional — a despawn landing
    /// mid-move renders as a vanish in flight (e.g. an atom lost during
    /// transport), which is intended.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene, Timeline};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let a = scene.add_atom(Atom::new(Vec3::ZERO));
    ///
    /// let mut tl = Timeline::new();
    /// let sa = tl.spawn_atom(Atom::new(Vec3::X), 0.0, None);
    /// tl.despawn_atom(sa, 2.0, None); // spawned: leaves the scene at 2.0
    /// tl.despawn_atom(a, 2.0, Some(0.5)); // scene-owned: fades, hidden at 2.5
    /// scene.append_timeline(tl);
    ///
    /// scene.seek(3.0);
    /// assert_eq!(scene.atom_count(), 1);
    /// assert!(!scene.atom(a).unwrap().visible);
    /// ```
    pub fn despawn_atom(&mut self, id: impl Into<AtomRef>, time: f32, fade: Option<f32>) {
        let owner = TrackId::Atom(id.into());
        let end = self.fade_then_despawn(owner, ChannelKind::Opacity, time, fade);
        self.end_presence(owner, end);
    }

    /// Trap analogue of [`despawn_atom`](Self::despawn_atom). Fades intensity.
    pub fn despawn_trap(&mut self, id: impl Into<TrapRef>, time: f32, fade: Option<f32>) {
        let owner = TrackId::Trap(id.into());
        let end = self.fade_then_despawn(owner, ChannelKind::Intensity, time, fade);
        self.end_presence(owner, end);
    }

    /// Shape analogue of [`despawn_atom`](Self::despawn_atom).
    pub fn despawn_shape(&mut self, id: impl Into<ShapeRef>, time: f32, fade: Option<f32>) {
        let owner = TrackId::Shape(id.into());
        let end = self.fade_then_despawn(owner, ChannelKind::Opacity, time, fade);
        self.end_presence(owner, end);
    }

    // A spawned entity gets a despawn cut; a scene-owned one lives in the base
    // frame, so it is hidden instead.
    fn end_presence(&mut self, owner: TrackId, time: f32) {
        if is_spawned(owner) {
            self.track_mut(owner).despawn = Some(time);
        } else {
            self.track_mut(owner).push(ChannelKind::Visibility, Segment {
                start: f64::from(time), duration: 0.0, kind: SegmentKind::Visibility { visible: false },
            });
        }
        self.recompute_duration();
    }

    // ponytail: fade from a fixed 1.0 → 0.0 (the common full → gone case);
    // tracking the live value to start the ramp exactly is not worth a per-tick
    // read here.
    fn fade_then_despawn(&mut self, owner: TrackId, channel: ChannelKind, time: f32, fade: Option<f32>) -> f32 {
        let Some(d) = sane_duration(fade) else { return time };
        self.track_mut(owner).push(channel, fade_segment(channel, time, d, 1.0, 0.0));
        time + d
    }

    /// The end of the schedule, exact at every segment end: where an appended
    /// timeline starts. [`total_duration`](Self::total_duration) is the `f32`
    /// value for display.
    pub fn end(&self) -> f64 {
        self.tracks.values().map(Track::duration).fold(f64::from(self.total_duration), f64::max)
    }

    /// Recompute `total_duration` from the current tracks and events.
    pub fn recompute_duration(&mut self) {
        let tracks = self.tracks.values().map(Track::duration);
        let events = self.events.iter().map(|ev| f64::from(ev.time));
        // A trailing `wait_all` dwell has no segment; only its step records it.
        let steps = self.steps.iter().map(|s| f64::from(s.start_time + s.duration));
        self.total_duration = end_f32(tracks.chain(events).chain(steps).fold(0.0, f64::max));
    }
}

// Narrow an exact `f64` end to the `f32` `total_duration`, rounding up: a cursor
// at the end must reach every segment, and `as f32` can land just short of it.
pub(crate) fn end_f32(end: f64) -> f32 {
    let e = end as f32;
    if f64::from(e) < end { e.next_up() } else { e }
}

// A fade or wait duration is only meaningful when finite and positive;
// anything else (0, negative, NaN) means "none" — and would otherwise poison a
// segment duration, a lane cursor or a `time + fade` despawn bound.
pub(crate) fn sane_duration(fade: Option<f32>) -> Option<f32> {
    fade.filter(|d| d.is_finite() && *d > 0.0)
}

// A linear spawn/despawn fade on `channel`: intensity for a trap, opacity
// otherwise.
pub(crate) fn fade_segment(channel: ChannelKind, start: f32, duration: f32, from: f32, to: f32) -> Segment {
    let kind = match channel {
        ChannelKind::Intensity => SegmentKind::Intensity { from, to, easing: Easing::Linear },
        _ => SegmentKind::Opacity { from, to, easing: Easing::Linear },
    };
    Segment { start: f64::from(start), duration: f64::from(duration), kind }
}

// Whether `owner` is a sequence-spawned entity's track: it leaves through a
// despawn cut, where a scene-owned entity is hidden instead.
pub(crate) fn is_spawned(owner: TrackId) -> bool {
    matches!(owner, TrackId::Atom(AtomRef::Seq(_)) | TrackId::Trap(TrapRef::Seq(_)) | TrackId::Shape(ShapeRef::Seq(_)))
}

// Would `[start, end)` overlap a segment in `segs` (other than index `skip`)?
// Touching endpoints are allowed; only strict overlap counts.
pub(crate) fn overlaps(segs: &[Segment], start: f64, end: f64, skip: Option<usize>) -> bool {
    segs.iter()
        .enumerate()
        .any(|(i, o)| Some(i) != skip && start < o.end() - 1e-6 && o.start < end - 1e-6)
}

// Mint a fresh sequence-owned key whose slot index is one past the largest in
// `existing`. Local to a timeline (remapped on play), so it only needs to be
// unique here; the constant version (1) keeps the encoding valid.
fn next_seq_key(existing: impl Iterator<Item = u64>) -> slotmap::KeyData {
    let next = existing.max().unwrap_or(0) + 1;
    slotmap::KeyData::from_ffi((1u64 << 32) | next)
}
fn seq_atom_index(t: &TrackId) -> Option<u64> {
    use slotmap::Key;
    match t {
        TrackId::Atom(AtomRef::Seq(id)) => Some(id.data().as_ffi() & 0xffff_ffff),
        _ => None,
    }
}
fn seq_trap_index(t: &TrackId) -> Option<u64> {
    use slotmap::Key;
    match t {
        TrackId::Trap(TrapRef::Seq(id)) => Some(id.data().as_ffi() & 0xffff_ffff),
        _ => None,
    }
}
fn seq_shape_index(t: &TrackId) -> Option<u64> {
    use slotmap::Key;
    match t {
        TrackId::Shape(ShapeRef::Seq(id)) => Some(id.data().as_ffi() & 0xffff_ffff),
        _ => None,
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_sanitizes_bad_start_and_duration() {
        // NaN/∞/negative must never reach a stored segment, or binary searches
        // and accumulation downstream go haywire.
        let mut tr = Track::new(TrackId::Atom(AtomRef::Scene(crate::AtomId::default())));
        tr.push(ChannelKind::Motion, Segment {
            start: f64::NAN,
            duration: -5.0,
            kind: SegmentKind::Teleport { to: Vec3::ZERO },
        });
        tr.push(ChannelKind::Motion, Segment {
            start: 1.0,
            duration: f64::INFINITY,
            kind: SegmentKind::Teleport { to: Vec3::ONE },
        });
        for seg in tr.channel(ChannelKind::Motion) {
            assert!(seg.start.is_finite() && seg.duration.is_finite() && seg.duration >= 0.0);
        }
    }

    #[test]
    fn from_duration_rejects_nan() {
        // NaN duration must not slip past the guard into a velocity division.
        let p = ConstantJerkParams::from_duration(10.0, f32::NAN);
        assert_eq!(p.duration, 0.0);
    }

    #[test]
    fn power_fade_ramps_then_settles() {
        // Timed turn-on: on throughout, brightness ramps 0→1, then settles.
        let on = Segment { start: 1.0, duration: 2.0, kind: SegmentKind::TurnOn { to: Vec3::ZERO } };
        assert_eq!(on.power_fade(1.0), Some((true, Some(0.0))));
        assert_eq!(on.power_fade(2.0), Some((true, Some(0.5))));
        assert_eq!(on.power_fade(3.0), Some((true, None)));
        // Timed turn-off: on while fading 1→0, then off.
        let off = Segment { start: 0.0, duration: 2.0, kind: SegmentKind::TurnOff };
        assert_eq!(off.power_fade(0.0), Some((true, Some(1.0))));
        assert_eq!(off.power_fade(2.0), Some((false, None)));
        // Instant turn-off (duration 0): no fade.
        let instant = Segment { start: 0.0, duration: 0.0, kind: SegmentKind::TurnOff };
        assert_eq!(instant.power_fade(0.0), Some((false, None)));
    }

    #[test]
    fn constant_jerk_endpoints() {
        let p = ConstantJerkParams::from_max_velocity(10.0, 5.0);
        assert!(p.duration > 0.0);
        let start = p.eval_frac(0.0);
        let mid = p.eval_frac(0.5);
        let end = p.eval_frac(1.0);
        assert!((start - 0.0).abs() < 0.01, "start = {start}");
        assert!((mid - 5.0).abs() < 0.01, "mid = {mid}");
        assert!((end - 10.0).abs() < 0.01, "end = {end}");
    }

    #[test]
    fn zero_distance() {
        let p = ConstantJerkParams::from_max_velocity(0.0, 5.0);
        assert_eq!(p.duration, 0.0);
        assert_eq!(p.eval_frac(0.5), 0.0);
    }

    #[test]
    fn duration_formula() {
        // T = 1.5 * d / v0 = 1.5 * 10 / 5 = 3.0
        let p = ConstantJerkParams::from_max_velocity(10.0, 5.0);
        assert!((p.duration - 3.0).abs() < 1e-5);
    }

    #[test]
    fn linear_profile_endpoints() {
        let p = MotionProfile::Linear { duration: 2.0 };
        let dist = 10.0;
        assert!((p.eval_frac(0.0, dist) - 0.0).abs() < 0.01);
        assert!((p.eval_frac(0.5, dist) - 5.0).abs() < 0.01);
        assert!((p.eval_frac(1.0, dist) - 10.0).abs() < 0.01);
    }

    #[test]
    fn sta_polynomial_min_jerk() {
        // Minimum-jerk: f(s) = 10s³ - 15s⁴ + 6s⁵
        let coeffs = vec![0.0, 0.0, 0.0, 10.0, -15.0, 6.0];
        let p = MotionProfile::StaPolynomial { coeffs, duration: 3.0 };
        let dist = 10.0;
        let start = p.eval_frac(0.0, dist);
        let end = p.eval_frac(1.0, dist);
        assert!((start - 0.0).abs() < 0.01, "start = {start}");
        // f(1) = 10 - 15 + 6 = 1, so end = 1 * 10 = 10
        assert!((end - 10.0).abs() < 0.01, "end = {end}");
    }

    #[test]
    fn sta_polynomial_smooth7() {
        // 7th-order: f(s) = 35s⁴ - 84s⁵ + 70s⁶ - 20s⁷
        let coeffs = vec![0.0, 0.0, 0.0, 0.0, 35.0, -84.0, 70.0, -20.0];
        let p = MotionProfile::StaPolynomial { coeffs, duration: 3.0 };
        let dist = 8.0;
        let start = p.eval_frac(0.0, dist);
        let end = p.eval_frac(1.0, dist);
        assert!((start - 0.0).abs() < 0.01, "start = {start}");
        // f(1) = 35 - 84 + 70 - 20 = 1, so end = 1 * 8 = 8
        assert!((end - 8.0).abs() < 0.01, "end = {end}");
    }

    // Acceleration is the physically meaningful quantity for atom transport
    // (it sets the trap force the atom must follow), so pin the profiles'
    // acceleration behaviour, not just their endpoints. We sample position vs
    // time and take central finite differences for velocity and acceleration.

    /// (velocity, acceleration) of a profile at time `t` via central differences.
    fn vel_accel(p: &MotionProfile, distance: f32, t: f32) -> (f32, f32) {
        let dur = p.duration();
        let h = dur / 500.0;
        let pos = |tt: f32| p.eval_frac((tt / dur).clamp(0.0, 1.0), distance);
        let v = (pos(t + h) - pos(t - h)) / (2.0 * h);
        let a = (pos(t + h) - 2.0 * pos(t) + pos(t - h)) / (h * h);
        (v, a)
    }

    /// Peak |acceleration| sampled across the interior of the move.
    fn peak_accel(p: &MotionProfile, distance: f32) -> f32 {
        let dur = p.duration();
        let mut peak = 0.0f32;
        for i in 1..100 {
            let t = dur * i as f32 / 100.0;
            let (_, a) = vel_accel(p, distance, t);
            assert!(a.is_finite(), "acceleration must stay finite, got {a} at t={t}");
            peak = peak.max(a.abs());
        }
        peak
    }

    #[test]
    fn constant_jerk_zero_velocity_at_endpoints() {
        // Velocity vanishes at both ends (clean tweezer pickup/handoff), even
        // though acceleration is maximal there.
        let p = MotionProfile::ConstantJerk(ConstantJerkParams::from_max_velocity(10.0, 5.0));
        let dur = p.duration();
        let (v_start, _) = vel_accel(&p, 10.0, dur * 0.01);
        let (v_end, _) = vel_accel(&p, 10.0, dur * 0.99);
        let (v_mid, a_mid) = vel_accel(&p, 10.0, dur * 0.5);
        assert!(v_start.abs() < 0.1 * v_mid.abs(), "v_start {v_start} not ≪ v_mid {v_mid}");
        assert!(v_end.abs() < 0.1 * v_mid.abs(), "v_end {v_end} not ≪ v_mid {v_mid}");
        assert!(a_mid.abs() < 0.05 * v_mid.abs(), "accel should vanish at midpoint, got {a_mid}");
    }

    #[test]
    fn constant_jerk_peak_accel_scales_inverse_distance() {
        // At fixed max velocity, peak acceleration ∝ 1/distance — so a short
        // hop is harsher than a long one. This is exactly why velocity alone
        // is a poor transport budget.
        let v = 5.0;
        let a_short = peak_accel(&MotionProfile::ConstantJerk(
            ConstantJerkParams::from_max_velocity(10.0, v)), 10.0);
        let a_long = peak_accel(&MotionProfile::ConstantJerk(
            ConstantJerkParams::from_max_velocity(20.0, v)), 20.0);
        let ratio = a_short / a_long;
        assert!((ratio - 2.0).abs() < 0.15, "peak-accel ratio should be ~2, got {ratio}");
    }

    #[test]
    fn smooth7_has_zero_acceleration_at_endpoints() {
        // The 7th-order STA profile zeroes acceleration (and jerk) at the ends,
        // giving the gentlest possible handoff.
        let coeffs = vec![0.0, 0.0, 0.0, 0.0, 35.0, -84.0, 70.0, -20.0];
        let p = MotionProfile::StaPolynomial { coeffs, duration: 3.0 };
        let dist = 8.0;
        let peak = peak_accel(&p, dist);
        let (_, a_start) = vel_accel(&p, dist, p.duration() * 0.02);
        let (_, a_end) = vel_accel(&p, dist, p.duration() * 0.98);
        assert!(a_start.abs() < 0.1 * peak, "a_start {a_start} not ≪ peak {peak}");
        assert!(a_end.abs() < 0.1 * peak, "a_end {a_end} not ≪ peak {peak}");
    }

    #[test]
    fn from_max_acceleration_hits_target_peak() {
        let (d, a) = (12.0, 4.0);
        let p = MotionProfile::ConstantJerk(ConstantJerkParams::from_max_acceleration(d, a));
        let peak = peak_accel(&p, d);
        assert!((peak - a).abs() < 0.1 * a, "peak accel {peak} != target {a}");
        assert!((p.eval_frac(1.0, d) - d).abs() < 0.01, "must still reach the distance");
    }

    #[test]
    fn acceleration_and_velocity_constructors_agree() {
        // from_max_velocity(d, v0) has peak accel (8/3)·v0²/d; building from
        // that acceleration recovers the same profile.
        let (d, v0) = (10.0, 5.0);
        let a = 8.0 / 3.0 * v0 * v0 / d;
        let pv = ConstantJerkParams::from_max_velocity(d, v0);
        let pa = ConstantJerkParams::from_max_acceleration(d, a);
        assert!((pv.duration - pa.duration).abs() < 1e-3, "{} vs {}", pv.duration, pa.duration);
    }

    #[test]
    fn from_max_jerk_reaches_distance() {
        let d = 8.0;
        let p = MotionProfile::ConstantJerk(ConstantJerkParams::from_max_jerk(d, 2.0));
        assert!(p.duration() > 0.0);
        assert!((p.eval_frac(1.0, d) - d).abs() < 0.01);
    }

    #[test]
    fn from_duration_honours_duration() {
        let p = ConstantJerkParams::from_duration(10.0, 4.0);
        assert!((p.duration - 4.0).abs() < 1e-5);
        assert!((p.eval_frac(1.0) - 10.0).abs() < 0.01);
    }

    fn scalar_seg(start: f64, duration: f64, to: f32) -> Segment {
        Segment {
            start,
            duration,
            kind: SegmentKind::Opacity { from: 0.0, to, easing: Easing::Linear },
        }
    }

    #[test]
    fn active_at_binary_searches_and_holds_in_gaps() {
        let mut tl = Timeline::new();
        let owner = TrackId::Camera; // any owner; channel choice is what matters
        tl.insert(owner, ChannelKind::Opacity, scalar_seg(0.0, 1.0, 0.5)).unwrap();
        tl.insert(owner, ChannelKind::Opacity, scalar_seg(3.0, 1.0, 0.9)).unwrap();

        // Before the first segment: nothing active.
        assert!(tl.active(owner, ChannelKind::Opacity, -0.1).is_none());
        // Inside the first.
        assert!((tl.active(owner, ChannelKind::Opacity, 0.5).unwrap().eval_scalar(0.5).unwrap() - 0.25).abs() < 1e-5);
        // In the gap (1.0..3.0): holds the first segment, which clamps to its end value.
        assert!((tl.active(owner, ChannelKind::Opacity, 2.0).unwrap().eval_scalar(2.0).unwrap() - 0.5).abs() < 1e-5);
        // Inside the second.
        assert!(tl.active(owner, ChannelKind::Opacity, 3.5).unwrap().eval_scalar(3.5).is_some());
    }

    #[test]
    fn motion_at_accumulates_displacements_teleports_and_holds() {
        use glam::Vec3;
        let lin = MotionProfile::Linear { duration: 1.0 };
        let mut tl = Timeline::new();
        let owner = TrackId::Camera;
        let disp = |start, delta| Segment {
            start,
            duration: 1.0,
            kind: SegmentKind::Move { delta, profile: lin.clone() },
        };
        tl.insert(owner, ChannelKind::Motion, disp(0.0, Vec3::new(2.0, 0.0, 0.0))).unwrap();
        tl.insert(
            owner,
            ChannelKind::Motion,
            Segment { start: 1.0, duration: 0.0, kind: SegmentKind::Teleport { to: Vec3::new(10.0, 0.0, 0.0) } },
        )
        .unwrap();
        tl.insert(owner, ChannelKind::Motion, disp(2.0, Vec3::new(0.0, 3.0, 0.0))).unwrap();

        let track = tl.track(owner).unwrap();
        let base = Vec3::new(1.0, 1.0, 0.0);
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-4;

        assert!(track.motion_at(base, -0.5).is_none()); // before first segment
        assert!(near(track.motion_at(base, 0.5).unwrap(), Vec3::new(2.0, 1.0, 0.0))); // mid displace
        assert!(near(track.motion_at(base, 1.0).unwrap(), Vec3::new(10.0, 0.0, 0.0))); // displace done, teleported
        assert!(near(track.motion_at(base, 1.5).unwrap(), Vec3::new(10.0, 0.0, 0.0))); // gap holds
        assert!(near(track.motion_at(base, 2.5).unwrap(), Vec3::new(10.0, 1.5, 0.0))); // 2nd displace from (10,0)
        assert!(near(track.motion_at(base, 9.0).unwrap(), Vec3::new(10.0, 3.0, 0.0))); // after all
    }

    #[test]
    fn insert_rejects_overlap() {
        let mut tl = Timeline::new();
        let owner = TrackId::Camera;
        tl.insert(owner, ChannelKind::Opacity, scalar_seg(0.0, 2.0, 1.0)).unwrap();
        // Touching at the endpoint is allowed.
        assert!(tl.insert(owner, ChannelKind::Opacity, scalar_seg(2.0, 1.0, 1.0)).is_ok());
        // Strict overlap is rejected.
        assert!(matches!(
            tl.insert(owner, ChannelKind::Opacity, scalar_seg(1.0, 1.0, 1.0)),
            Err(TimelineError::ChannelOverlap { .. })
        ));
    }

    #[test]
    fn insert_accepts_touching_segments_at_one_second() {
        // A producer with exact integer-nanosecond times writes µs, converting
        // start and duration separately. In f32 this pair overlapped by one step
        // (62.5 ns) and the second segment was refused.
        let (a_start_ns, a_dur_ns, b_dur_ns) = (999_000_040u64, 100_034u64, 50_000u64);
        let us = |ns: u64| ns as f64 / 1000.0;
        let mut tl = Timeline::new();
        let owner = TrackId::Camera;
        tl.insert(owner, ChannelKind::Opacity, scalar_seg(us(a_start_ns), us(a_dur_ns), 1.0)).unwrap();
        let b = scalar_seg(us(a_start_ns + a_dur_ns), us(b_dur_ns), 0.0);
        assert!(tl.insert(owner, ChannelKind::Opacity, b).is_ok());
    }
}
