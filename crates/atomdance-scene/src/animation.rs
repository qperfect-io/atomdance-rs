// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

pub use crate::generated_enums::Easing;

impl Easing {
    /// Map a linear progress `t` in `[0, 1]` to an eased value.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::CubicIn => t * t * t,
            Easing::CubicOut => {
                let u = 1.0 - t;
                1.0 - u * u * u
            }
            Easing::CubicInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u * u / 2.0
                }
            }
            Easing::Step => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

/// Parameters for an animated transition of a visual property.
///
/// Used by the `animate_*` methods on [`Scene`](crate::Scene) for color,
/// opacity, intensity and camera changes. Positions do not use a
/// `Transition`: they move along a physical motion [`Profile`](crate::Profile).
///
/// ```
/// use atomdance_scene::{Atom, Color, Easing, Scene, Transition};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let atom = scene.add_atom(Atom::new(Vec3::ZERO));
///
/// // Fade the atom to red over 0.5 time units, starting 0.1 after the cursor.
/// let fade = Transition::new(0.5, Easing::CubicInOut).with_delay(0.1);
/// scene.animate_atom_color(atom, Color::RED, fade);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Transition {
    /// Length of the transition in scene time units.
    pub duration: f32,
    /// Easing applied to the transition's progress.
    pub easing: Easing,
    /// Wait before the transition starts, measured from the cursor.
    pub delay: f32,
}

impl Transition {
    /// A transition of `duration` with `easing` and no delay.
    pub fn new(duration: f32, easing: Easing) -> Self {
        Self {
            duration,
            easing,
            delay: 0.0,
        }
    }

    /// A zero-length transition: the value jumps at the cursor.
    pub fn instant() -> Self {
        Self {
            duration: 0.0,
            easing: Easing::Step,
            delay: 0.0,
        }
    }

    /// Set the wait before the transition starts.
    pub fn with_delay(mut self, delay: f32) -> Self {
        self.delay = delay;
        self
    }
}

impl Default for Transition {
    fn default() -> Self {
        Self::new(0.3, Easing::CubicInOut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_linear() {
        assert!((Easing::Linear.apply(0.5) - 0.5).abs() < 0.01);
    }

    #[test]
    fn easing_linear_boundaries() {
        assert!((Easing::Linear.apply(0.0) - 0.0).abs() < 0.01);
        assert!((Easing::Linear.apply(1.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn easing_cubic_in() {
        // t^3: 0.5^3 = 0.125
        assert!((Easing::CubicIn.apply(0.5) - 0.125).abs() < 0.01);
    }

    #[test]
    fn easing_cubic_out() {
        // 1 - (1-t)^3: 1 - 0.125 = 0.875
        assert!((Easing::CubicOut.apply(0.5) - 0.875).abs() < 0.01);
    }

    #[test]
    fn easing_cubic_in_out_boundaries() {
        assert!((Easing::CubicInOut.apply(0.0) - 0.0).abs() < 0.01);
        assert!((Easing::CubicInOut.apply(1.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn easing_cubic_in_out_midpoint() {
        assert!((Easing::CubicInOut.apply(0.5) - 0.5).abs() < 0.01);
    }

    #[test]
    fn easing_step_before_end() {
        assert!((Easing::Step.apply(0.99) - 0.0).abs() < 0.01);
    }

    #[test]
    fn easing_step_at_end() {
        assert!((Easing::Step.apply(1.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn easing_clamps_input() {
        assert!((Easing::Linear.apply(-0.5) - Easing::Linear.apply(0.0)).abs() < 0.01);
        assert!((Easing::Linear.apply(1.5) - Easing::Linear.apply(1.0)).abs() < 0.01);
    }

    #[test]
    fn transition_default() {
        let t = Transition::default();
        assert!((t.duration - 0.3).abs() < 0.01);
        assert_eq!(t.easing, Easing::CubicInOut);
    }

    #[test]
    fn transition_instant() {
        let t = Transition::instant();
        assert!((t.duration - 0.0).abs() < 0.01);
        assert_eq!(t.easing, Easing::Step);
    }

    #[test]
    fn transition_with_delay() {
        let t = Transition::new(1.0, Easing::Linear).with_delay(0.5);
        assert!((t.delay - 0.5).abs() < 0.01);
        assert!((t.duration - 1.0).abs() < 0.01);
        assert_eq!(t.easing, Easing::Linear);
    }
}