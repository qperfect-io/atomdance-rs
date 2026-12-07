// Copyright (c) 2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! A user-supplied Gantt chart shown alongside the scene: the program a
//! scheduler produced, laid out as lanes of timed operations.
//!
//! AtomDance does not interpret the chart. It does not check it against the
//! scene or drive any animation from it; it only draws it, with the playback
//! cursor running across it. The producer decides what a lane is (a zone, an
//! AOD, a laser, a qubit) and what each operation means.
//!
//! The chart is saved with the scene. The player shows it in a panel under the
//! view, and [`HudGantt`](crate::HudGantt) draws it into exported images and
//! videos.

use crate::Color;

/// Colours of one operation's bar. Each `None` falls back to a default: the
/// fill cycles through the theme's zone colours by lane, the outline is off,
/// and the title contrasts with the fill.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GanttStyle {
    /// Bar fill.
    #[cfg_attr(feature = "serde", serde(default))]
    pub fill: Option<Color>,
    /// Bar outline.
    #[cfg_attr(feature = "serde", serde(default))]
    pub stroke: Option<Color>,
    /// Title colour.
    #[cfg_attr(feature = "serde", serde(default))]
    pub text: Option<Color>,
}

/// One timed operation on a lane, from `start` to `end` in scene time (the
/// clock the playback cursor runs on).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GanttOp {
    /// Scene time the operation starts.
    pub start: f32,
    /// Scene time the operation ends.
    pub end: f32,
    /// Short name, drawn inside the bar when it fits.
    pub title: String,
    /// Longer text shown on hover in the player. May be empty.
    #[cfg_attr(feature = "serde", serde(default))]
    pub description: String,
    /// Bar colours.
    #[cfg_attr(feature = "serde", serde(default))]
    pub style: GanttStyle,
}

impl GanttOp {
    /// An operation with default colours and no description.
    pub fn new(start: f32, end: f32, title: impl Into<String>) -> Self {
        Self {
            start,
            end,
            title: title.into(),
            description: String::new(),
            style: GanttStyle::default(),
        }
    }

    /// Set the hover text.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = text.into();
        self
    }

    /// Set the bar colours.
    pub fn style(mut self, style: GanttStyle) -> Self {
        self.style = style;
        self
    }
}

/// A named row of operations. Operations may overlap; they are drawn in order.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GanttLane {
    /// Lane label, drawn at the left of the row.
    pub name: String,
    /// The lane's operations.
    #[cfg_attr(feature = "serde", serde(default))]
    pub ops: Vec<GanttOp>,
}

impl GanttLane {
    /// An empty lane called `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ops: Vec::new(),
        }
    }

    /// Append an operation.
    pub fn op(mut self, op: GanttOp) -> Self {
        self.ops.push(op);
        self
    }
}

/// Lanes of timed operations, drawn top to bottom in order.
///
/// ```
/// use atomdance_scene::{Color, Gantt, GanttLane, GanttOp, GanttStyle, Scene};
///
/// let mut scene = Scene::new();
/// scene.set_time_unit("µs", 1.0);
/// let gantt = Gantt::new()
///     .lane(GanttLane::new("AOD 0")
///         .op(GanttOp::new(0.0, 40.0, "move").description("row 2 → entangling zone")))
///     .lane(GanttLane::new("Rydberg")
///         .op(GanttOp::new(45.0, 46.0, "CZ").style(GanttStyle {
///             fill: Some(Color::hex(0xb07cffff)),
///             ..Default::default()
///         })));
/// scene.set_gantt(gantt).unwrap();
/// assert_eq!(scene.gantt().end(), 46.0);
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Gantt {
    /// The lanes, top to bottom.
    #[cfg_attr(feature = "serde", serde(default))]
    pub lanes: Vec<GanttLane>,
}

impl Gantt {
    /// An empty chart.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a lane.
    pub fn lane(mut self, lane: GanttLane) -> Self {
        self.lanes.push(lane);
        self
    }

    /// True when there are no lanes.
    pub fn is_empty(&self) -> bool {
        self.lanes.is_empty()
    }

    /// The latest `end` over all operations, or 0 without any.
    pub fn end(&self) -> f32 {
        self.ops().map(|(_, op)| op.end).fold(0.0, f32::max)
    }

    /// Every operation with the index of its lane.
    pub fn ops(&self) -> impl Iterator<Item = (usize, &GanttOp)> {
        self.lanes
            .iter()
            .enumerate()
            .flat_map(|(i, lane)| lane.ops.iter().map(move |op| (i, op)))
    }

    /// Check that every operation has finite times with `start ≤ end`.
    pub fn validate(&self) -> Result<(), GanttError> {
        for (lane, l) in self.lanes.iter().enumerate() {
            for (op, o) in l.ops.iter().enumerate() {
                if !(o.start.is_finite() && o.end.is_finite() && o.start <= o.end) {
                    return Err(GanttError {
                        lane,
                        op,
                        start: o.start,
                        end: o.end,
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(feature = "serde")]
impl Gantt {
    /// Serialise to JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Parse from JSON. Colours are `{"r": .., "g": .., "b": .., "a": ..}`
    /// in 0–1; `description`, `style` and `ops` may be omitted.
    ///
    /// ```
    /// let g = atomdance_scene::Gantt::from_json(
    ///     r#"{"lanes": [{"name": "SLM", "ops": [{"start": 0, "end": 2, "title": "load"}]}]}"#,
    /// ).unwrap();
    /// assert_eq!(g.lanes[0].ops[0].title, "load");
    /// ```
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
}

/// An operation [`Gantt::validate`] rejected: a non-finite time or `start > end`.
#[derive(Debug, Clone, PartialEq)]
pub struct GanttError {
    /// Index of the lane holding the operation.
    pub lane: usize,
    /// Index of the operation within its lane.
    pub op: usize,
    /// The operation's start.
    pub start: f32,
    /// The operation's end.
    pub end: f32,
}

impl std::fmt::Display for GanttError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "gantt lane {} op {}: start {} and end {} must be finite with start <= end",
            self.lane, self.op, self.start, self.end
        )
    }
}

impl std::error::Error for GanttError {}

impl crate::Scene {
    /// The Gantt chart shown alongside the scene. Empty unless one was set.
    pub fn gantt(&self) -> &Gantt {
        &self.evaluated.gantt
    }

    /// Replace the Gantt chart. `Gantt::default()` removes it. A chart with an
    /// invalid operation is rejected and the current one kept.
    pub fn set_gantt(&mut self, gantt: Gantt) -> Result<(), GanttError> {
        gantt.validate()?;
        self.evaluated.gantt = gantt;
        Ok(())
    }

    /// The default fill of lane `lane`: the theme's zone colours in turn.
    pub fn gantt_lane_color(&self, lane: usize) -> Color {
        let cycle = &self.theme().zone_cycle;
        if cycle.is_empty() {
            Color::rgb(0.5, 0.5, 0.5)
        } else {
            cycle[lane % cycle.len()]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scene;

    #[test]
    fn rejects_backwards_and_nan_ops() {
        let mut scene = Scene::new();
        let ok = Gantt::new().lane(GanttLane::new("a").op(GanttOp::new(1.0, 2.0, "x")));
        scene.set_gantt(ok.clone()).unwrap();
        let bad = Gantt::new().lane(
            GanttLane::new("a")
                .op(GanttOp::new(0.0, 1.0, "x"))
                .op(GanttOp::new(3.0, 2.0, "y")),
        );
        assert_eq!(
            scene.set_gantt(bad).unwrap_err(),
            GanttError {
                lane: 0,
                op: 1,
                start: 3.0,
                end: 2.0
            }
        );
        let nan = Gantt::new().lane(GanttLane::new("a").op(GanttOp::new(f32::NAN, 1.0, "x")));
        assert!(scene.set_gantt(nan).is_err());
        assert_eq!(scene.gantt(), &ok, "a rejected chart keeps the old one");
    }

    #[cfg(feature = "serde")]
    #[test]
    fn json_round_trip_and_defaults() {
        let g = Gantt::from_json(
            r#"{"lanes":[{"name":"L","ops":[{"start":0,"end":1,"title":"t",
            "style":{"fill":{"r":1,"g":0,"b":0,"a":1}}}]},{"name":"empty"}]}"#,
        )
        .unwrap();
        assert_eq!(
            g.lanes[0].ops[0].style.fill,
            Some(Color::rgba(1.0, 0.0, 0.0, 1.0))
        );
        assert!(g.lanes[1].ops.is_empty());
        assert_eq!(Gantt::from_json(&g.to_json().unwrap()).unwrap(), g);
    }
}
