// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Displacement-native AOD scheduling: the timeline ops that drive a first-class
//! [`Aod`](crate::Aod) array over time, plus the pure state-fold and validation.
//!
//! An AOD's tone sets and on/off flag are its **base state**. A per-AOD ordered
//! list of [`AodOp`]s evolves that state:
//!
//! - [`AodOp::TurnOn`] instantiates the array with explicit tone sets (instant,
//!   or a fade-in over its duration).
//! - [`AodOp::SweepX`] / [`AodOp::SweepY`] displace each tone by a per-tone delta
//!   over a duration (relative — like a [`Move`](crate::SegmentKind::Move)).
//! - [`AodOp::Sweep`] displaces both axes together over one duration (a straight
//!   diagonal); an empty list leaves that axis still.
//! - [`AodOp::TurnOff`] darkens the array (instant, or a fade-out over its
//!   duration).
//!
//! The displayed state is `base ⊕ ops up to the cursor` ([`state_at`]). The op
//! sequence is well-formed only if it obeys the AOD state machine ([`validate`]):
//! you cannot turn off an array that is off, sweep one that is off, or sweep
//! with a delta count that does not match the live tone count. Turning on an
//! array that is already on is allowed: it replaces the tone sets, which is the
//! only way the tone count changes.
//!
//! ```
//! use atomdance_scene::aod_schedule::{state_at, validate, AodOp, AodState};
//! use atomdance_scene::{ConstantJerkParams, MotionProfile};
//!
//! // Turn a 2-tone x array on at t=0, sweep both tones +1 µm over t=1..2.
//! let profile = MotionProfile::ConstantJerk(ConstantJerkParams::from_duration(1.0, 1.0));
//! let ops = vec![
//!     AodOp::TurnOn { start: 0.0, duration: 0.0, x_tones: vec![0.0, 2.0], y_tones: vec![0.0] },
//!     AodOp::SweepX { start: 1.0, duration: 1.0, deltas: vec![1.0, 1.0], profile },
//! ];
//! let base = AodState::default(); // off, no tones
//! assert!(validate(&base, &ops).is_ok());
//!
//! // After the sweep the full delta is applied.
//! assert_eq!(state_at(&base, &ops, 3.0).x_tones, vec![1.0, 3.0]);
//! ```

/// Which tone axis a [`AodOp`] / error refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AodAxis {
    /// The x-tone axis.
    X,
    /// The y-tone axis.
    Y,
}

/// One scheduled AOD operation. `start` (and `duration`) are absolute scene-time.
/// Within an AOD lane the ops are kept ordered by `start`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AodOp {
    /// Instantiate the array with these tone offsets (from the AOD anchor) and
    /// turn it on. `duration > 0` fades the spots in.
    TurnOn {
        /// Absolute scene-time at which the op begins.
        start: f64,
        /// Fade-in time; `0` turns on instantly.
        duration: f64,
        /// X-tone offsets from the AOD anchor.
        x_tones: Vec<f32>,
        /// Y-tone offsets from the AOD anchor.
        y_tones: Vec<f32>,
    },
    /// Displace each x-tone by `deltas[i]` over `duration` (relative), shaped by
    /// `profile` (the unit progress curve, also inherited by carried atoms).
    SweepX {
        /// Absolute scene-time at which the op begins.
        start: f64,
        /// Sweep time.
        duration: f64,
        /// Per-tone displacement, one entry per live x-tone.
        deltas: Vec<f32>,
        /// Unit progress curve of the sweep.
        profile: crate::MotionProfile,
    },
    /// Displace each y-tone by `deltas[i]` over `duration` (relative).
    SweepY {
        /// Absolute scene-time at which the op begins.
        start: f64,
        /// Sweep time.
        duration: f64,
        /// Per-tone displacement, one entry per live y-tone.
        deltas: Vec<f32>,
        /// Unit progress curve of the sweep.
        profile: crate::MotionProfile,
    },
    /// Combined sweep: x-tones by `dx`, y-tones by `dy`, over `duration` (either
    /// list may be empty for a stationary axis).
    Sweep {
        /// Absolute scene-time at which the op begins.
        start: f64,
        /// Sweep time.
        duration: f64,
        /// Per-x-tone displacement; empty leaves the x axis still.
        dx: Vec<f32>,
        /// Per-y-tone displacement; empty leaves the y axis still.
        dy: Vec<f32>,
        /// Unit progress curve of the sweep.
        profile: crate::MotionProfile,
    },
    /// Turn the array off (the tones are forgotten until the next turn-on).
    /// `duration > 0` fades the spots out (drawn until the fade completes).
    TurnOff {
        /// Absolute scene-time at which the op begins.
        start: f64,
        /// Fade-out time; `0` turns off instantly.
        duration: f64,
    },
}

impl AodOp {
    /// Scene-time at which this op begins.
    pub fn start(&self) -> f64 {
        match self {
            AodOp::TurnOn { start, .. }
            | AodOp::SweepX { start, .. }
            | AodOp::SweepY { start, .. }
            | AodOp::Sweep { start, .. }
            | AodOp::TurnOff { start, .. } => *start,
        }
    }

    /// Scene-time at which this op finishes (sweeps span their duration; the
    /// instantaneous ops finish at `start`).
    pub fn end(&self) -> f64 {
        match self {
            AodOp::SweepX { start, duration, .. }
            | AodOp::SweepY { start, duration, .. }
            | AodOp::Sweep { start, duration, .. } => start + duration.max(0.0),
            _ => self.start(),
        }
    }

    /// View a timeline [`Segment`](crate::Segment) on an AOD track as an op.
    /// `None` for non-AOD segment kinds. AOD ops live in the normal timeline as
    /// segments; this is the evaluation/validation view over them.
    pub fn from_segment(seg: &crate::Segment) -> Option<AodOp> {
        use crate::SegmentKind as K;
        match &seg.kind {
            K::AodTurnOn { x_tones, y_tones } => Some(AodOp::TurnOn {
                start: seg.start,
                duration: seg.duration,
                x_tones: x_tones.clone(),
                y_tones: y_tones.clone(),
            }),
            K::AodSweepX { deltas, profile } => Some(AodOp::SweepX {
                start: seg.start,
                duration: seg.duration,
                deltas: deltas.clone(),
                profile: profile.clone(),
            }),
            K::AodSweepY { deltas, profile } => Some(AodOp::SweepY {
                start: seg.start,
                duration: seg.duration,
                deltas: deltas.clone(),
                profile: profile.clone(),
            }),
            K::AodSweep { dx, dy, profile } => Some(AodOp::Sweep {
                start: seg.start,
                duration: seg.duration,
                dx: dx.clone(),
                dy: dy.clone(),
                profile: profile.clone(),
            }),
            K::AodTurnOff => Some(AodOp::TurnOff { start: seg.start, duration: seg.duration }),
            _ => None,
        }
    }
}

/// The evaluated state of an AOD at an instant: whether it is on and, if so, its
/// current tone offsets (from the AOD anchor) including any in-progress sweep.
#[derive(Debug, Clone, PartialEq)]
pub struct AodState {
    /// Whether the array is on (also `true` while a timed turn-off fades out).
    pub enabled: bool,
    /// Current x-tone offsets from the AOD anchor.
    pub x_tones: Vec<f32>,
    /// Current y-tone offsets from the AOD anchor.
    pub y_tones: Vec<f32>,
    /// Spot brightness multiplier `0..=1` — `1` normally, ramping during a timed
    /// turn-on (fade in) or turn-off (fade out).
    pub opacity: f32,
}

impl Default for AodState {
    fn default() -> Self {
        Self { enabled: false, x_tones: Vec::new(), y_tones: Vec::new(), opacity: 1.0 }
    }
}

/// The state an AOD's timeline lane folds from: its authored on/off and tones,
/// at full brightness.
///
/// ```
/// use atomdance_scene::{Aod, AodState, TrapStyle};
/// use glam::Vec3;
///
/// let aod = Aod::grid(Vec3::ZERO, 2, 1, 2.0, TrapStyle::default());
/// let state = AodState::from(&aod);
/// assert_eq!(state.x_tones, vec![0.0, 2.0]);
/// assert_eq!(state.opacity, 1.0);
/// ```
impl From<&crate::Aod> for AodState {
    fn from(a: &crate::Aod) -> Self {
        Self { enabled: a.enabled, x_tones: a.x_tones.clone(), y_tones: a.y_tones.clone(), opacity: 1.0 }
    }
}

/// Why an AOD op sequence is not well-formed. `at` is the offending op's `start`.
#[derive(Debug, Clone, PartialEq)]
pub enum AodScheduleError {
    /// A turn-off on an array that is already off.
    TurnOffWhileOff {
        /// Start of the offending op.
        at: f64,
    },
    /// A sweep on an array that is off.
    SweepWhileOff {
        /// Start of the offending op.
        at: f64,
    },
    /// A sweep whose delta count differs from the live tone count on `axis`.
    ToneCountMismatch {
        /// Start of the offending op.
        at: f64,
        /// The axis whose counts differ.
        axis: AodAxis,
        /// Live tone count.
        expected: usize,
        /// Delta count in the sweep.
        got: usize,
    },
}


/// Fold `ops` (assumed ordered by `start`) onto `base` to get the AOD state at
/// time `t`. A sweep in flight interpolates each tone toward its delta along the
/// progress curve; once elapsed the full delta is applied.
pub fn state_at(base: &AodState, ops: &[AodOp], t: f64) -> AodState {
    state_bounded(base, ops, t, true)
}

/// Like [`state_at`] but evaluates the *half-open* instant `t`: ops that **begin
/// exactly at** `t` are excluded. A duration sweep contributes nothing at its own
/// start, so this differs from `state_at` only for instant ops (`TurnOn`/
/// `TurnOff`) landing on `t`. Carry uses it to read a tone at a *release*
/// boundary (the drop precedes any same-instant turn-off).
pub fn state_before(base: &AodState, ops: &[AodOp], t: f64) -> AodState {
    state_bounded(base, ops, t, false)
}

fn state_bounded(base: &AodState, ops: &[AodOp], t: f64, incl_at_t: bool) -> AodState {
    let mut s = base.clone();
    for op in ops {
        if op.start() > t || (!incl_at_t && op.start() >= t) {
            break;
        }
        match op {
            AodOp::TurnOn { start, duration, x_tones, y_tones } => {
                s.enabled = true;
                s.x_tones = x_tones.clone();
                s.y_tones = y_tones.clone();
                // Fade in over `duration`; full brightness once settled.
                s.opacity = if *duration > 0.0 && t < start + duration {
                    ((t - start) / duration).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
            }
            AodOp::TurnOff { start, duration } => {
                if *duration > 0.0 && t < start + duration {
                    // Still drawn, fading out.
                    s.enabled = true;
                    s.opacity = 1.0 - ((t - start) / duration).clamp(0.0, 1.0) as f32;
                } else {
                    s.enabled = false;
                    s.opacity = 0.0;
                }
            }
            AodOp::SweepX { start, duration, deltas, profile } => {
                let p = sweep_progress(*start, *duration, t, profile);
                apply_sweep(&mut s.x_tones, deltas, p);
            }
            AodOp::SweepY { start, duration, deltas, profile } => {
                let p = sweep_progress(*start, *duration, t, profile);
                apply_sweep(&mut s.y_tones, deltas, p);
            }
            AodOp::Sweep { start, duration, dx, dy, profile } => {
                let p = sweep_progress(*start, *duration, t, profile);
                apply_sweep(&mut s.x_tones, dx, p);
                apply_sweep(&mut s.y_tones, dy, p);
            }
        }
    }
    s
}

// Sweep progress at `t`: the chosen profile evaluated as a unit (distance- and
// duration-invariant) shape, so every tone arrives together and a carried atom —
// which inherits this same profile — stays glued to its tone throughout.
fn sweep_progress(start: f64, duration: f64, t: f64, profile: &crate::MotionProfile) -> f32 {
    if duration <= 0.0 || t >= start + duration {
        1.0
    } else {
        profile.eval_frac(((t - start) / duration) as f32, 1.0)
    }
}

fn apply_sweep(tones: &mut [f32], deltas: &[f32], p: f32) {
    for (tone, d) in tones.iter_mut().zip(deltas) {
        *tone += d * p;
    }
}

/// Check that `ops` (ordered by `start`) obey the AOD state machine, starting
/// from `base`. Returns the first violation, or `Ok(())` if well-formed.
pub fn validate(base: &AodState, ops: &[AodOp]) -> Result<(), AodScheduleError> {
    let mut on = base.enabled;
    let mut nx = base.x_tones.len();
    let mut ny = base.y_tones.len();
    for op in ops {
        match op {
            AodOp::TurnOn { x_tones, y_tones, .. } => {
                // Turning on an already-on array is allowed: it instantly
                // re-instantiates the tone sets (possibly changing their count).
                on = true;
                nx = x_tones.len();
                ny = y_tones.len();
            }
            AodOp::TurnOff { start, .. } => {
                if !on {
                    return Err(AodScheduleError::TurnOffWhileOff { at: *start });
                }
                on = false;
            }
            AodOp::SweepX { start, deltas, .. } => {
                check_sweep(on, *start, deltas.len(), nx, AodAxis::X)?;
            }
            AodOp::SweepY { start, deltas, .. } => {
                check_sweep(on, *start, deltas.len(), ny, AodAxis::Y)?;
            }
            AodOp::Sweep { start, dx, dy, .. } => {
                if !on {
                    return Err(AodScheduleError::SweepWhileOff { at: *start });
                }
                if !dx.is_empty() && dx.len() != nx {
                    return Err(AodScheduleError::ToneCountMismatch { at: *start, axis: AodAxis::X, expected: nx, got: dx.len() });
                }
                if !dy.is_empty() && dy.len() != ny {
                    return Err(AodScheduleError::ToneCountMismatch { at: *start, axis: AodAxis::Y, expected: ny, got: dy.len() });
                }
            }
        }
    }
    Ok(())
}

fn check_sweep(on: bool, at: f64, got: usize, expected: usize, axis: AodAxis) -> Result<(), AodScheduleError> {
    if !on {
        return Err(AodScheduleError::SweepWhileOff { at });
    }
    if got != expected {
        return Err(AodScheduleError::ToneCountMismatch { at, axis, expected, got });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn off() -> AodState {
        AodState::default()
    }

    // Default unit-shape sweep profile for tests.
    fn cj() -> crate::MotionProfile {
        crate::MotionProfile::ConstantJerk(crate::ConstantJerkParams::from_duration(1.0, 1.0))
    }

    #[test]
    fn turn_on_off_cycle_validates() {
        let ops = vec![
            AodOp::TurnOn { start: 1.0, duration: 0.0, x_tones: vec![0.0, 1.0, 2.0], y_tones: vec![0.0, 1.0] },
            AodOp::SweepX { start: 2.0, duration: 1.0, deltas: vec![0.5, 0.5, 0.5], profile: cj() },
            AodOp::TurnOff { start: 4.0, duration: 0.0 },
            AodOp::TurnOn { start: 5.0, duration: 0.0, x_tones: vec![0.0, 1.0], y_tones: vec![0.0, 1.0, 2.0] },
        ];
        assert_eq!(validate(&off(), &ops), Ok(()));
    }

    #[test]
    fn turn_on_while_on_just_resets_tones() {
        // Re-turning-on an on array is allowed (instant tone change), even with a
        // different tone count.
        let ops = vec![
            AodOp::TurnOn { start: 1.0, duration: 0.0, x_tones: vec![0.0], y_tones: vec![0.0] },
            AodOp::TurnOn { start: 2.0, duration: 0.0, x_tones: vec![0.0, 1.0, 2.0], y_tones: vec![0.0] },
            AodOp::SweepX { start: 3.0, duration: 1.0, deltas: vec![0.1, 0.2, 0.3], profile: cj() }, // matches new count
        ];
        assert_eq!(validate(&off(), &ops), Ok(()));
    }

    #[test]
    fn turn_on_off_fade_ramps_opacity() {
        let ops = vec![
            AodOp::TurnOn { start: 0.0, duration: 2.0, x_tones: vec![0.0], y_tones: vec![0.0] },
            AodOp::TurnOff { start: 4.0, duration: 2.0 },
        ];
        // Mid fade-in: enabled, half brightness.
        let s = state_at(&off(), &ops, 1.0);
        assert!(s.enabled && (s.opacity - 0.5).abs() < 1e-6, "{s:?}");
        // Settled on: full brightness.
        assert!((state_at(&off(), &ops, 3.0).opacity - 1.0).abs() < 1e-6);
        // Mid fade-out: still drawn, half brightness.
        let o = state_at(&off(), &ops, 5.0);
        assert!(o.enabled && (o.opacity - 0.5).abs() < 1e-6, "{o:?}");
        // After the fade-out: dark.
        assert!(!state_at(&off(), &ops, 6.5).enabled);
    }

    #[test]
    fn turn_off_while_off_is_error() {
        let ops = vec![AodOp::TurnOff { start: 1.0, duration: 0.0 }];
        assert_eq!(validate(&off(), &ops), Err(AodScheduleError::TurnOffWhileOff { at: 1.0 }));
    }

    #[test]
    fn sweep_while_off_is_error() {
        let ops = vec![AodOp::SweepX { start: 1.0, duration: 1.0, deltas: vec![0.5], profile: cj() }];
        assert_eq!(validate(&off(), &ops), Err(AodScheduleError::SweepWhileOff { at: 1.0 }));
    }

    #[test]
    fn sweep_with_wrong_tone_count_is_error() {
        let ops = vec![
            AodOp::TurnOn { start: 1.0, duration: 0.0, x_tones: vec![0.0, 1.0, 2.0], y_tones: vec![0.0, 1.0] },
            AodOp::SweepY { start: 2.0, duration: 1.0, deltas: vec![0.1, 0.2, 0.3], profile: cj() }, // 3 ≠ 2
        ];
        assert_eq!(
            validate(&off(), &ops),
            Err(AodScheduleError::ToneCountMismatch { at: 2.0, axis: AodAxis::Y, expected: 2, got: 3 })
        );
    }

    #[test]
    fn combined_sweep_moves_both_axes() {
        let base = AodState { enabled: true, x_tones: vec![0.0, 2.0], y_tones: vec![0.0], opacity: 1.0 };
        let ops = vec![AodOp::Sweep { start: 0.0, duration: 2.0, dx: vec![1.0, -1.0], dy: vec![0.5], profile: cj() }];
        assert_eq!(validate(&base, &ops), Ok(()));
        let done = state_at(&base, &ops, 2.0);
        assert_eq!(done.x_tones, vec![1.0, 1.0]);
        assert_eq!(done.y_tones, vec![0.5]);
        // Wrong y count is an error; an empty axis list is allowed (still axis).
        let bad = vec![AodOp::Sweep { start: 0.0, duration: 1.0, dx: vec![], dy: vec![0.1, 0.2], profile: cj() }];
        assert_eq!(
            validate(&base, &bad),
            Err(AodScheduleError::ToneCountMismatch { at: 0.0, axis: AodAxis::Y, expected: 1, got: 2 })
        );
    }

    #[test]
    fn state_folds_on_sweep_and_off() {
        let ops = vec![
            AodOp::TurnOn { start: 1.0, duration: 0.0, x_tones: vec![0.0, 2.0], y_tones: vec![0.0] },
            AodOp::SweepX { start: 2.0, duration: 2.0, deltas: vec![1.0, -1.0], profile: cj() },
            AodOp::TurnOff { start: 6.0, duration: 0.0 },
        ];
        // Before the first turn-on: off, no tones.
        assert!(!state_at(&off(), &ops, 0.5).enabled);
        // On, pre-sweep.
        let s = state_at(&off(), &ops, 1.5);
        assert!(s.enabled);
        assert_eq!(s.x_tones, vec![0.0, 2.0]);
        // Midway through the sweep (frac 0.5 → progress 0.5): each tone halfway.
        let mid = state_at(&off(), &ops, 3.0);
        assert!((mid.x_tones[0] - 0.5).abs() < 1e-6, "{:?}", mid.x_tones);
        assert!((mid.x_tones[1] - 1.5).abs() < 1e-6, "{:?}", mid.x_tones);
        // After the sweep: full deltas applied.
        let done = state_at(&off(), &ops, 5.0);
        assert_eq!(done.x_tones, vec![1.0, 1.0]);
        // After turn-off: dark.
        assert!(!state_at(&off(), &ops, 7.0).enabled);
    }
}
