// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! The authored baseline a timeline animates from.

use slotmap::SecondaryMap;

use crate::camera::Camera;
use crate::objects::{Aod, Group};
use crate::timeline::{ChannelKind, Timeline, TrackId};
use crate::{Atom, AtomId, AodId, Frame, GroupId, Shape, ShapeId, ShapeRef, Trap, TrapId};

/// The authored `t = 0` state of the scene's entities — what `seek` rewinds to
/// before replaying the timeline up to the cursor.
///
/// Keyed by the **live** entity ids rather than held as a second [`Frame`]. A
/// `Frame` carries its own `SlotMap`s, and those allocate independently of the
/// live ones: a transient sequence spawn takes (and frees) a live slot the base
/// never sees, so the next `add_*` lands on a different key in each map and
/// every baseline after it belongs to the wrong entity. A secondary map shares
/// the live keys by construction — a baseline is either present for an id or
/// absent, never mismatched.
///
/// Only animated state needs a baseline. Everything else a saved frame carries
/// (theme, background, units, object definitions) is read live; see
/// [`Scene::base_frame`](crate::Scene::base_frame).
#[derive(Default)]
pub(crate) struct BaseState {
    pub(crate) atoms: SecondaryMap<AtomId, Atom>,
    pub(crate) traps: SecondaryMap<TrapId, Trap>,
    pub(crate) shapes: SecondaryMap<ShapeId, Shape>,
    pub(crate) aods: SecondaryMap<AodId, Aod>,
    pub(crate) groups: SecondaryMap<GroupId, Group>,
    pub(crate) camera: Camera,
}

impl BaseState {
    /// Capture a frame's entity state as the authored baseline.
    ///
    /// Called when a timeline first attaches, so the frame holds no transient
    /// sequence-spawned entities yet — every entity in it is authored.
    pub(crate) fn capture(frame: &Frame) -> Self {
        Self {
            atoms: frame.atoms.iter().map(|(id, a)| (id, a.clone())).collect(),
            traps: frame.traps.iter().map(|(id, t)| (id, t.clone())).collect(),
            shapes: frame.shapes.iter().map(|(id, s)| (id, s.clone())).collect(),
            aods: frame.aods.iter().map(|(id, a)| (id, a.clone())).collect(),
            groups: frame.groups.iter().map(|(id, g)| (id, g.clone())).collect(),
            camera: frame.camera.clone(),
        }
    }

    /// Rewind the timeline-animated fields of every entity in `frame` that has
    /// a baseline. Fields the timeline never writes keep their current value,
    /// so an edit made after the timeline attached survives both a seek and a
    /// save. `timeline` tells which shapes have their colours animated.
    pub(crate) fn rewind(&self, frame: &mut Frame, timeline: Option<&Timeline>) {
        fn each<K: slotmap::Key, T: Rewind>(cur: &mut slotmap::SlotMap<K, T>, base: &SecondaryMap<K, T>) {
            for (id, b) in base {
                if let Some(c) = cur.get_mut(id) {
                    c.rewind(b);
                }
            }
        }
        each(&mut frame.atoms, &self.atoms);
        each(&mut frame.traps, &self.traps);
        each(&mut frame.shapes, &self.shapes);
        each(&mut frame.aods, &self.aods);
        // Only a colour-animated shape rewinds its colours; everything else keeps
        // edits made after the timeline was attached (fill, stroke, dash).
        for (id, track) in timeline.iter().flat_map(|tl| &tl.tracks) {
            let TrackId::Shape(ShapeRef::Scene(id)) = *id else { continue };
            if track.channel(ChannelKind::Color).is_empty() { continue }
            let (Some(cur), Some(s)) = (frame.shapes.get_mut(id), self.shapes.get(id)) else { continue };
            if let (Some(f), Some(b)) = (&mut cur.style.fill, s.style.fill) { *f = b; }
            if let (Some(k), Some(b)) = (&mut cur.style.stroke, s.style.stroke) { k.color = b.color; }
        }
        frame.camera.mode = self.camera.mode;
    }
}

/// The fields of an entity a timeline animates, which `seek` rewinds to the
/// baseline before replaying.
pub(crate) trait Rewind {
    fn rewind(&mut self, base: &Self);
}

impl Rewind for Atom {
    fn rewind(&mut self, base: &Self) {
        self.position = base.position;
        self.visible = base.visible;
        self.style.opacity = base.style.opacity;
        self.style.color = base.style.color;
    }
}

impl Rewind for Trap {
    fn rewind(&mut self, base: &Self) {
        self.position = base.position;
        self.visible = base.visible;
        self.intensity = base.intensity;
        self.style.color = base.style.color;
    }
}

impl Rewind for Shape {
    fn rewind(&mut self, base: &Self) {
        self.visible = base.visible;
        self.style.opacity = base.style.opacity;
    }
}

impl Rewind for Aod {
    fn rewind(&mut self, base: &Self) {
        self.enabled = base.enabled;
        self.visible = base.visible;
        self.x_tones.clone_from(&base.x_tones);
        self.y_tones.clone_from(&base.y_tones);
        self.style.color = base.style.color;
    }
}

// A group's motion lives on its track; the group itself has nothing animated.
impl Rewind for Group {
    fn rewind(&mut self, _base: &Self) {}
}
