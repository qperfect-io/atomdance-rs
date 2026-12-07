// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use crate::AnyRef;
use crate::timeline::Timeline;
use crate::trajectory::EventCategory;

/// A semantic event the cursor crossed during an [`advance`](crate::Scene::advance),
/// reported to the host via [`Scene::drain_timeline_events`](crate::Scene::drain_timeline_events).
/// A [`seek`](crate::Scene::seek) is silent and fires nothing.
///
/// This is the runtime counterpart of a [`DocEvent`](crate::trajectory::DocEvent)
/// or a [`Marker`](crate::sequence::Instruction::Marker) instruction. `target`
/// is the raw reference recorded at compile time; the host resolves it (it may
/// be a sequence-spawned ref that is not currently live).
#[derive(Debug, Clone)]
pub struct FiredEvent {
    /// Scene time of the event.
    pub time: f32,
    /// The event's label.
    pub label: String,
    /// The entity the event refers to, if any.
    pub target: Option<AnyRef>,
    /// What kind of event it is.
    pub category: EventCategory,
}

/// The active schedule and where we are in it.
///
/// This is document state — a pure function of the cursor — with no transport.
/// Speed and play/pause belong to a driver ([`Transport`]), not here: the scene
/// is a still at `cursor`, and something else decides how the cursor moves.
///
/// ```
/// use atomdance_scene::{Playhead, Timeline};
///
/// // An empty timeline has nothing left to play: progress is complete.
/// let playhead = Playhead::new(Timeline::new());
/// assert_eq!(playhead.cursor, 0.0);
/// assert_eq!(playhead.progress(), 1.0);
/// ```
#[derive(Debug, Clone)]
pub struct Playhead {
    /// The schedule being played.
    pub timeline: Timeline,
    /// Current cursor, in scene time-units.
    pub cursor: f32,
    /// `cursor` at the end of the previous step, to edge-detect which
    /// instantaneous events a forward step crossed. A silent `seek` resets it so
    /// a scrub does not replay history.
    pub(crate) prev_cursor: f32,
    /// Cleared until the first step, so an event at exactly `t = 0` fires once
    /// rather than being missed by the half-open crossing test.
    pub(crate) started: bool,
}

impl Playhead {
    /// A playhead at t = 0 on `timeline`.
    pub fn new(timeline: Timeline) -> Self {
        Self { timeline, cursor: 0.0, prev_cursor: 0.0, started: false }
    }

    /// Normalised progress `[0, 1]`.
    pub fn progress(&self) -> f32 {
        if self.timeline.total_duration > 0.0 {
            (self.cursor / self.timeline.total_duration).min(1.0)
        } else {
            1.0
        }
    }
}

/// Real-time playback controls, owned by a driver (e.g. the viewer).
///
/// The scene has no transport — it is a pure function of its cursor. A driver
/// holds a `Transport` and advances the scene's cursor over wall-clock time;
/// reaching the end simply stops the clock (there is no separate "finished"
/// state to get stuck in).
///
/// ```
/// use atomdance_scene::Transport;
///
/// // Double speed: one 0.5 s step moves the cursor 1.0 time-unit.
/// let mut transport = Transport { speed: 2.0, playing: true };
/// assert_eq!(transport.advance(0.0, 0.5, 10.0), 1.0);
///
/// // A step past the end clamps to the duration and stops the clock.
/// assert_eq!(transport.advance(9.5, 0.5, 10.0), 10.0);
/// assert!(!transport.playing);
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Transport {
    /// Scene time-units advanced per unit of (time-scaled) wall time.
    pub speed: f32,
    /// Whether the clock is running.
    pub playing: bool,
}

impl Default for Transport {
    fn default() -> Self {
        Self { speed: 1.0, playing: true }
    }
}

impl Transport {
    /// The cursor after one step of `dt` (already time-scaled) scene time-units.
    /// Clamps to `duration` and stops there (`playing = false`).
    pub fn advance(&mut self, cursor: f32, dt: f32, duration: f32) -> f32 {
        if !self.playing {
            return cursor;
        }
        let next = cursor + dt * self.speed;
        if next >= duration {
            self.playing = false;
            duration
        } else {
            next
        }
    }

    /// Flip between playing and paused, without rewinding (see
    /// [`Transport::play_pause`] for the rewinding variant).
    pub fn toggle(&mut self) {
        self.playing = !self.playing;
    }

    /// Start the clock. Starting at the end of the timeline rewinds `scene` to
    /// t = 0 first, so "play" after a finished run replays it.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene, Sequence, Transport};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let a = scene.add_atom(Atom::new(Vec3::ZERO));
    /// let mut seq = Sequence::new(1.0);
    /// seq.move_atom(a, Vec3::new(2.0, 0.0, 0.0));
    /// scene.append(&seq).unwrap();
    ///
    /// scene.seek(scene.timeline_duration());
    /// let mut transport = Transport { speed: 1.0, playing: false };
    /// transport.play(&mut scene);
    /// assert!(transport.playing);
    /// assert_eq!(scene.cursor(), 0.0);
    /// ```
    pub fn play(&mut self, scene: &mut crate::Scene) {
        self.playing = true;
        if scene.cursor() >= scene.timeline_duration() {
            scene.seek(0.0);
        }
    }

    /// Pause if playing, otherwise [`Transport::play`].
    pub fn play_pause(&mut self, scene: &mut crate::Scene) {
        if self.playing {
            self.playing = false;
        } else {
            self.play(scene);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Transport;

    #[test]
    fn paused_holds_the_cursor_running_advances_and_stops_at_the_end() {
        let mut t = Transport::default();
        assert!(t.playing);
        assert_eq!(t.advance(1.0, 0.5, 10.0), 1.5);

        t.toggle();
        assert_eq!(t.advance(1.5, 0.5, 10.0), 1.5, "paused: cursor frozen");

        t.toggle();
        // Reaching the end clamps and stops the clock — there is no separate
        // "finished" state to get stuck in.
        assert_eq!(t.advance(9.8, 1.0, 10.0), 10.0);
        assert!(!t.playing);
    }
}
