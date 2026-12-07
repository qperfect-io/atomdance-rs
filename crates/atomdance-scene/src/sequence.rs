// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Declarative authoring: [`Sequence`] and its motion [`Profile`]s.
//!
//! A [`Sequence`] is a list of [`Instruction`]s written against entity
//! cursors: each entity's instructions run back to back, and barriers and
//! waits line lanes up. [`Scene::append`](crate::Scene::append) compiles it
//! into the scene's [`Timeline`](crate::Timeline). Moves take their duration
//! from a [`Profile`] (a [`Curve`] shape plus a [`CjBudget`]) unless one is
//! pinned.
//!
//! ```
//! use atomdance_scene::{Atom, Scene, Sequence, Trap, TrapKind};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! let tweezer = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
//! let atom = scene.add_atom(Atom::new(Vec3::ZERO));
//!
//! // Moves default to a constant-jerk profile with peak velocity 2.
//! let mut seq = Sequence::new(2.0);
//! seq.bind(atom, tweezer)                          // the atom rides the tweezer
//!    .move_tweezer(tweezer, Vec3::new(6.0, 0.0, 0.0))
//!    .unbind(atom);
//! scene.append(&seq).unwrap();
//!
//! // Seek to the end: the atom was carried along.
//! scene.seek(scene.timeline_duration());
//! assert!((scene.atom(atom).unwrap().position.x - 6.0).abs() < 1e-3);
//! ```

use glam::{Vec2, Vec3};
use slotmap::SlotMap;

use crate::animation::Easing;
use crate::trajectory::EventCategory;
use crate::{
    AnyRef, AodId, Atom, AtomRef, Color, GateId, SeqAtomId, SeqShapeId, SeqTrapId, Shape, ShapeRef,
    Trap, TrapRef, ZoneId,
};

/// 5th-order minimum-jerk STA coefficients: `f(s) = 10s³ − 15s⁴ + 6s⁵`.
pub const STA_MIN_JERK: &[f32] = &[0.0, 0.0, 0.0, 10.0, -15.0, 6.0];

/// 7th-order smooth STA coefficients: `f(s) = 35s⁴ − 84s⁵ + 70s⁶ − 20s⁷`.
pub const STA_SMOOTH_7: &[f32] = &[0.0, 0.0, 0.0, 0.0, 35.0, -84.0, 70.0, -20.0];

/// A pure trajectory *shape* — the easing curve only, with no budget or timing.
///
/// Used where the duration comes from elsewhere and only the progress curve
/// matters, e.g. AOD tone sweeps (which carry their own duration field) and any
/// carried atom that must inherit the tone's curve to stay glued to it.
///
/// ```
/// use atomdance_scene::Curve;
/// // Minimum-jerk progress reaches the midpoint faster than linear.
/// let c = Curve::min_jerk();
/// assert!(c.to_unit_motion_profile().eval_frac(0.5, 1.0) > 0.49);
/// ```
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Curve {
    /// Classic constant-jerk (smooth trapezoidal velocity).
    ConstantJerk,
    /// Straight linear interpolation.
    Linear,
    /// STA polynomial: `f(s) = Σ coeffs[i] * s^i` where `f(0)=0`, `f(1)=1`.
    StaPolynomial {
        /// Polynomial coefficients, lowest power first.
        coeffs: Vec<f32>,
    },
}

impl Curve {
    /// 5th-order minimum-jerk STA curve.
    pub fn min_jerk() -> Self {
        Self::StaPolynomial { coeffs: STA_MIN_JERK.to_vec() }
    }

    /// 7th-order smooth STA curve.
    pub fn smooth_7() -> Self {
        Self::StaPolynomial { coeffs: STA_SMOOTH_7.to_vec() }
    }

    /// Ratio of peak to average velocity for this shape — `max f'(s)` over
    /// `s ∈ [0, 1]` of the unit progress curve `f`. A budgeted move covering
    /// `distance` at effective peak velocity `v` takes `k·distance/v`, since the
    /// average speed is the peak divided by this factor.
    ///
    /// `Linear` is flat (k = 1); constant-jerk peaks at 1.5×; richer STA curves
    /// (min-jerk ≈ 1.875, smooth-7 ≈ 2.1875) accelerate harder at the centre.
    pub fn k_factor(&self) -> f32 {
        match self {
            Curve::Linear => 1.0,
            Curve::ConstantJerk => 1.5,
            // f'(s) = Σ i·coeffs[i]·s^(i-1); the peak has no closed form for an
            // arbitrary polynomial, so scan a dense grid for the maximum |slope|.
            Curve::StaPolynomial { coeffs } => {
                let mut peak = 0.0f32;
                for i in 0..=256 {
                    let s = i as f32 / 256.0;
                    let mut slope = 0.0f32;
                    let mut s_pow = 1.0f32; // s^(j-1)
                    for (j, &c) in coeffs.iter().enumerate() {
                        if j >= 1 {
                            slope += j as f32 * c * s_pow;
                            s_pow *= s;
                        }
                    }
                    peak = peak.max(slope.abs());
                }
                peak
            }
        }
    }

    /// This curve as a **unit progress shape** — a [`MotionProfile`](crate::MotionProfile) over unit
    /// distance and unit duration. Used where only the easing curve matters (AOD
    /// tone sweeps), independent of any actual distance or timing.
    pub fn to_unit_motion_profile(&self) -> crate::MotionProfile {
        self.to_motion_profile(1.0, 1.0)
    }

    /// This curve as a concrete [`MotionProfile`](crate::MotionProfile) that
    /// covers `distance` in exactly `duration`. No budget is checked: the
    /// constant-jerk S-curve is fitted to the duration, the other shapes just
    /// take it.
    ///
    /// ```
    /// use atomdance_scene::{Curve, MotionProfile};
    ///
    /// // A linear 10 µm move pinned to 2 time units.
    /// let p = Curve::Linear.to_motion_profile(10.0, 2.0);
    /// assert_eq!(p, MotionProfile::Linear { duration: 2.0 });
    /// ```
    pub fn to_motion_profile(&self, distance: f32, duration: f32) -> crate::MotionProfile {
        use crate::{ConstantJerkParams, MotionProfile as M};
        match self {
            Curve::ConstantJerk => M::ConstantJerk(ConstantJerkParams::from_duration(distance, duration)),
            Curve::Linear => M::Linear { duration },
            Curve::StaPolynomial { coeffs } => M::StaPolynomial { coeffs: coeffs.clone(), duration },
        }
    }
}

/// What physically bounds a constant-jerk move (exactly one quantity).
///
/// Real atom transport is usually budgeted by acceleration (the trap force the
/// atom must follow) or jerk, not peak velocity — and at a fixed peak velocity,
/// a short hop accelerates far harder than a long one. Each budget converts to
/// the effective peak velocity for the move's distance via [`peak_velocity`].
///
/// [`peak_velocity`]: CjBudget::peak_velocity
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CjBudget {
    /// Peak speed (world units per time unit).
    Velocity(f32),
    /// Peak acceleration — the usual transport constraint.
    Acceleration(f32),
    /// Peak jerk.
    Jerk(f32),
}

impl CjBudget {
    /// Effective peak velocity for a constant-jerk move of `distance`.
    ///
    /// ```
    /// use atomdance_scene::CjBudget;
    /// // A velocity budget is its own peak velocity.
    /// assert_eq!(CjBudget::Velocity(3.0).peak_velocity(10.0), 3.0);
    /// ```
    pub fn peak_velocity(self, distance: f32) -> f32 {
        let d = distance.abs();
        match self {
            CjBudget::Velocity(v) => v,
            // Invert the constant-jerk relations a_peak = (8/3)·v²/d and
            // j0 = 8·v³/(2.25·d²) (see ConstantJerkParams).
            CjBudget::Acceleration(a) => (3.0 * a * d / 8.0).sqrt(),
            CjBudget::Jerk(j) => (9.0 * j * d * d / 32.0).cbrt(),
        }
    }
}

/// A self-contained trajectory generator: a shape, its physical budget, and an
/// optional pinned duration.
///
/// A move's duration is normally *derived* from the budget and the distance
/// (`k·distance/v`); supplying a pinned `duration` instead honours a schedule's
/// stated timing, but the move is rejected with
/// [`CompileError::InfeasiblePinnedDuration`](crate::CompileError::InfeasiblePinnedDuration)
/// if that duration would demand a velocity above the budget (a nonzero move in
/// zero time is likewise infeasible — use a teleport).
///
/// ```
/// use atomdance_scene::{Profile, CjBudget};
/// // Default constant-jerk move at peak velocity 5: covers 10 units in 1.5·10/5.
/// let p = Profile::constant_jerk_v(5.0);
/// let cm = p.trajectory(10.0).unwrap();
/// assert!((cm.duration - 3.0).abs() < 1e-4);
/// ```
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Profile {
    /// Linear interpolation at peak velocity `v_max`.
    Linear {
        /// Peak (and constant) velocity, world units per time unit.
        v_max: f32,
        /// Pinned duration; `None` derives it from `v_max` and the distance.
        duration: Option<f32>,
    },
    /// Constant-jerk S-curve bounded by `budget`.
    ConstantJerk {
        /// The physical limit the move respects.
        budget: CjBudget,
        /// Pinned duration; `None` derives it from the budget and the distance.
        duration: Option<f32>,
    },
    /// STA polynomial `f(s) = Σ coeffs[i]·s^i` at peak velocity `v_max`.
    StaPolynomial {
        /// Polynomial coefficients, lowest power first.
        coeffs: Vec<f32>,
        /// Peak velocity, world units per time unit.
        v_max: f32,
        /// Pinned duration; `None` derives it from `v_max` and the distance.
        duration: Option<f32>,
    },
}

/// A compiled trajectory: the concrete [`MotionProfile`](crate::MotionProfile) plus its duration.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledMotion {
    /// How long the move takes, in scene-time units.
    pub duration: f32,
    /// The concrete curve, fitted to the distance and `duration`.
    pub profile: crate::MotionProfile,
}

impl Profile {
    /// Minimum-jerk STA move at peak velocity `v_max`.
    pub fn min_jerk(v_max: f32) -> Self {
        Self::StaPolynomial { coeffs: STA_MIN_JERK.to_vec(), v_max, duration: None }
    }

    /// 7th-order smooth STA move at peak velocity `v_max`.
    pub fn smooth_7(v_max: f32) -> Self {
        Self::StaPolynomial { coeffs: STA_SMOOTH_7.to_vec(), v_max, duration: None }
    }

    /// Constant-jerk move bounded by peak velocity `v`.
    pub fn constant_jerk_v(v: f32) -> Self {
        Self::ConstantJerk { budget: CjBudget::Velocity(v), duration: None }
    }

    /// Pin this profile's duration to `d` (any variant), honouring a schedule's
    /// stated timing while keeping the physical curve.
    pub fn with_duration(self, d: f32) -> Self {
        match self {
            Profile::Linear { v_max, .. } => Profile::Linear { v_max, duration: Some(d) },
            Profile::ConstantJerk { budget, .. } => Profile::ConstantJerk { budget, duration: Some(d) },
            Profile::StaPolynomial { coeffs, v_max, .. } => {
                Profile::StaPolynomial { coeffs, v_max, duration: Some(d) }
            }
        }
    }

    /// The trajectory shape (no budget/timing) underlying this profile.
    fn curve(&self) -> Curve {
        match self {
            Profile::Linear { .. } => Curve::Linear,
            Profile::ConstantJerk { .. } => Curve::ConstantJerk,
            Profile::StaPolynomial { coeffs, .. } => Curve::StaPolynomial { coeffs: coeffs.clone() },
        }
    }

    /// The pinned duration, if any.
    fn pinned(&self) -> Option<f32> {
        match self {
            Profile::Linear { duration, .. } => *duration,
            Profile::ConstantJerk { duration, .. } => *duration,
            Profile::StaPolynomial { duration, .. } => *duration,
        }
    }

    /// Effective peak velocity for this profile covering `distance`.
    fn v_equiv(&self, distance: f32) -> f32 {
        match self {
            Profile::Linear { v_max, .. } => *v_max,
            Profile::ConstantJerk { budget, .. } => budget.peak_velocity(distance),
            Profile::StaPolynomial { v_max, .. } => *v_max,
        }
    }

    /// Compile this profile into a [`CompiledMotion`] covering `distance`.
    ///
    /// With no pinned duration the duration is derived from the budget
    /// (`k·distance/v`); a pinned duration is honoured if feasible, else
    /// [`CompileError::InfeasiblePinnedDuration`](crate::CompileError::InfeasiblePinnedDuration).
    ///
    /// ```
    /// use atomdance_scene::Profile;
    /// // A pinned duration that demands too high a velocity is rejected.
    /// assert!(Profile::constant_jerk_v(5.0).with_duration(0.1).trajectory(100.0).is_err());
    /// ```
    pub fn trajectory(&self, distance: f32) -> Result<CompiledMotion, crate::CompileError> {
        let d = distance.abs();
        let v_equiv = self.v_equiv(distance);
        let k = self.curve().k_factor();
        match self.pinned() {
            Some(dur) => {
                self.check_pinned_feasible(d, dur)?;
                Ok(self.compile_at(distance, dur))
            }
            None => {
                let dur = if d < 1e-9 || v_equiv <= 1e-9 { 0.0 } else { k * d / v_equiv };
                Ok(self.compile_at(distance, dur))
            }
        }
    }

    /// Build the concrete [`MotionProfile`] for `distance` over `dur`.
    fn compile_at(&self, distance: f32, dur: f32) -> CompiledMotion {
        CompiledMotion { duration: dur, profile: self.curve().to_motion_profile(distance, dur) }
    }

    /// Reject a pinned duration that cannot cover `d` within the budget. A
    /// nonzero move pinned to zero time is infeasible (use a teleport); a finite
    /// time that demands a velocity above the budget is too fast.
    fn check_pinned_feasible(&self, d: f32, dur: f32) -> Result<(), crate::CompileError> {
        if d < 1e-9 {
            return Ok(());
        }
        if dur <= 1e-9 {
            return Err(crate::CompileError::InfeasiblePinnedDuration {
                distance: d,
                pinned: dur,
                max_allowed_velocity: self.v_equiv(d),
            });
        }
        let k = self.curve().k_factor();
        let v_impl = k * d / dur;
        let v_max = self.v_equiv(d);
        // Small relative tolerance: a duration sitting exactly on the budget edge
        // should pass despite float rounding.
        if v_impl > v_max * (1.0 + 1e-3) {
            Err(crate::CompileError::InfeasiblePinnedDuration {
                distance: d,
                pinned: dur,
                max_allowed_velocity: v_max,
            })
        } else {
            Ok(())
        }
    }
}

/// What an explicit [`bind`](Sequence::bind) attaches an atom to: a trap/tweezer
/// or a specific AOD tone crossing.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BindTarget {
    /// A trap or tweezer.
    Trap(TrapRef),
    /// The spot where x-tone `xi` crosses y-tone `yi` (0-based) of `aod`.
    AodTone {
        /// The AOD.
        aod: AodId,
        /// Index of the x-tone.
        xi: usize,
        /// Index of the y-tone.
        yi: usize,
    },
}

/// A carrier that can run a smart [`pickup`](Sequence::pickup): a tweezer (grabs
/// the atom at its position) or a whole AOD (grabs one atom per occupied tone).
#[derive(Debug, Clone, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CaptureTarget {
    /// A tweezer: grabs the atom at its position.
    Trap(TrapRef),
    /// A whole AOD: grabs one atom per occupied tone crossing.
    Aod(AodId),
}

/// A single instruction in the sequence.
///
/// **Binding** instructions (`Bind`, `Unbind`, `MoveTweezer`) are the primary
/// interface: you program the tweezer, the bound atom rides along.
///
/// **Instant / teleport** instructions (`PlaceAtom`, `TeleportTweezer`)
/// set positions with zero duration — no physics, just appear there.
///
/// **Direct** instructions (`MoveAtom`, `MoveTrap`) are available for
/// advanced / non-AOD use cases.
///
/// **Lifecycle** instructions: `SpawnAtom`/`SpawnTrap`/`SpawnShape`
/// materialize sequence-owned entities during playback; `Despawn*` ends any
/// entity's presence (a spawned one is destroyed, a scene-owned one hidden).
/// `Show*`/`Hide*` toggle visibility without touching the SlotMap.
///
/// Entity IDs use polymorphic refs ([`AtomRef`], [`TrapRef`], [`ShapeRef`])
/// so the same instruction accepts either scene-owned (`AtomId` via
/// `impl Into<AtomRef>`) or sequence-spawned ([`SeqAtomId`]) entities.
///
/// Per-entity chaining: consecutive instructions on the same entity chain
/// automatically (the second starts when the first finishes).
///
/// `Barrier` synchronises all entities to the global maximum time.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Instruction {
    // Binding (explicit) + capture (smart) — see [`Sequence::bind`]/[`pickup`](Sequence::pickup).

    /// Explicit bind: `atom` rides `target` from here, keeping its current offset
    /// (no snap), until [`Unbind`](Self::Unbind). Names the atom directly — no
    /// scan; the carrier's later displacements are inherited at playback.
    Bind {
        /// The atom.
        atom: AtomRef,
        /// The trap or AOD tone to ride.
        target: BindTarget,
    },

    /// Release `atom`'s current binding.
    Unbind {
        /// The atom to release.
        atom: AtomRef,
    },

    /// Smart pickup handed to a carrier: at playback it grabs whatever atom sits
    /// within `tol` of it — a tweezer grabs the atom at its position, an AOD
    /// grabs one atom per occupied tone. Resolved against live positions, so
    /// editing upstream moves changes who is grabbed.
    CapturePickup {
        /// The tweezer or AOD doing the capture.
        carrier: CaptureTarget,
        /// Capture radius, world units.
        tol: f32,
    },

    /// Release every atom the carrier currently holds.
    CaptureRelease {
        /// The tweezer or AOD releasing its atoms.
        carrier: CaptureTarget,
    },

    /// Move a dynamic tweezer **by** `delta` (and any held atom rides along by
    /// the same displacement).
    MoveTweezer {
        /// The tweezer.
        tweezer: TrapRef,
        /// Displacement, world units.
        delta: Vec3,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },

    // Instant / teleport (absolute placement — the only "go to X" primitive)

    /// Set an atom's position instantly (zero duration, no animation).
    PlaceAtom {
        /// The entity.
        id: AtomRef,
        /// Destination, world units.
        at: Vec3,
    },

    /// Set a tweezer's position instantly (zero duration, no animation).
    /// If the tweezer is holding an atom, the atom teleports too.
    TeleportTweezer {
        /// The tweezer.
        tweezer: TrapRef,
        /// Destination, world units.
        at: Vec3,
    },

    // Direct entity control — relative moves (displace **by** `delta`). The
    // absolute `Move*To` variants (at the end of the enum, to keep postcard
    // variant indices stable) lower to these at compile time.

    /// Move an atom **by** `delta`.
    MoveAtom {
        /// The entity.
        id: AtomRef,
        /// Displacement, world units.
        delta: Vec3,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },
    /// Move a trap **by** `delta`. Compiles exactly like [`Instruction::MoveTweezer`]:
    /// an atom bound to the trap rides along.
    MoveTrap {
        /// The entity.
        id: TrapRef,
        /// Displacement, world units.
        delta: Vec3,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },

    // Multi-waypoint paths
    //
    // A path move sweeps the entity along the straight polyline through
    // `waypoints` (absolute positions; the last is the destination) with a
    // single speed profile over the total arc length, so the entity rests only
    // at the endpoints — never at an interior waypoint. The `profile`
    // bounds the move exactly as for the single-segment `Move*` instructions.

    /// Move a tweezer (and any held atom) along `waypoints`.
    MoveTweezerPath {
        /// The tweezer.
        tweezer: TrapRef,
        /// Absolute positions to pass through; the last is the destination.
        waypoints: Vec<Vec3>,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },
    /// Move an atom along `waypoints`.
    MoveAtomPath {
        /// The entity.
        id: AtomRef,
        /// Absolute positions to pass through; the last is the destination.
        waypoints: Vec<Vec3>,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },
    /// Move a trap (and any bound atom) along `waypoints`.
    MoveTrapPath {
        /// The entity.
        id: TrapRef,
        /// Absolute positions to pass through; the last is the destination.
        waypoints: Vec<Vec3>,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },

    // Property changes

    /// Ramp an atom's colour.
    SetColor {
        /// The entity.
        id: AtomRef,
        /// Target colour.
        to: Color,
        /// Ramp duration; `None` applies it instantly.
        duration: Option<f32>,
    },
    /// Ramp an atom's opacity.
    SetOpacity {
        /// The entity.
        id: AtomRef,
        /// Target opacity in `[0, 1]`.
        to: f32,
        /// Ramp duration; `None` applies it instantly.
        duration: Option<f32>,
    },
    /// Ramp a trap's intensity.
    SetIntensity {
        /// The entity.
        id: TrapRef,
        /// Target intensity.
        to: f32,
        /// Ramp duration; `None` applies it instantly.
        duration: Option<f32>,
    },

    // Camera (orthographic)

    /// Pan the camera center. Duration `None` means instant. A timed pan
    /// follows a constant-jerk motion profile, like an entity move.
    SetCameraCenter {
        /// New center, world units.
        to: Vec2,
        /// Pan duration; `None` is instant.
        duration: Option<f32>,
        /// Currently ignored: the pan always uses a constant-jerk profile.
        easing: Option<Easing>,
    },
    /// Change the camera zoom level (world units visible per screen height).
    /// Larger values zoom out. Easing defaults to `CubicInOut`.
    SetCameraZoom {
        /// New zoom (world units visible per screen height).
        to: f32,
        /// Ramp duration; `None` applies it instantly.
        duration: Option<f32>,
        /// Easing curve; `None` uses `CubicInOut`.
        easing: Option<Easing>,
    },
    /// Rotate the camera around the view axis (radians).
    /// Easing defaults to `CubicInOut`.
    SetCameraRotation {
        /// New rotation, radians.
        to: f32,
        /// Ramp duration; `None` applies it instantly.
        duration: Option<f32>,
        /// Easing curve; `None` uses `CubicInOut`.
        easing: Option<Easing>,
    },

    // Lifecycle: spawn

    /// Materialize a sequence-owned atom into the scene at the current
    /// entity cursor time. `fade` > 0 runs a paired opacity 0 → target over
    /// that duration. The `template` contains the full `Atom` to insert
    /// (position, style, visibility) — cloned into the scene's SlotMap.
    SpawnAtom {
        /// The handle returned by the `spawn_*` call.
        seq_id: SeqAtomId,
        /// The entity to insert (position, style, visibility).
        template: Atom,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// Materialize a sequence-owned trap.
    SpawnTrap {
        /// The handle returned by the `spawn_*` call.
        seq_id: SeqTrapId,
        /// The entity to insert (position, style, visibility).
        template: Trap,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// Materialize a sequence-owned shape.
    SpawnShape {
        /// The handle returned by the `spawn_*` call.
        seq_id: SeqShapeId,
        /// The entity to insert (position, style, visibility).
        template: Shape,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },

    // Lifecycle: despawn

    /// End an atom's presence from the current cursor on. A sequence-spawned
    /// atom is removed from the scene; a scene-owned atom (`AtomRef::Scene`)
    /// is hidden instead, so it stays in the base frame and seeking earlier
    /// shows it again.
    DespawnAtom {
        /// The entity.
        target: AtomRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// End a trap's presence; see [`DespawnAtom`](Self::DespawnAtom).
    DespawnTrap {
        /// The entity.
        target: TrapRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// End a shape's presence; see [`DespawnAtom`](Self::DespawnAtom).
    DespawnShape {
        /// The entity.
        target: ShapeRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },

    // Visibility toggle (works on any entity)

    /// Set an entity's `visible` flag to `true`.  Optional `fade` runs a
    /// paired opacity (or intensity, for traps) ramp 0 → current.
    ShowAtom {
        /// The entity.
        target: AtomRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// Show a trap; see [`ShowAtom`](Self::ShowAtom).
    ShowTrap {
        /// The entity.
        target: TrapRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// Show a shape; see [`ShowAtom`](Self::ShowAtom).
    ShowShape {
        /// The entity.
        target: ShapeRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// Set an entity's `visible` flag to `false`. Optional `fade` runs a
    /// ramp current → 0 for a smooth disappearance; the flag flips at the
    /// end of the fade so the entity stays rendered while it dims.
    HideAtom {
        /// The entity.
        target: AtomRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// Hide a trap; see [`HideAtom`](Self::HideAtom).
    HideTrap {
        /// The entity.
        target: TrapRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },
    /// Hide a shape; see [`HideAtom`](Self::HideAtom).
    HideShape {
        /// The entity.
        target: ShapeRef,
        /// Fade duration; `None` or `0` is instant.
        fade: Option<f32>,
    },

    // Synchronisation

    /// Sync every entity's cursor to the latest one.
    Barrier,

    /// Selective barrier: every entity in `waiters` resumes at the latest cursor
    /// among `waiters ∪ signalers`. The signalers are only *awaited* — their own
    /// cursors are untouched, so they flow on unblocked. With `signalers` empty
    /// the waiters simply sync to each other.
    PartialBarrier {
        /// Entities that wait.
        waiters: Vec<AnyRef>,
        /// Entities that are waited for but keep running.
        signalers: Vec<AnyRef>,
    },

    /// Idle/dwell. `target = Some(entity)` advances only that entity's cursor by
    /// `duration` (a gap in its timeline). `target = None` is a timed barrier:
    /// sync every cursor to the global frontier, then dwell `duration`. Renders
    /// idle and is what lets one entity start partway through another's move.
    Wait {
        /// The entity to idle; `None` dwells every lane after a barrier.
        target: Option<AnyRef>,
        /// Dwell time, scene-time units.
        duration: f32,
    },

    // Semantic marker

    /// An instantaneous, non-mutating marker placed at the current cursor time.
    /// Compiles to an [`EventSegment`](crate::timeline::EventSegment) on the
    /// timeline's events lane that playback reports through
    /// [`Scene::drain_timeline_events`](crate::Scene::drain_timeline_events) —
    /// the hook for mid-circuit readout, measurement snapshots, or logging.
    /// `category` defaults to [`EventCategory::Marker`].
    Marker {
        /// Free-form text reported with the event.
        label: String,
        /// Entity the marker refers to, if any.
        target: Option<AnyRef>,
        /// Event category; `None` means [`EventCategory::Marker`].
        category: Option<EventCategory>,
    },

    // AOD array ops — on/off + tone sweeps, on the AOD's own timeline lane.
    /// Turn an AOD on with explicit tone offsets (from its anchor).
    /// `duration > 0` fades the spots in.
    AodTurnOn {
        /// The AOD.
        aod: AodId,
        /// X-tone offsets from the anchor, world units.
        x_tones: Vec<f32>,
        /// Y-tone offsets from the anchor, world units.
        y_tones: Vec<f32>,
        /// Fade-in time; `0` is instant.
        duration: f32,
    },
    /// Displace each x-tone by `deltas[i]` over `duration` (relative), shaped by
    /// `profile` (the tones' progress curve, also inherited by carried atoms).
    AodSweepX {
        /// The AOD.
        aod: AodId,
        /// Per-tone displacement, world units.
        deltas: Vec<f32>,
        /// Sweep time, scene-time units.
        duration: f32,
        /// Progress curve of the sweep.
        profile: Curve,
    },
    /// Displace each y-tone by `deltas[i]` over `duration` (relative).
    AodSweepY {
        /// The AOD.
        aod: AodId,
        /// Per-tone displacement, world units.
        deltas: Vec<f32>,
        /// Sweep time, scene-time units.
        duration: f32,
        /// Progress curve of the sweep.
        profile: Curve,
    },
    /// Displace the x-tones by `dx` and the y-tones by `dy` together over
    /// `duration` (relative) — a diagonal move as one straight sweep. An empty
    /// list leaves that axis still.
    AodSweep {
        /// The AOD.
        aod: AodId,
        /// Per-x-tone displacement, world units.
        dx: Vec<f32>,
        /// Per-y-tone displacement, world units.
        dy: Vec<f32>,
        /// Sweep time, scene-time units.
        duration: f32,
        /// Progress curve of the sweep.
        profile: Curve,
    },
    /// Turn an AOD off. `duration > 0` fades the spots out.
    AodTurnOff {
        /// The AOD.
        aod: AodId,
        /// Fade-out time; `0` is instant.
        duration: f32,
    },

    /// Turn a tweezer on at `to`: it teleports there and becomes active.
    /// `duration > 0` fades it in.
    TweezerOn {
        /// The tweezer.
        tweezer: TrapRef,
        /// Where the tweezer turns on, world units.
        to: Vec3,
        /// Fade-in time; `0` is instant.
        duration: f32,
    },
    /// Turn a tweezer off (`duration > 0` fades it out).
    TweezerOff {
        /// The tweezer.
        tweezer: TrapRef,
        /// Fade-out time; `0` is instant.
        duration: f32,
    },

    /// Fire `gate` on `groups` (each inner list = one simultaneous gate instance)
    /// for `duration`, optionally illuminating `zone`. One instruction covers any
    /// number of targets on the gate type's single lane.
    GateFire {
        /// The gate type to fire.
        gate: GateId,
        /// Target groups; each inner list is one gate instance.
        groups: Vec<Vec<crate::GateTarget>>,
        /// Zone to illuminate during the fire, if any.
        zone: Option<ZoneId>,
        /// How long the gate stays lit.
        duration: f32,
    },

    /// The atom is lost: it leaves its carrier, fades out over `fade` and
    /// leaves a ghost marker behind.
    Lose {
        /// The atom.
        atom: AtomRef,
        /// Fade-out time.
        fade: f32,
    },
    /// Herald `atoms` once all of them are free: a ring flash over `duration`,
    /// green for `success`, red otherwise.
    Herald {
        /// The atoms to herald.
        atoms: Vec<AtomRef>,
        /// Whether the herald reports success (green) or failure (red).
        success: bool,
        /// Length of the ring flash.
        duration: f32,
    },

    /// Recolour a shape's fill and stroke, each keeping its own alpha.
    SetShapeColor {
        /// The entity.
        id: ShapeRef,
        /// Target colour.
        to: Color,
        /// Ramp duration; `None` applies it instantly.
        duration: Option<f32>,
    },
    /// Ramp a shape's opacity.
    SetShapeOpacity {
        /// The entity.
        id: ShapeRef,
        /// Target opacity in `[0, 1]`.
        to: f32,
        /// Ramp duration; `None` applies it instantly.
        duration: Option<f32>,
    },

    // Absolute moves (go **to** `to`). Compiled into a relative `Move*` with
    // `delta = to − position`, the position being where the entity stands on
    // its lane after every earlier instruction; see [`Sequence::move_atom_to`]
    // for when that position is not known.

    /// Move a dynamic tweezer (and any held atom) **to** `to`.
    MoveTweezerTo {
        /// The tweezer.
        tweezer: TrapRef,
        /// Destination, world units.
        to: Vec3,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },
    /// Move an atom **to** `to`.
    MoveAtomTo {
        /// The entity.
        id: AtomRef,
        /// Destination, world units.
        to: Vec3,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },
    /// Move a trap **to** `to`.
    MoveTrapTo {
        /// The entity.
        id: TrapRef,
        /// Destination, world units.
        to: Vec3,
        /// Motion profile; `None` uses the sequence default.
        profile: Option<Profile>,
    },
}

/// A declarative sequence of tweezer movements, property changes, and
/// entity-lifecycle events.
///
/// The primary workflow is tweezer-centric: [`bind`](Sequence::bind) an atom to
/// a tweezer, [`move_tweezer`](Sequence::move_tweezer) to transport it, then
/// [`unbind`](Sequence::unbind). The atom automatically follows the tweezer. To
/// grab whichever atom happens to sit under the tweezer instead of naming one,
/// use the smart [`pickup`](Sequence::pickup)/[`release`](Sequence::release).
///
/// Sequences can also *spawn* new entities mid-playback via
/// [`spawn_atom`](Sequence::spawn_atom) / [`spawn_trap`](Sequence::spawn_trap) /
/// [`spawn_shape`](Sequence::spawn_shape), which return symbolic handles
/// ([`SeqAtomId`] etc.) that remain valid across seeks and replays.
/// [`despawn_atom`](Sequence::despawn_atom) makes any atom go away from that
/// point on, whether it was added to the scene or spawned.
///
/// ```
/// use atomdance_scene::{Atom, Scene, Sequence, Trap, TrapKind};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let home = Vec3::ZERO;
/// let target = Vec3::new(8.0, 0.0, 0.0);
/// let tw = scene.add_trap(Trap::new(home, TrapKind::Dynamic));
/// let atom_a = scene.add_atom(Atom::new(home));
///
/// let mut seq = Sequence::new(4.0);
/// seq.bind(atom_a, tw);                    // atom_a now rides the tweezer
/// seq.move_tweezer_to(tw, target, None);   // atom_a rides along
/// seq.unbind(atom_a);                      // atom_a stays at target
/// seq.move_tweezer_to(tw, home, None);     // tweezer goes home empty
///
/// // A sequence-owned atom: fades in, moves, fades out and is removed.
/// let new_atom = seq.spawn_atom(Atom::new(Vec3::new(0.0, 3.0, 0.0)), Some(0.3));
/// seq.move_atom(new_atom, Vec3::new(5.0, 0.0, 0.0));
/// seq.despawn_atom(new_atom, Some(0.3));
///
/// scene.append(&seq).unwrap();
/// scene.seek(scene.timeline_duration());
/// assert!((scene.atom(atom_a).unwrap().position - target).length() < 1e-3);
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Sequence {
    /// The instructions, in authoring order.
    pub instructions: Vec<Instruction>,
    /// Default motion profile for position moves — used to derive a move's
    /// duration from `|delta|` when no explicit profile is given.
    ///
    /// [`Sequence::new`] builds a constant-jerk profile from the supplied peak
    /// velocity; [`Sequence::default`] uses `5.0`, an arbitrary placeholder
    /// rather than a calibrated limit. Pass your own when the scale matters.
    pub default_profile: Profile,
    /// Slotmap used only to mint stable [`SeqAtomId`] keys.  Values are `()`
    /// placeholders — the actual template and lifetime live in the
    /// instruction stream.
    #[cfg_attr(feature = "serde", serde(deserialize_with = "minted_keys"))]
    pub(crate) seq_atoms: SlotMap<SeqAtomId, ()>,
    #[cfg_attr(feature = "serde", serde(deserialize_with = "minted_keys"))]
    pub(crate) seq_traps: SlotMap<SeqTrapId, ()>,
    #[cfg_attr(feature = "serde", serde(deserialize_with = "minted_keys"))]
    pub(crate) seq_shapes: SlotMap<SeqShapeId, ()>,
}

// Read a key-minting slotmap. JSON writes an occupied `()` slot as `null`,
// the same as a vacant one, and slotmap's own reader then rejects it. These
// maps only ever insert, so the slot count is all there is to restore.
#[cfg(feature = "serde")]
fn minted_keys<'de, D, K>(d: D) -> Result<SlotMap<K, ()>, D::Error>
where
    D: serde::Deserializer<'de>,
    K: slotmap::Key,
{
    use serde::Deserialize;
    #[derive(Deserialize)]
    struct Slot {
        #[serde(rename = "value")]
        _value: Option<()>,
        version: u32,
    }
    let mut map = SlotMap::with_key();
    // The first slot is slotmap's sentinel.
    for slot in Vec::<Slot>::deserialize(d)?.iter().skip(1) {
        if slot.version != 1 {
            return Err(serde::de::Error::custom("spawn handle slot was removed or reused"));
        }
        map.insert(());
    }
    Ok(map)
}

json_postcard_codec!(Sequence, "sequence");

impl Sequence {
    /// Build an empty sequence whose moves default to `default_max_velocity`
    /// (world units per scene-time unit) when given no explicit timing.
    /// [`Sequence::default`] passes an arbitrary `5.0` placeholder; supply a
    /// calibrated value here when the scale matters.
    pub fn new(default_max_velocity: f32) -> Self {
        Self {
            instructions: Vec::new(),
            default_profile: Profile::ConstantJerk {
                budget: CjBudget::Velocity(default_max_velocity),
                duration: None,
            },
            seq_atoms: SlotMap::with_key(),
            seq_traps: SlotMap::with_key(),
            seq_shapes: SlotMap::with_key(),
        }
    }

    /// Set the default motion profile for all subsequent moves.
    pub fn set_default_profile(&mut self, profile: Profile) -> &mut Self {
        self.default_profile = profile;
        self
    }

    // Binding (explicit) + capture (smart)

    /// Bind `atom` to a trap or tweezer: it rides the carrier's moves, keeping its
    /// current offset (no snap), until [`unbind`](Self::unbind). Names the atom
    /// directly — for "grab whoever is here", use [`pickup`](Self::pickup).
    pub fn bind(&mut self, atom: impl Into<AtomRef>, tweezer: impl Into<TrapRef>) -> &mut Self {
        self.instructions.push(Instruction::Bind { atom: atom.into(), target: BindTarget::Trap(tweezer.into()) });
        self
    }

    /// Bind `atom` to the AOD tone crossing `(xi, yi)`. The AOD analogue of
    /// [`bind`](Self::bind). Tone indices are 0-based.
    pub fn bind_tone(&mut self, atom: impl Into<AtomRef>, aod: AodId, xi: usize, yi: usize) -> &mut Self {
        self.instructions.push(Instruction::Bind { atom: atom.into(), target: BindTarget::AodTone { aod, xi, yi } });
        self
    }

    /// Release `atom`'s current binding (the inverse of [`bind`](Self::bind)).
    pub fn unbind(&mut self, atom: impl Into<AtomRef>) -> &mut Self {
        self.instructions.push(Instruction::Unbind { atom: atom.into() });
        self
    }

    /// Smart pickup: the tweezer grabs the atom sitting within `tol` of its
    /// position, resolved at playback (so editing upstream moves changes who is
    /// grabbed). Use [`bind`](Self::bind) to name an atom directly.
    pub fn pickup(&mut self, tweezer: impl Into<TrapRef>, tol: f32) -> &mut Self {
        self.instructions.push(Instruction::CapturePickup { carrier: CaptureTarget::Trap(tweezer.into()), tol });
        self
    }

    /// Release whatever the tweezer is holding.
    pub fn release(&mut self, tweezer: impl Into<TrapRef>) -> &mut Self {
        self.instructions.push(Instruction::CaptureRelease { carrier: CaptureTarget::Trap(tweezer.into()) });
        self
    }

    // Relative moves — displace **by** `delta` from the entity's current
    // position. To go to an absolute position use `move_*_to` (animated) or
    // `place_atom`/`teleport_tweezer` (instant).
    //
    // NOTE: opposite semantics from the same-named `Scene::move_atom_in` /
    // `Scene::move_trap_in`, which take an absolute `to` (go-to). Here every
    // `move_*`/`move_*_in` argument is a `delta` (displacement). `delta` is in
    // world units; the derived speed is in world units per scene-time unit.
    // Duration is distance-based (`|delta|` / velocity) unless a fixed-duration
    // profile is given; segments compose under timeline editing.

    /// Move a dynamic tweezer **by** `delta` (any held atom rides along).
    pub fn move_tweezer(&mut self, tweezer: impl Into<TrapRef>, delta: Vec3) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezer {
            tweezer: tweezer.into(), delta, profile: None,
        });
        self
    }

    /// Move a tweezer **by** `delta` with a constant-jerk profile at peak
    /// velocity `max_velocity`.
    pub fn move_tweezer_v(&mut self, tweezer: impl Into<TrapRef>, delta: Vec3, max_velocity: f32) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezer {
            tweezer: tweezer.into(), delta, profile: Some(Profile::constant_jerk_v(max_velocity)),
        });
        self
    }

    /// Move a dynamic tweezer by `delta` with a specific motion profile.
    pub fn move_tweezer_with_profile(&mut self, tweezer: impl Into<TrapRef>, delta: Vec3, profile: Profile) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezer {
            tweezer: tweezer.into(), delta, profile: Some(profile),
        });
        self
    }

    /// Move an atom **by** `delta` with the default profile.
    pub fn move_atom(&mut self, id: impl Into<AtomRef>, delta: Vec3) -> &mut Self {
        self.instructions.push(Instruction::MoveAtom { id: id.into(), delta, profile: None });
        self
    }

    /// Move an atom **by** `delta` with a constant-jerk profile at peak
    /// velocity `max_velocity`.
    pub fn move_atom_v(&mut self, id: impl Into<AtomRef>, delta: Vec3, max_velocity: f32) -> &mut Self {
        self.instructions.push(Instruction::MoveAtom {
            id: id.into(), delta, profile: Some(Profile::constant_jerk_v(max_velocity)),
        });
        self
    }

    /// Move a trap **by** `delta`, at the default profile. An atom bound to the
    /// trap rides along, as with [`Sequence::move_tweezer`].
    pub fn move_trap(&mut self, id: impl Into<TrapRef>, delta: Vec3) -> &mut Self {
        self.instructions.push(Instruction::MoveTrap { id: id.into(), delta, profile: None });
        self
    }

    /// Move a trap **by** `delta` with a constant-jerk profile at peak
    /// velocity `max_velocity`.
    pub fn move_trap_v(&mut self, id: impl Into<TrapRef>, delta: Vec3, max_velocity: f32) -> &mut Self {
        self.instructions.push(Instruction::MoveTrap {
            id: id.into(), delta, profile: Some(Profile::constant_jerk_v(max_velocity)),
        });
        self
    }

    // Single-axis convenience displacements.

    /// Displace an atom by `dx` along x.
    pub fn move_atom_x(&mut self, id: impl Into<AtomRef>, dx: f32) -> &mut Self {
        self.move_atom(id, Vec3::new(dx, 0.0, 0.0))
    }
    /// Displace an atom by `dy` along y.
    pub fn move_atom_y(&mut self, id: impl Into<AtomRef>, dy: f32) -> &mut Self {
        self.move_atom(id, Vec3::new(0.0, dy, 0.0))
    }
    /// Displace a tweezer (and held atom) by `dx` along x.
    pub fn move_tweezer_x(&mut self, tweezer: impl Into<TrapRef>, dx: f32) -> &mut Self {
        self.move_tweezer(tweezer, Vec3::new(dx, 0.0, 0.0))
    }
    /// Displace a tweezer (and held atom) by `dy` along y.
    pub fn move_tweezer_y(&mut self, tweezer: impl Into<TrapRef>, dy: f32) -> &mut Self {
        self.move_tweezer(tweezer, Vec3::new(0.0, dy, 0.0))
    }
    /// Displace a trap by `dx` along x.
    pub fn move_trap_x(&mut self, id: impl Into<TrapRef>, dx: f32) -> &mut Self {
        self.move_trap(id, Vec3::new(dx, 0.0, 0.0))
    }
    /// Displace a trap by `dy` along y.
    pub fn move_trap_y(&mut self, id: impl Into<TrapRef>, dy: f32) -> &mut Self {
        self.move_trap(id, Vec3::new(0.0, dy, 0.0))
    }

    // Instant / teleport — the absolute placement primitives.

    /// Instantly place an atom at an absolute position (zero duration).
    pub fn place_atom(&mut self, id: impl Into<AtomRef>, at: Vec3) -> &mut Self {
        self.instructions.push(Instruction::PlaceAtom { id: id.into(), at });
        self
    }

    /// Instantly teleport a tweezer (and any held atom) to an absolute position.
    pub fn teleport_tweezer(&mut self, tweezer: impl Into<TrapRef>, at: Vec3) -> &mut Self {
        self.instructions.push(Instruction::TeleportTweezer { tweezer: tweezer.into(), at });
        self
    }

    // Acceleration/jerk-bounded relative moves. Acceleration is the quantity
    // transport is usually budgeted by; see [`CjBudget`].

    /// Move a tweezer by `delta` bounded by an explicit [`CjBudget`].
    pub fn move_tweezer_limited(&mut self, tweezer: impl Into<TrapRef>, delta: Vec3, budget: CjBudget) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezer {
            tweezer: tweezer.into(), delta, profile: Some(Profile::ConstantJerk { budget, duration: None }),
        });
        self
    }

    /// Move an atom by `delta` bounded by an explicit [`CjBudget`].
    pub fn move_atom_limited(&mut self, id: impl Into<AtomRef>, delta: Vec3, budget: CjBudget) -> &mut Self {
        self.instructions.push(Instruction::MoveAtom {
            id: id.into(), delta, profile: Some(Profile::ConstantJerk { budget, duration: None }),
        });
        self
    }

    /// Move a trap by `delta` bounded by an explicit [`CjBudget`].
    pub fn move_trap_limited(&mut self, id: impl Into<TrapRef>, delta: Vec3, budget: CjBudget) -> &mut Self {
        self.instructions.push(Instruction::MoveTrap {
            id: id.into(), delta, profile: Some(Profile::ConstantJerk { budget, duration: None }),
        });
        self
    }

    /// Move an atom by `delta` with a specific motion profile.
    pub fn move_atom_with_profile(&mut self, id: impl Into<AtomRef>, delta: Vec3, profile: Profile) -> &mut Self {
        self.instructions.push(Instruction::MoveAtom {
            id: id.into(), delta, profile: Some(profile),
        });
        self
    }

    /// Move a trap by `delta` with a specific motion profile.
    pub fn move_trap_with_profile(&mut self, id: impl Into<TrapRef>, delta: Vec3, profile: Profile) -> &mut Self {
        self.instructions.push(Instruction::MoveTrap {
            id: id.into(), delta, profile: Some(profile),
        });
        self
    }

    // Explicit-duration relative moves. The duration pins the sequence's default
    // profile (so it is still budget-checked); the curve stays a physical
    // constant-jerk S-curve fit to that duration.

    /// Move a tweezer (and any held atom) by `delta` in exactly `duration`.
    pub fn move_tweezer_in(&mut self, tweezer: impl Into<TrapRef>, delta: Vec3, duration: f32) -> &mut Self {
        let profile = self.default_profile.clone().with_duration(duration);
        self.instructions.push(Instruction::MoveTweezer {
            tweezer: tweezer.into(), delta, profile: Some(profile),
        });
        self
    }

    /// Move an atom **by** `delta` in exactly `duration`.
    ///
    /// NOTE: relative (displacement), unlike the absolute (go-to)
    /// [`Scene::move_atom_in`](crate::Scene::move_atom_in) — same verb, opposite
    /// argument meaning.
    pub fn move_atom_in(&mut self, id: impl Into<AtomRef>, delta: Vec3, duration: f32) -> &mut Self {
        let profile = self.default_profile.clone().with_duration(duration);
        self.instructions.push(Instruction::MoveAtom {
            id: id.into(), delta, profile: Some(profile),
        });
        self
    }

    /// Move a trap **by** `delta` in exactly `duration`.
    ///
    /// NOTE: relative (displacement), unlike the absolute (go-to)
    /// [`Scene::move_trap_in`](crate::Scene::move_trap_in).
    pub fn move_trap_in(&mut self, id: impl Into<TrapRef>, delta: Vec3, duration: f32) -> &mut Self {
        let profile = self.default_profile.clone().with_duration(duration);
        self.instructions.push(Instruction::MoveTrap {
            id: id.into(), delta, profile: Some(profile),
        });
        self
    }

    // Absolute moves — go **to** a position. Each compiles to an ordinary
    // relative move whose delta is computed from where the entity stands on its
    // lane at that point, so the timeline stays displacement-native.

    /// Move a dynamic tweezer (and any held atom) **to** the absolute position
    /// `to`.
    ///
    /// Compiles to the same move as [`move_tweezer`](Self::move_tweezer) with
    /// `delta = to − p`, where `p` is the tweezer's position after every
    /// earlier instruction on its lane (moves, teleports, turn-ons). A target
    /// equal to `p` is a zero-length move. `profile` bounds the move exactly as
    /// for the relative move; `None` uses the sequence's default profile, and a
    /// profile with a pinned duration ([`Profile::with_duration`]) fixes the
    /// time.
    ///
    /// ```
    /// use atomdance_scene::{Scene, Sequence, Trap, TrapKind};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
    ///
    /// let mut seq = Sequence::new(5.0);
    /// seq.move_tweezer(tw, Vec3::new(4.0, 0.0, 0.0)); // by +4 in x: now at (4, 0)
    /// seq.move_tweezer_to(tw, Vec3::ZERO, None); // back to the origin
    ///
    /// scene.append(&seq).unwrap();
    /// scene.seek(scene.timeline_duration());
    /// assert!(scene.trap(tw).unwrap().position.length() < 1e-3);
    /// ```
    pub fn move_tweezer_to(&mut self, tweezer: impl Into<TrapRef>, to: Vec3, profile: Option<Profile>) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezerTo { tweezer: tweezer.into(), to, profile });
        self
    }

    /// Move an atom **to** the absolute position `to`.
    ///
    /// Compiles like [`move_atom`](Self::move_atom) with `delta = to − p`, `p`
    /// being the atom's position at that point of its lane. While the atom is
    /// [`bind`](Self::bind)-ed to a tweezer, `p` includes the tweezer's
    /// displacements so far, and the own move adds on top of the carry, so the
    /// atom still ends at `to` (provided the tweezer holds still meanwhile).
    ///
    /// The compiler cannot know `p` once the atom's position depends on a carry
    /// resolved only at playback: after [`bind_tone`](Self::bind_tone) on that
    /// atom, or after any smart [`pickup`](Self::pickup) or
    /// [`aod_pickup`](Self::aod_pickup) earlier in the sequence (which atom
    /// gets grabbed is decided at playback). From then on, compiling a
    /// `move_atom_to` on such an atom fails with
    /// [`CompileError::UnknownPosition`](crate::CompileError::UnknownPosition);
    /// use a relative [`move_atom`](Self::move_atom) instead.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Profile, Scene, Sequence};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let atom = scene.add_atom(Atom::new(Vec3::new(1.0, 1.0, 0.0)));
    ///
    /// let mut seq = Sequence::new(5.0);
    /// // Go to (3, 1) in exactly 2 time units.
    /// let timed = Profile::constant_jerk_v(5.0).with_duration(2.0);
    /// seq.move_atom_to(atom, Vec3::new(3.0, 1.0, 0.0), Some(timed));
    ///
    /// scene.append(&seq).unwrap();
    /// assert!((scene.timeline_duration() - 2.0).abs() < 1e-4);
    /// ```
    pub fn move_atom_to(&mut self, id: impl Into<AtomRef>, to: Vec3, profile: Option<Profile>) -> &mut Self {
        self.instructions.push(Instruction::MoveAtomTo { id: id.into(), to, profile });
        self
    }

    /// Move a trap **to** the absolute position `to`. See
    /// [`move_tweezer_to`](Self::move_tweezer_to); this is the direct trap move
    /// (no held-atom bookkeeping), like [`move_trap`](Self::move_trap).
    ///
    /// ```
    /// use atomdance_scene::{Scene, Sequence, Trap, TrapKind};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let trap = scene.add_trap(Trap::new(Vec3::new(2.0, 0.0, 0.0), TrapKind::Static));
    ///
    /// let mut seq = Sequence::new(5.0);
    /// seq.move_trap_to(trap, Vec3::new(2.0, 3.0, 0.0), None);
    ///
    /// scene.append(&seq).unwrap();
    /// scene.seek(scene.timeline_duration());
    /// assert!((scene.trap(trap).unwrap().position - Vec3::new(2.0, 3.0, 0.0)).length() < 1e-3);
    /// ```
    pub fn move_trap_to(&mut self, id: impl Into<TrapRef>, to: Vec3, profile: Option<Profile>) -> &mut Self {
        self.instructions.push(Instruction::MoveTrapTo { id: id.into(), to, profile });
        self
    }

    // Multi-waypoint path moves. The entity sweeps the polyline through
    // `waypoints` with one continuous speed profile, resting only at the
    // endpoints. A held atom rides along a tweezer path.

    /// Move a dynamic tweezer (and any held atom) through `waypoints` as a
    /// single velocity-continuous path. The last waypoint is the destination.
    pub fn move_tweezer_path(&mut self, tweezer: impl Into<TrapRef>, waypoints: Vec<Vec3>) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezerPath {
            tweezer: tweezer.into(), waypoints, profile: None,
        });
        self
    }

    /// Tweezer path bounded by a peak velocity.
    pub fn move_tweezer_path_v(&mut self, tweezer: impl Into<TrapRef>, waypoints: Vec<Vec3>, max_velocity: f32) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezerPath {
            tweezer: tweezer.into(), waypoints, profile: Some(Profile::constant_jerk_v(max_velocity)),
        });
        self
    }

    /// Tweezer path with an explicit motion profile.
    pub fn move_tweezer_path_limited(&mut self, tweezer: impl Into<TrapRef>, waypoints: Vec<Vec3>, profile: Profile) -> &mut Self {
        self.instructions.push(Instruction::MoveTweezerPath {
            tweezer: tweezer.into(), waypoints, profile: Some(profile),
        });
        self
    }

    /// Move an atom through `waypoints` as a single velocity-continuous path.
    pub fn move_atom_path(&mut self, id: impl Into<AtomRef>, waypoints: Vec<Vec3>) -> &mut Self {
        self.instructions.push(Instruction::MoveAtomPath {
            id: id.into(), waypoints, profile: None,
        });
        self
    }

    /// Atom path bounded by a peak velocity.
    pub fn move_atom_path_v(&mut self, id: impl Into<AtomRef>, waypoints: Vec<Vec3>, max_velocity: f32) -> &mut Self {
        self.instructions.push(Instruction::MoveAtomPath {
            id: id.into(), waypoints, profile: Some(Profile::constant_jerk_v(max_velocity)),
        });
        self
    }

    /// Atom path with an explicit motion profile.
    pub fn move_atom_path_limited(&mut self, id: impl Into<AtomRef>, waypoints: Vec<Vec3>, profile: Profile) -> &mut Self {
        self.instructions.push(Instruction::MoveAtomPath {
            id: id.into(), waypoints, profile: Some(profile),
        });
        self
    }

    /// Move a trap through `waypoints` as a single velocity-continuous path.
    /// An atom bound to the trap follows the path.
    pub fn move_trap_path(&mut self, id: impl Into<TrapRef>, waypoints: Vec<Vec3>) -> &mut Self {
        self.instructions.push(Instruction::MoveTrapPath {
            id: id.into(), waypoints, profile: None,
        });
        self
    }

    /// Trap path bounded by a peak velocity.
    pub fn move_trap_path_v(&mut self, id: impl Into<TrapRef>, waypoints: Vec<Vec3>, max_velocity: f32) -> &mut Self {
        self.instructions.push(Instruction::MoveTrapPath {
            id: id.into(), waypoints, profile: Some(Profile::constant_jerk_v(max_velocity)),
        });
        self
    }

    /// Trap path with an explicit motion profile.
    pub fn move_trap_path_limited(&mut self, id: impl Into<TrapRef>, waypoints: Vec<Vec3>, profile: Profile) -> &mut Self {
        self.instructions.push(Instruction::MoveTrapPath {
            id: id.into(), waypoints, profile: Some(profile),
        });
        self
    }

    // Property changes

    /// Ramp an atom's colour to `to` over `duration` (`None` = instantly).
    pub fn set_color(
        &mut self,
        id: impl Into<AtomRef>,
        to: Color,
        duration: Option<f32>,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetColor {
            id: id.into(),
            to,
            duration,
        });
        self
    }

    /// Ramp an atom's opacity to `to` over `duration` (`None` = instantly).
    pub fn set_opacity(
        &mut self,
        id: impl Into<AtomRef>,
        to: f32,
        duration: Option<f32>,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetOpacity {
            id: id.into(),
            to,
            duration,
        });
        self
    }

    /// Recolour a shape to `to`, over `duration` (`None` = instantly). The
    /// fill and the stroke both take the new colour, each starting from its
    /// own colour and keeping its own alpha; fade a shape with
    /// [`set_shape_opacity`](Self::set_shape_opacity).
    ///
    /// Once a shape's colour is animated, the timeline owns it: a fill or
    /// stroke colour set directly on the scene afterwards is replaced on the
    /// next seek. Its other properties (stroke width, dash) are kept.
    ///
    /// ```
    /// use atomdance_scene::{Color, Scene, Sequence, Shape, ShapeStyle};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let zone = scene.add_shape(Shape::rect(Vec3::ZERO, Vec3::new(4.0, 2.0, 0.0), ShapeStyle::filled(Color::BLUE)));
    /// let mut seq = Sequence::new(1.0);
    /// // Flash the zone red, then fade it back to blue over one time unit.
    /// seq.set_shape_color(zone, Color::RED, None)
    ///    .set_shape_color(zone, Color::BLUE, Some(1.0));
    /// scene.append(&seq).unwrap();
    /// ```
    pub fn set_shape_color(
        &mut self,
        id: impl Into<ShapeRef>,
        to: Color,
        duration: Option<f32>,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetShapeColor { id: id.into(), to, duration });
        self
    }

    /// Ramp a shape's opacity to `to`, over `duration` (`None` = instantly).
    ///
    /// ```
    /// use atomdance_scene::{Color, Scene, Sequence, Shape, ShapeStyle};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let zone = scene.add_shape(Shape::rect(Vec3::ZERO, Vec3::new(4.0, 2.0, 0.0), ShapeStyle::filled(Color::BLUE)));
    /// let mut seq = Sequence::new(1.0);
    /// // Flash the zone on a global pulse and let it fade over the pulse.
    /// seq.set_shape_opacity(zone, 1.0, None)
    ///    .set_shape_opacity(zone, 0.2, Some(0.5));
    /// scene.append(&seq).unwrap();
    /// ```
    pub fn set_shape_opacity(
        &mut self,
        id: impl Into<ShapeRef>,
        to: f32,
        duration: Option<f32>,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetShapeOpacity { id: id.into(), to, duration });
        self
    }

    /// Ramp a trap's intensity to `to` over `duration` (`None` = instantly).
    pub fn set_intensity(
        &mut self,
        id: impl Into<TrapRef>,
        to: f32,
        duration: Option<f32>,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetIntensity {
            id: id.into(),
            to,
            duration,
        });
        self
    }

    // Lifecycle: spawn

    /// Queue an atom to be materialized into the scene at the current entity
    /// cursor time.  Returns a symbolic [`SeqAtomId`] handle — stable across
    /// seeks — that can be passed to subsequent instructions.
    ///
    /// `fade = Some(d)` runs a paired opacity tween 0 → `template.style.opacity`
    /// over `d` seconds starting at spawn time.
    pub fn spawn_atom(&mut self, template: Atom, fade: Option<f32>) -> SeqAtomId {
        let seq_id = self.seq_atoms.insert(());
        self.instructions.push(Instruction::SpawnAtom { seq_id, template, fade });
        seq_id
    }

    /// Queue a trap to be materialized at the current trap-cursor time.
    /// See [`spawn_atom`](Self::spawn_atom) for fade semantics.
    pub fn spawn_trap(&mut self, template: Trap, fade: Option<f32>) -> SeqTrapId {
        let seq_id = self.seq_traps.insert(());
        self.instructions.push(Instruction::SpawnTrap { seq_id, template, fade });
        seq_id
    }

    /// Queue a shape to be materialized at the current shape-cursor time.
    /// Returns a [`SeqShapeId`] stable across seeks.
    pub fn spawn_shape(&mut self, template: Shape, fade: Option<f32>) -> SeqShapeId {
        let seq_id = self.seq_shapes.insert(());
        self.instructions.push(Instruction::SpawnShape { seq_id, template, fade });
        seq_id
    }

    /// Make an atom go away from the current cursor on, whatever its origin.
    ///
    /// A sequence-spawned atom stops existing: it leaves the scene's entity
    /// map, so queries no longer see it. A scene-owned atom
    /// ([`AtomRef::Scene`]) lowers to [`hide_atom`](Self::hide_atom): it stays
    /// in the base frame, so seeking before the despawn shows it again. To
    /// delete a scene-owned atom at all times, use
    /// [`Scene::remove_atom`](crate::Scene::remove_atom).
    ///
    /// `fade > 0` runs a paired opacity ramp current → 0 before it goes.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene, Sequence};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let a = scene.add_atom(Atom::new(Vec3::ZERO));
    ///
    /// let mut seq = Sequence::new(5.0);
    /// seq.wait_all(1.0);
    /// seq.despawn_atom(a, Some(0.5)); // fades out over 1.0..1.5
    /// scene.append(&seq).unwrap();
    ///
    /// scene.seek(2.0);
    /// assert!(!scene.atom(a).unwrap().visible);
    /// scene.seek(0.5); // before the despawn: back again
    /// assert!(scene.atom(a).unwrap().visible);
    /// ```
    pub fn despawn_atom(&mut self, target: impl Into<AtomRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::DespawnAtom { target: target.into(), fade });
        self
    }

    /// Trap analogue of [`despawn_atom`](Self::despawn_atom). Fades intensity.
    pub fn despawn_trap(&mut self, target: impl Into<TrapRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::DespawnTrap { target: target.into(), fade });
        self
    }

    /// Shape analogue of [`despawn_atom`](Self::despawn_atom).
    pub fn despawn_shape(&mut self, target: impl Into<ShapeRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::DespawnShape { target: target.into(), fade });
        self
    }

    /// Flip an atom's `visible` flag to `true` at the current cursor.
    ///
    /// Works on both scene-owned and sequence-spawned atoms. `fade > 0`
    /// runs a paired opacity ramp 0 → current starting at the flip.
    pub fn show_atom(&mut self, target: impl Into<AtomRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::ShowAtom { target: target.into(), fade });
        self
    }

    /// Trap analogue of [`show_atom`](Self::show_atom). Fades intensity.
    pub fn show_trap(&mut self, target: impl Into<TrapRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::ShowTrap { target: target.into(), fade });
        self
    }

    /// Shape analogue of [`show_atom`](Self::show_atom).
    pub fn show_shape(&mut self, target: impl Into<ShapeRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::ShowShape { target: target.into(), fade });
        self
    }

    /// Flip an atom's `visible` flag to `false`. Works on either ownership.
    ///
    /// With `fade > 0`, opacity ramps current → 0 first, then the flag flips
    /// at the end of the fade so the atom stays rendered while it dims.
    pub fn hide_atom(&mut self, target: impl Into<AtomRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::HideAtom { target: target.into(), fade });
        self
    }

    /// Trap analogue of [`hide_atom`](Self::hide_atom). Fades intensity.
    pub fn hide_trap(&mut self, target: impl Into<TrapRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::HideTrap { target: target.into(), fade });
        self
    }

    /// Shape analogue of [`hide_atom`](Self::hide_atom).
    pub fn hide_shape(&mut self, target: impl Into<ShapeRef>, fade: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::HideShape { target: target.into(), fade });
        self
    }

    // Camera
    //
    // Center, zoom, and rotation each have independent time cursors so they
    // animate in parallel.  Barriers synchronise all three with entity cursors.

    /// Pan the camera center (orthographic mode). Easing defaults to `CubicInOut`.
    pub fn set_camera_center(&mut self, to: Vec2, duration: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::SetCameraCenter { to, duration, easing: None });
        self
    }

    /// Pan the camera center with a specific easing curve.
    pub fn set_camera_center_eased(
        &mut self, to: Vec2, duration: Option<f32>, easing: Easing,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetCameraCenter { to, duration, easing: Some(easing) });
        self
    }

    /// Change the camera zoom level. Easing defaults to `CubicInOut`.
    pub fn set_camera_zoom(&mut self, to: f32, duration: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::SetCameraZoom { to, duration, easing: None });
        self
    }

    /// Change the camera zoom level with a specific easing curve.
    pub fn set_camera_zoom_eased(
        &mut self, to: f32, duration: Option<f32>, easing: Easing,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetCameraZoom { to, duration, easing: Some(easing) });
        self
    }

    /// Rotate the camera (radians, orthographic mode). Easing defaults to `CubicInOut`.
    pub fn set_camera_rotation(&mut self, to: f32, duration: Option<f32>) -> &mut Self {
        self.instructions.push(Instruction::SetCameraRotation { to, duration, easing: None });
        self
    }

    /// Rotate the camera with a specific easing curve.
    pub fn set_camera_rotation_eased(
        &mut self, to: f32, duration: Option<f32>, easing: Easing,
    ) -> &mut Self {
        self.instructions.push(Instruction::SetCameraRotation { to, duration, easing: Some(easing) });
        self
    }

    // AOD array ops

    /// Turn an AOD on with explicit tone offsets (from its anchor). Instant.
    pub fn aod_turn_on(&mut self, aod: AodId, x_tones: Vec<f32>, y_tones: Vec<f32>) -> &mut Self {
        self.aod_turn_on_in(aod, x_tones, y_tones, 0.0)
    }

    /// Turn an AOD on, fading the spots in over `duration` (`0` = instant).
    pub fn aod_turn_on_in(&mut self, aod: AodId, x_tones: Vec<f32>, y_tones: Vec<f32>, duration: f32) -> &mut Self {
        self.instructions.push(Instruction::AodTurnOn { aod, x_tones, y_tones, duration });
        self
    }

    /// Sweep the x-tones by per-tone `deltas` over `duration` (relative), on the
    /// default constant-jerk profile.
    pub fn aod_sweep_x(&mut self, aod: AodId, deltas: Vec<f32>, duration: f32) -> &mut Self {
        self.aod_sweep_x_with_profile(aod, deltas, duration, Curve::ConstantJerk)
    }

    /// Sweep the x-tones with an explicit motion `profile` (the shape carried
    /// atoms inherit too).
    pub fn aod_sweep_x_with_profile(
        &mut self,
        aod: AodId,
        deltas: Vec<f32>,
        duration: f32,
        profile: Curve,
    ) -> &mut Self {
        self.instructions.push(Instruction::AodSweepX { aod, deltas, duration, profile });
        self
    }

    /// Sweep the y-tones by per-tone `deltas` over `duration` (relative), on the
    /// default constant-jerk profile.
    pub fn aod_sweep_y(&mut self, aod: AodId, deltas: Vec<f32>, duration: f32) -> &mut Self {
        self.aod_sweep_y_with_profile(aod, deltas, duration, Curve::ConstantJerk)
    }

    /// Sweep the y-tones with an explicit motion `profile`.
    pub fn aod_sweep_y_with_profile(
        &mut self,
        aod: AodId,
        deltas: Vec<f32>,
        duration: f32,
        profile: Curve,
    ) -> &mut Self {
        self.instructions.push(Instruction::AodSweepY { aod, deltas, duration, profile });
        self
    }

    /// Sweep the x-tones by `dx` and the y-tones by `dy` at the same time, over
    /// `duration` (relative), on the default constant-jerk profile. The two
    /// deflectors move together, so a diagonal move is one straight line rather
    /// than an x sweep followed by a y sweep. Pass an empty list to keep an axis
    /// still.
    ///
    /// ```
    /// use atomdance_scene::{Aod, Scene, Sequence, TrapStyle};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let aod = scene.add_aod(Aod::new(Vec3::ZERO, vec![0.0], vec![0.0], TrapStyle::default()));
    /// let mut seq = Sequence::new(1.0);
    /// // Move the single spot diagonally to (5, 5) in one second.
    /// seq.aod_sweep(aod, vec![5.0], vec![5.0], 1.0);
    /// assert_eq!(seq.duration(&scene).unwrap(), 1.0);
    /// ```
    pub fn aod_sweep(&mut self, aod: AodId, dx: Vec<f32>, dy: Vec<f32>, duration: f32) -> &mut Self {
        self.aod_sweep_with_profile(aod, dx, dy, duration, Curve::ConstantJerk)
    }

    /// Sweep both axes together with an explicit motion `profile`.
    pub fn aod_sweep_with_profile(
        &mut self,
        aod: AodId,
        dx: Vec<f32>,
        dy: Vec<f32>,
        duration: f32,
        profile: Curve,
    ) -> &mut Self {
        self.instructions.push(Instruction::AodSweep { aod, dx, dy, duration, profile });
        self
    }

    /// Turn an AOD off. Instant.
    pub fn aod_turn_off(&mut self, aod: AodId) -> &mut Self {
        self.aod_turn_off_in(aod, 0.0)
    }

    /// Turn an AOD off, fading the spots out over `duration` (`0` = instant).
    pub fn aod_turn_off_in(&mut self, aod: AodId, duration: f32) -> &mut Self {
        self.instructions.push(Instruction::AodTurnOff { aod, duration });
        self
    }

    /// Turn a tweezer on at `to`: it teleports there and becomes active.
    /// `duration > 0` fades it in (the trap analogue of an AOD turn-on).
    pub fn tweezer_on(&mut self, tweezer: impl Into<TrapRef>, to: Vec3, duration: f32) -> &mut Self {
        self.instructions.push(Instruction::TweezerOn { tweezer: tweezer.into(), to, duration });
        self
    }

    /// Turn a tweezer off (`duration > 0` fades it out).
    pub fn tweezer_off(&mut self, tweezer: impl Into<TrapRef>, duration: f32) -> &mut Self {
        self.instructions.push(Instruction::TweezerOff { tweezer: tweezer.into(), duration });
        self
    }

    // Loss and heralding

    /// Lose an atom at its cursor: it drops off whatever carries it, fades out
    /// over `fade` and leaves a ghost (a dashed ring with a cross, in the
    /// theme's failure colour) where it was lost. Also emits a
    /// [`Measurement`](crate::EventCategory::Measurement) event labelled
    /// `"loss"`.
    ///
    /// The loss lands at the atom's own cursor. A smart
    /// [`pickup`](Self::pickup) does not advance that cursor (the compiler
    /// does not know which atom it grabs), so put a barrier
    /// ([`wait_all`](Self::wait_all)) before losing an atom picked up that way.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene, Sequence, Trap, TrapKind};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let tweezer = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
    /// let atom = scene.add_atom(Atom::new(Vec3::ZERO));
    ///
    /// let mut seq = Sequence::new(5.0);
    /// seq.bind(atom, tweezer);
    /// seq.move_tweezer_in(tweezer, Vec3::new(2.0, 0.0, 0.0), 1.0);
    /// seq.lose(atom, 0.3);  // dropped after the first leg ...
    /// seq.move_tweezer_in(tweezer, Vec3::new(2.0, 0.0, 0.0), 1.0); // ... the tweezer moves on alone
    /// scene.append(&seq).unwrap();
    /// ```
    pub fn lose(&mut self, atom: impl Into<AtomRef>, fade: f32) -> &mut Self {
        self.instructions.push(Instruction::Lose { atom: atom.into(), fade: fade.max(0.0) });
        self
    }

    /// Herald `atoms`: once every one of them is free (a barrier on just these
    /// atoms), flash a ring on each for `duration`, in the theme's success or
    /// failure colour. The atoms wait out the flash. Also emits one
    /// [`Measurement`](crate::EventCategory::Measurement) event per atom,
    /// labelled `"herald: success"` or `"herald: failure"`.
    pub fn herald(&mut self, atoms: Vec<AtomRef>, success: bool, duration: f32) -> &mut Self {
        self.instructions.push(Instruction::Herald { atoms, success, duration: duration.max(0.0) });
        self
    }

    // Gates

    /// Fire `gate` on `groups` for `duration` — each inner list is one
    /// simultaneous gate instance (one member for a 1-qubit gate, a pair for a
    /// 2-qubit gate, more for a multi-qubit gate). Members are traps or atoms
    /// (see [`GateTarget`](crate::GateTarget)); a dashed overlay encloses each
    /// group's live positions while the gate is active.
    pub fn gate<T: Into<crate::GateTarget>>(&mut self, gate: GateId, groups: Vec<Vec<T>>, duration: f32) -> &mut Self {
        let groups = crate::timeline::gate_groups(groups);
        self.instructions.push(Instruction::GateFire { gate, groups, zone: None, duration });
        self
    }

    /// Fire `gate` on `groups` for `duration` and illuminate `zone` (a
    /// translucent fill over its area) — the "light the interaction zone" visual.
    /// Groups are as in [`gate`](Self::gate).
    pub fn gate_in_zone<T: Into<crate::GateTarget>>(
        &mut self,
        gate: GateId,
        groups: Vec<Vec<T>>,
        zone: ZoneId,
        duration: f32,
    ) -> &mut Self {
        let groups = crate::timeline::gate_groups(groups);
        self.instructions.push(Instruction::GateFire { gate, groups, zone: Some(zone), duration });
        self
    }

    /// Smart pickup on an AOD: at playback it grabs one atom per occupied tone
    /// sitting within `tol` of that tone. Resolved against live positions. Use
    /// [`bind_tone`](Self::bind_tone) to bind a specific atom to a specific tone.
    pub fn aod_pickup(&mut self, aod: AodId, tol: f32) -> &mut Self {
        self.instructions.push(Instruction::CapturePickup { carrier: CaptureTarget::Aod(aod), tol });
        self
    }

    /// Release every atom this AOD is holding, whether grabbed by
    /// [`aod_pickup`](Self::aod_pickup) or bound with [`bind_tone`](Self::bind_tone).
    pub fn aod_release(&mut self, aod: AodId) -> &mut Self {
        self.instructions.push(Instruction::CaptureRelease { carrier: CaptureTarget::Aod(aod) });
        self
    }

    // Synchronisation

    /// Global barrier: every entity (and the camera, AOD and gate lanes) waits
    /// for the slowest before anything after it starts.
    pub fn barrier(&mut self) -> &mut Self {
        self.instructions.push(Instruction::Barrier);
        self
    }

    /// Barrier over a subset: `entities` wait for each other, everything else
    /// flows past unblocked.
    ///
    /// ```
    /// # use atomdance_scene::{Atom, Scene, Sequence};
    /// # use glam::Vec3;
    /// # let mut scene = Scene::new();
    /// # let a = scene.add_atom(Atom::new(Vec3::ZERO));
    /// # let b = scene.add_atom(Atom::new(Vec3::new(5.0, 0.0, 0.0)));
    /// let mut seq = Sequence::new(1.0);
    /// seq.move_atom(a, Vec3::new(10.0, 0.0, 0.0)); // long move
    /// seq.move_atom(b, Vec3::new(1.0, 0.0, 0.0));  // short move
    /// seq.barrier_for([a, b]);                     // b idles until a arrives
    /// ```
    pub fn barrier_for<T: Into<AnyRef>>(
        &mut self,
        entities: impl IntoIterator<Item = T>,
    ) -> &mut Self {
        self.instructions.push(Instruction::PartialBarrier {
            waiters: entities.into_iter().map(Into::into).collect(),
            signalers: Vec::new(),
        });
        self
    }

    /// One-way barrier: `waiters` resume only once every entity in `signalers`
    /// has reached the barrier. The signalers themselves do not wait.
    ///
    /// ```
    /// # use atomdance_scene::{Atom, Scene, Sequence};
    /// # use glam::Vec3;
    /// # let mut scene = Scene::new();
    /// # let a = scene.add_atom(Atom::new(Vec3::ZERO));
    /// # let b = scene.add_atom(Atom::new(Vec3::new(5.0, 0.0, 0.0)));
    /// # let mut seq = Sequence::new(1.0);
    /// // `a` must not start moving before `b` has finished.
    /// seq.move_atom(b, Vec3::new(2.0, 0.0, 0.0));
    /// seq.barrier_after([a], [b]);
    /// seq.move_atom(a, Vec3::new(2.0, 0.0, 0.0));
    /// ```
    ///
    /// Only atoms, traps and shapes are addressable (as for
    /// [`wait`](Self::wait)); an AOD's frontier is reached through an atom it
    /// carries, or through the global [`barrier`](Self::barrier).
    pub fn barrier_after<W: Into<AnyRef>, S: Into<AnyRef>>(
        &mut self,
        waiters: impl IntoIterator<Item = W>,
        signalers: impl IntoIterator<Item = S>,
    ) -> &mut Self {
        self.instructions.push(Instruction::PartialBarrier {
            waiters: waiters.into_iter().map(Into::into).collect(),
            signalers: signalers.into_iter().map(Into::into).collect(),
        });
        self
    }

    /// Idle `duration` on a single entity (a gap in its timeline). Lets a later
    /// move on this entity start after a delay — e.g. so it begins partway
    /// through another entity's motion. A negative or non-finite `duration`
    /// is no wait.
    pub fn wait(&mut self, target: impl Into<AnyRef>, duration: f32) -> &mut Self {
        self.instructions.push(Instruction::Wait { target: Some(target.into()), duration });
        self
    }

    /// Timed barrier: synchronise all entities to the current global frontier,
    /// then idle every one for `duration` (a negative or non-finite one
    /// syncs without idling).
    pub fn wait_all(&mut self, duration: f32) -> &mut Self {
        self.instructions.push(Instruction::Wait { target: None, duration });
        self
    }

    // Markers

    /// Place a semantic marker at the current cursor time. Reported through
    /// [`Scene::drain_timeline_events`](crate::Scene::drain_timeline_events)
    /// when playback crosses it.
    pub fn marker(&mut self, label: impl Into<String>) -> &mut Self {
        self.instructions.push(Instruction::Marker {
            label: label.into(),
            target: None,
            category: None,
        });
        self
    }

    /// Place a marker associated with an entity and/or a specific
    /// [`EventCategory`] (e.g. a measurement on a given atom).
    pub fn marker_for(
        &mut self,
        label: impl Into<String>,
        target: impl Into<AnyRef>,
        category: EventCategory,
    ) -> &mut Self {
        self.instructions.push(Instruction::Marker {
            label: label.into(),
            target: Some(target.into()),
            category: Some(category),
        });
        self
    }

    // Queries

    /// Total time this sequence compiles to against `scene`, in scene-time
    /// units — answers "how long will this program take?" before playing.
    /// Errors exactly as [`compile`](Self::compile) would.
    pub fn duration(&self, scene: &crate::Scene) -> Result<f32, crate::CompileError> {
        Ok(self.compile(scene)?.total_duration)
    }
}

impl Default for Sequence {
    fn default() -> Self {
        // 5.0 world units / scene-time unit is an arbitrary placeholder default
        // velocity, not a calibrated limit; see `default_profile`.
        Self::new(5.0)
    }
}

