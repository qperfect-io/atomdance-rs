//! Axis tick helpers shared by rulers, timelines and Gantt charts: a "nice"
//! 1/2/5 × 10^k step, the label precision a step needs, and length labels
//! that switch between nm, µm, mm and m.
//!
//! ```
//! use atomdance_scene::ticks::{self, Round};
//!
//! // Ticks about 80 px apart on an axis drawn at 37 px per unit.
//! let step = ticks::nice_step(80.0 / 37.0, Round::Nearest);
//! assert_eq!(step, 2.0);
//! assert_eq!(ticks::format_tick(4.0, ticks::decimals_for_step(step)), "4");
//!
//! // Length labels pick the unit from the step, so neighbours share it.
//! assert_eq!(ticks::format_length(0.004, 0.002), "4 nm");
//! assert_eq!(ticks::format_length(1500.0, 500.0), "1500 µm");
//! assert_eq!(ticks::format_length(3000.0, 1000.0), "3 mm");
//! ```

/// How [`nice_step`] snaps a raw step to 1, 2, 5 or 10 × 10^k.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    /// The smallest nice step ≥ `raw`: ticks never get closer than asked.
    Up,
    /// The nice step nearest to `raw`.
    Nearest,
}

/// A 1/2/5 × 10^k step close to `raw`, rounded as `round` says. A
/// non-positive or non-finite `raw` gives 1.
pub fn nice_step(raw: f32, round: Round) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let mag = 10f32.powf(raw.log10().floor());
    let n = raw / mag;
    let [a, b, c] = match round {
        Round::Up => [1.0, 2.0, 5.0],
        Round::Nearest => [1.5, 3.5, 7.5],
    };
    let nice = if n <= a {
        1.0
    } else if n <= b {
        2.0
    } else if n <= c {
        5.0
    } else {
        10.0
    };
    nice * mag
}

/// Decimal places that tell apart ticks `step` apart (0 for steps ≥ 1, at
/// most 6).
pub fn decimals_for_step(step: f32) -> usize {
    if step >= 1.0 || !step.is_finite() || step <= 0.0 {
        0
    } else {
        (-step.log10().floor()).clamp(0.0, 6.0) as usize
    }
}

/// `value` with `decimals` places; values within 1e-6 of zero print as zero
/// (no `-0`).
pub fn format_tick(value: f32, decimals: usize) -> String {
    let v = if value.abs() < 1e-6 { 0.0 } else { value };
    format!("{v:.decimals$}")
}

/// A length label for `um` micrometres on an axis with ticks `step_um` apart.
/// The unit (nm, µm, mm, m) and the precision follow the step, so every tick
/// on the axis uses the same unit and neighbours never print the same text.
pub fn format_length(um: f32, step_um: f32) -> String {
    format_length_fine(um, step_um, step_um)
}

/// A length label in the unit [`format_length`] picks for `step_um`, but
/// precise enough to tell apart values `fine_um` apart. For a readout that
/// sits next to an axis, such as a cursor position, and must use the axis's
/// unit while showing more digits.
///
/// ```
/// use atomdance_scene::ticks;
///
/// // Ticks 20 µm apart, cursor read to 0.2 µm: still µm, not nm.
/// assert_eq!(ticks::format_length_fine(33.4, 20.0, 0.2), "33.4 µm");
/// ```
pub fn format_length_fine(um: f32, step_um: f32, fine_um: f32) -> String {
    let (per_unit_um, unit) = crate::helpers::nice_length_unit(step_um);
    let decimals = decimals_for_step(fine_um / per_unit_um);
    format!("{} {unit}", format_tick(um / per_unit_um, decimals))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_up_never_goes_below_raw() {
        assert_eq!(nice_step(1.0, Round::Up), 1.0);
        assert_eq!(nice_step(1.2, Round::Up), 2.0);
        assert_eq!(nice_step(5.1, Round::Up), 10.0);
        assert_eq!(nice_step(1.2, Round::Nearest), 1.0);
        assert_eq!(nice_step(f32::NAN, Round::Up), 1.0);
    }

    #[test]
    fn neighbouring_ticks_get_distinct_labels() {
        for step in [1e-5_f32, 2e-3, 0.05, 0.5, 2.0] {
            let d = decimals_for_step(step);
            assert_ne!(format_tick(3.0 * step, d), format_tick(4.0 * step, d), "step {step}");
        }
    }

    #[test]
    fn nanometre_axis_does_not_collapse_to_zero() {
        // 1 world unit = 1 nm, ticks 2 units apart.
        let labels: Vec<_> = (0..3).map(|i| format_length(i as f32 * 2e-3, 2e-3)).collect();
        assert_eq!(labels, ["0 nm", "2 nm", "4 nm"]);
    }
}
