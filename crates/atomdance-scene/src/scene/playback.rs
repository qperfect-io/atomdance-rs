// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Timeline playback: appending schedules, the `seek` / `advance` cursor
//! verbs, commit / stop / reset, and `apply_timeline`, which derives the
//! displayed frame from the base and the timeline at the cursor.

use std::collections::HashMap;

use glam::Vec3;
use slotmap::{KeyData, SlotMap};

use super::base::BaseState;
use super::Scene;
use crate::objects::SceneObject;
use crate::playback::{FiredEvent, Playhead};
use crate::timeline::{
    ChannelKind, EventSegment, Segment, SegmentKind, SpawnTemplate, StepInfo, Timeline, Track,
    TrackId,
};
use crate::trajectory::{
    DocEntityKind, EntityId, Trajectory, TrajectoryError, TrajectoryReport,
    TRAJECTORY_SCHEMA_VERSION,
};
use crate::{
    AnyRef, Atom, AtomId, AtomRef, Camera, CameraMode, SeqAtomId, SeqShapeId, SeqTrapId, Shape,
    ShapeId, ShapeRef, Trap, TrapId, TrapRef,
};

// Two instruction times closer than this are the same instruction.
const INSTRUCTION_EPS: f32 = 1e-5;

impl Scene {
    /// Restore the live entity maps to the authored baseline and drop every
    /// currently-live sequence-spawned entity. The caller replays the timeline
    /// afterwards to re-materialize the spawns and properties due at the cursor.
    ///
    /// Scene-owned entities keep their identity (only their animated fields are
    /// rewound), so handles returned by `add_*` stay valid across seeks.
    fn restore_base(&mut self) {
        for (_, id) in self.live_seq_atoms.drain() { self.evaluated.atoms.remove(id); }
        for (_, id) in self.live_seq_traps.drain() { self.evaluated.traps.remove(id); }
        for (_, id) in self.live_seq_shapes.drain() { self.evaluated.shapes.remove(id); }

        if let Some(base) = &self.base {
            base.rewind(&mut self.evaluated, self.playhead.as_ref().map(|pb| &pb.timeline));
        }
    }

    /// Compile a [`Sequence`](crate::Sequence) seeded from the schedule's
    /// end-state and append it to the session (see
    /// [`append_timeline`](Self::append_timeline)).
    ///
    /// This is the recommended entry point: because the sequence is compiled
    /// against the derived end-state, chained `append` calls continue from one
    /// another instead of re-reading stale live positions.
    ///
    /// Appending only extends the schedule; it starts no clock. A driver (the
    /// viewer) or an explicit [`seek`](Self::seek) shows the result.
    pub fn append(&mut self, seq: &crate::Sequence) -> Result<(), crate::CompileError> {
        if self.playhead.is_some() {
            // Seed the new segment from the end-state of what's queued so far.
            self.seek(self.timeline_duration());
        }
        let timeline = seq.compile(self)?;
        self.extend_timeline(timeline);
        Ok(())
    }

    /// Append a pre-compiled [`Timeline`] to the session, the second authoring
    /// entry point alongside [`append`](Self::append).
    pub fn append_timeline(&mut self, timeline: Timeline) {
        self.extend_timeline(timeline);
    }

    fn extend_timeline(&mut self, timeline: Timeline) {
        if self.playhead.is_none() {
            self.base = Some(BaseState::capture(&self.evaluated));
            let timeline = self.ingest_timeline(timeline, 0.0);
            self.playhead = Some(Playhead::new(timeline));
            return;
        }

        // Append after the current end, seeded from the end-state.
        let offset = self.playhead.as_ref().map_or(0.0, |pb| pb.timeline.end());
        self.seek(offset as f32);
        let timeline = self.ingest_timeline(timeline, offset);
        let pb = self.playhead.as_mut().expect("playhead present");
        merge_timeline(&mut pb.timeline, timeline);
        // The cursor sits at the join; a forward step edge-detects the new
        // segment's events from here.
        pb.prev_cursor = offset as f32;
    }

    /// Remap a freshly compiled timeline's local spawn handles into this
    /// scene's document-scoped namespace and shift every time past `offset`.
    ///
    /// Segments no longer carry entity refs — the [`TrackId`] key does — so
    /// remapping only rekeys sequence-owned tracks (and their spawn templates).
    fn ingest_timeline(&mut self, timeline: Timeline, offset: f64) -> Timeline {
        let mut atoms: HashMap<SeqAtomId, SeqAtomId> = HashMap::new();
        let mut traps: HashMap<SeqTrapId, SeqTrapId> = HashMap::new();
        let mut shapes: HashMap<SeqShapeId, SeqShapeId> = HashMap::new();

        // Segments shift exactly; the f32 bookkeeping (steps, events, spawn
        // times) takes the rounded offset.
        let offset32 = offset as f32;
        let mut out = Timeline::new();
        out.total_duration = crate::timeline::end_f32(f64::from(timeline.total_duration) + offset);
        out.steps = timeline
            .steps
            .into_iter()
            .map(|mut s| {
                s.start_time += offset32;
                s
            })
            .collect();

        for (id, mut track) in timeline.tracks {
            let new_id = remap_track_id(id, self, &mut atoms, &mut traps, &mut shapes);
            track.owner = new_id;
            for segs in track.channels.values_mut() {
                for seg in segs.iter_mut() {
                    shift_segment(seg, offset);
                }
            }
            if let Some(sp) = &mut track.spawn {
                remap_spawn_template(&mut sp.template, self, &mut atoms, &mut traps, &mut shapes);
                sp.time += offset32;
            }
            if let Some(dt) = &mut track.despawn {
                *dt += offset32;
            }
            out.tracks.insert(new_id, track);
        }

        for mut ev in timeline.events {
            ev.time += offset32;
            if let Some(t) = &mut ev.target {
                map_any_ref(t, self, &mut atoms, &mut traps, &mut shapes);
            }
            out.events.push(ev);
        }
        // A timeline saved before the end was rounded up can end short of its last segment.
        out.total_duration = out.total_duration.max(crate::timeline::end_f32(out.end()));
        out
    }

    /// Drop the active timeline, keeping the base figure (author mode).
    pub fn stop_timeline(&mut self) {
        self.reset_playback();
    }

    /// Collapse the session: bake the currently displayed frame into a fresh
    /// base and clear all timeline history. Spawned entities become permanent
    /// scene-owned entities. Useful to keep a long REPL session bounded.
    pub fn commit(&mut self) {
        if self.playhead.is_some() {
            self.seek(self.timeline_duration());
        }
        self.stop();
    }

    /// Like [`commit`](Self::commit) but bakes the frame at the *current*
    /// cursor instead of fast-forwarding to the end.
    ///
    /// Recorded trajectories are kept: the baked atoms keep their ids.
    pub fn stop(&mut self) {
        self.drop_schedule();
    }

    /// Current cursor in scene time-units (0 with no timeline).
    pub fn cursor(&self) -> f32 {
        self.playhead.as_ref().map_or(0.0, |pb| pb.cursor)
    }

    /// Resolve a document-scoped spawn handle to its live atom key, if the
    /// entity is currently materialized at the cursor.
    pub fn resolve_atom(&self, handle: SeqAtomId) -> Option<AtomId> {
        self.live_seq_atoms.get(&handle).copied()
    }
    /// Trap analogue of [`resolve_atom`](Self::resolve_atom).
    pub fn resolve_trap(&self, handle: SeqTrapId) -> Option<TrapId> {
        self.live_seq_traps.get(&handle).copied()
    }
    /// Shape analogue of [`resolve_atom`](Self::resolve_atom).
    pub fn resolve_shape(&self, handle: SeqShapeId) -> Option<ShapeId> {
        self.live_seq_shapes.get(&handle).copied()
    }

    /// Map a live [`AtomId`] back to the reference that owns its track: an
    /// [`AtomRef::Seq`] when the id belongs to a currently-materialized spawned
    /// atom, else [`AtomRef::Scene`]. Authoring layers (the composer) use this so
    /// edits land on the spawned entity's stable track rather than its transient
    /// per-seek key.
    // ponytail: linear scan over live spawns; the live set is the *concurrent*
    // entity count, which is small by design. Invert into a map if it ever shows.
    pub fn atom_ref(&self, id: AtomId) -> AtomRef {
        self.live_seq_atoms
            .iter()
            .find(|&(_, &live)| live == id)
            .map_or(AtomRef::Scene(id), |(&sid, _)| AtomRef::Seq(sid))
    }
    /// Trap analogue of [`atom_ref`](Self::atom_ref).
    pub fn trap_ref(&self, id: TrapId) -> TrapRef {
        self.live_seq_traps
            .iter()
            .find(|&(_, &live)| live == id)
            .map_or(TrapRef::Scene(id), |(&sid, _)| TrapRef::Seq(sid))
    }
    /// Shape analogue of [`atom_ref`](Self::atom_ref).
    pub fn shape_ref(&self, id: ShapeId) -> ShapeRef {
        self.live_seq_shapes
            .iter()
            .find(|&(_, &live)| live == id)
            .map_or(ShapeRef::Scene(id), |(&sid, _)| ShapeRef::Seq(sid))
    }

    /// Play a [`Trajectory`](crate::trajectory::Trajectory) document — sampled
    /// positions exported by a simulator — by piecewise-linear interpolation,
    /// bypassing the sequence compiler.
    ///
    /// Each track binds to a live scene entity via its target key (or label);
    /// tracks that don't resolve, or whose samples are empty/mismatched, are
    /// skipped and reported in the returned [`TrajectoryReport`] rather than
    /// failing the whole document. The document's units are adopted (time unit
    /// always; length label only if the scene has none). Seek and reset behave
    /// exactly as for a compiled timeline.
    ///
    /// Returns `Err` only when the document's schema version is newer than this
    /// build understands.
    ///
    /// ```
    /// # use atomdance_scene::*;
    /// # use atomdance_scene::trajectory::*;
    /// # use glam::Vec3;
    /// let mut scene = Scene::new();
    /// let atom = scene.add_atom(Atom::new(Vec3::ZERO));
    /// let mut doc = Trajectory::new();
    /// doc.tracks.push(TrajectoryTrack {
    ///     target: EntityId::atom(scene.atom_key(atom)),
    ///     times: vec![0.0, 2.0],
    ///     positions: vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)],
    /// });
    /// let report = scene.play_trajectory(&doc).unwrap();
    /// assert_eq!(report.resolved, 1);
    /// scene.advance(1.0);
    /// assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(2.0, 0.0, 0.0));
    /// ```
    pub fn play_trajectory(
        &mut self,
        doc: &Trajectory,
    ) -> Result<TrajectoryReport, TrajectoryError> {
        if doc.schema_version > TRAJECTORY_SCHEMA_VERSION {
            return Err(TrajectoryError::UnsupportedSchema(doc.schema_version));
        }

        // Adopt the document's time unit (informational; drives nothing
        // geometric). A trajectory's length unit is a label only and the scene
        // now models length as a µm scale factor, so it is not adopted here.
        if let Some(time) = &doc.units.time {
            self.set_time_unit(time.clone(), doc.units.time_us.unwrap_or(1.0));
        } else if let Some(us) = doc.units.time_us {
            self.evaluated.time_unit_us = Some(us);
        }

        let mut report = TrajectoryReport::default();
        let mut timeline = Timeline::new();
        let mut total = 0.0f32;

        for (i, track) in doc.tracks.iter().enumerate() {
            let Some(owner) = self.resolve_doc_track(&track.target) else {
                report.unresolved += 1;
                report.warnings.push(format!("track {i}: target not found in scene"));
                continue;
            };
            if track.times.is_empty() {
                report.unresolved += 1;
                report.warnings.push(format!("track {i}: no samples"));
                continue;
            }
            if track.times.len() != track.positions.len() {
                report.unresolved += 1;
                report.warnings.push(format!(
                    "track {i}: {} times but {} positions",
                    track.times.len(),
                    track.positions.len()
                ));
                continue;
            }
            // eval relies on sorted times. Sim output is usually monotonic;
            // sort jointly only when it isn't, and say so.
            let mut pairs: Vec<(f32, Vec3)> =
                track.times.iter().copied().zip(track.positions.iter().copied()).collect();
            if !pairs.windows(2).all(|w| w[0].0 <= w[1].0) {
                pairs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                report.warnings.push(format!("track {i}: times were not monotonic; sorted"));
            }
            let times: Vec<f32> = pairs.iter().map(|p| p.0).collect();
            let positions: Vec<Vec3> = pairs.iter().map(|p| p.1).collect();
            let start = times.first().copied().unwrap_or(0.0);
            let end = times.last().copied().unwrap_or(start);
            total = total.max(end);
            timeline.track_mut(owner).push(ChannelKind::Motion, Segment {
                start: f64::from(start),
                duration: f64::from(end) - f64::from(start),
                kind: SegmentKind::Sampled { times, positions },
            });
            report.resolved += 1;
        }

        // Events and measurements both become non-mutating markers.
        for ev in doc.all_events() {
            let target = ev.target.as_ref().and_then(|t| self.resolve_doc_any(t));
            total = total.max(ev.time);
            timeline.events.push(EventSegment {
                time: ev.time,
                label: ev.label.clone(),
                target,
                category: ev.category,
            });
        }

        // Keyframe steps at distinct event times so a scrub bar can tick them;
        // a single spanning step when there are no events.
        let mut event_times: Vec<f32> = timeline.events.iter().map(|e| e.time).collect();
        event_times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        event_times.dedup();
        timeline.steps = if event_times.is_empty() {
            vec![StepInfo { index: 0, start_time: 0.0, duration: total }]
        } else {
            event_times
                .iter()
                .enumerate()
                .map(|(idx, &start)| {
                    let end = event_times.get(idx + 1).copied().unwrap_or(total);
                    StepInfo { index: idx, start_time: start, duration: (end - start).max(0.0) }
                })
                .collect()
        };
        timeline.total_duration = total;

        self.pending_events.clear();
        self.extend_timeline(timeline);
        Ok(report)
    }

    /// Take the events the active timeline has crossed since the last drain.
    ///
    /// Events fire once, as playback advances past their time during
    /// [`advance`](Self::advance) — never on re-application of the same instant, and
    /// not retroactively when seeking. Poll this each frame to react to
    /// markers / measurement points.
    pub fn drain_timeline_events(&mut self) -> Vec<FiredEvent> {
        std::mem::take(&mut self.pending_events)
    }

    /// Resolve a document target to a live atom handle (by key, then by label).
    fn resolve_doc_atom_id(&self, id: &EntityId) -> Option<AtomId> {
        if let Some(key) = id.key {
            let aid = AtomId::from(KeyData::from_ffi(key));
            if self.evaluated.atoms.contains_key(aid) {
                return Some(aid);
            }
        }
        if let Some(name) = &id.name {
            return self
                .evaluated
                .atoms
                .iter()
                .find(|(_, a)| a.style.label.as_ref().map(|l| l.text.as_str()) == Some(name.as_str()))
                .map(|(k, _)| k);
        }
        None
    }

    /// Resolve a document target to a live trap handle (by key, then by label).
    fn resolve_doc_trap_id(&self, id: &EntityId) -> Option<TrapId> {
        if let Some(key) = id.key {
            let tid = TrapId::from(KeyData::from_ffi(key));
            if self.evaluated.traps.contains_key(tid) {
                return Some(tid);
            }
        }
        if let Some(name) = &id.name {
            return self
                .evaluated
                .traps
                .iter()
                .find(|(_, t)| t.style.label.as_ref().map(|l| l.text.as_str()) == Some(name.as_str()))
                .map(|(k, _)| k);
        }
        None
    }

    /// Resolve a document target to the track of a live scene-owned entity:
    /// by FFI key first, then by label text. `None` when nothing matches.
    ///
    /// ```
    /// use atomdance_scene::{Atom, AtomRef, EntityId, EntityLabel, Scene, TrackId};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let mut atom = Atom::new(Vec3::ZERO);
    /// atom.style.label = Some(EntityLabel::new("q0"));
    /// let a = scene.add_atom(atom);
    /// let by_key = scene.resolve_doc_track(&EntityId::atom(scene.atom_key(a)));
    /// let by_label = scene.resolve_doc_track(&EntityId::atom_named("q0"));
    /// assert_eq!(by_key, Some(TrackId::Atom(AtomRef::Scene(a))));
    /// assert_eq!(by_label, by_key);
    /// ```
    pub fn resolve_doc_track(&self, id: &EntityId) -> Option<TrackId> {
        match id.kind {
            DocEntityKind::Atom => {
                self.resolve_doc_atom_id(id).map(|a| TrackId::Atom(AtomRef::Scene(a)))
            }
            DocEntityKind::Trap => {
                self.resolve_doc_trap_id(id).map(|t| TrackId::Trap(TrapRef::Scene(t)))
            }
        }
    }

    fn resolve_doc_any(&self, id: &EntityId) -> Option<AnyRef> {
        match id.kind {
            DocEntityKind::Atom => {
                self.resolve_doc_atom_id(id).map(|a| AnyRef::Atom(AtomRef::Scene(a)))
            }
            DocEntityKind::Trap => {
                self.resolve_doc_trap_id(id).map(|t| AnyRef::Trap(TrapRef::Scene(t)))
            }
        }
    }

    /// Remove the timeline, rewind scene-owned entities to the base figure,
    /// drop any sequence-spawned entities, and clear trajectories.
    pub fn reset_playback(&mut self) {
        self.restore_base();
        self.drop_schedule();
        self.trajectories.clear();
    }

    /// Recompute the evaluated frame at the current cursor: rewind scene-owned
    /// entities to the base, drop live spawns, replay the timeline up to the
    /// cursor, and rebuild gate overlays. Idempotent; the shared core of `seek`
    /// and `advance_to`.
    pub(super) fn refresh(&mut self) {
        self.restore_base();
        self.binding_conflicts = apply_timeline(
            &self.playhead,
            &mut self.evaluated.atoms,
            &mut self.evaluated.traps,
            &mut self.evaluated.shapes,
            &mut self.evaluated.camera,
            &mut self.evaluated.aods,
            &mut self.live_seq_atoms,
            &mut self.live_seq_traps,
            &mut self.live_seq_shapes,
            &self.evaluated.theme,
            self.base.as_ref(),
        );
        self.rebuild_gate_overlays();
        self.rebuild_path_overlays();
    }

    /// Move the cursor to `time` and recompute the evaluated frame.
    ///
    /// This is the scene's only cursor verb, and its output is a pure function of
    /// `time` — seeking backward or forward yields identical frames. It is
    /// *silent*: crossing an event does not fire it (a scrub must not replay
    /// history) and trajectories are not sampled. Real-time drivers call
    /// [`advance_to`](Self::advance_to) instead to also fire events and sample.
    ///
    /// Edits at the cursor (`teleport_*`, `*_at`, `fire_gate_at`) only extend
    /// the schedule; the displayed frame shows them after the next seek, so
    /// `seek(cursor())` after a batch of edits.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let a = scene.add_atom(Atom::new(Vec3::ZERO));
    /// scene.teleport_atom(a, Vec3::new(3.0, 0.0, 0.0));
    /// assert_eq!(scene.atom(a).unwrap().position, Vec3::ZERO);
    /// scene.seek(scene.cursor());
    /// assert_eq!(scene.atom(a).unwrap().position, Vec3::new(3.0, 0.0, 0.0));
    /// ```
    pub fn seek(&mut self, time: f32) {
        if let Some(pb) = &mut self.playhead {
            pb.cursor = time.clamp(0.0, pb.timeline.total_duration);
            pb.prev_cursor = pb.cursor;
            pb.started = true;
        }
        self.refresh();
    }

    /// Advance the cursor forward to `time` as a playback step: recompute the
    /// evaluated frame, fire the events crossed in `(prev, time]`, and sample
    /// trajectories. A driver applies its own speed and calls this each frame;
    /// [`advance`](Self::advance) is the relative-step convenience over it.
    pub fn advance_to(&mut self, time: f32) {
        let mut fired: Vec<FiredEvent> = Vec::new();
        if let Some(pb) = &mut self.playhead {
            let from = pb.prev_cursor;
            let to = time.clamp(0.0, pb.timeline.total_duration);
            // Half-open `(from, to]` so an event does not re-fire next step —
            // except on the first step, where the low end is inclusive so a
            // marker at exactly `t = 0` still fires.
            let inclusive_low = !pb.started;
            for ev in &pb.timeline.events {
                let crossed =
                    ev.time <= to && (ev.time > from || (inclusive_low && ev.time >= from));
                if crossed {
                    fired.push(FiredEvent {
                        time: ev.time,
                        label: ev.label.clone(),
                        target: ev.target,
                        category: ev.category,
                    });
                }
            }
            pb.cursor = to;
            pb.prev_cursor = to;
            pb.started = true;
        }
        self.pending_events.append(&mut fired);
        self.refresh();
        if self.record_trajectories {
            for (id, atom) in self.evaluated.atoms.iter().filter(|(_, a)| a.visible) {
                self.trajectories.entry(id).or_default().push(atom.position);
            }
        }
    }

    /// Advance the cursor by `dt` scene time-units (scaled by the scene's
    /// time-scale) as a playback step. Convenience over
    /// [`advance_to`](Self::advance_to) for host-driven loops; a viewer computes
    /// the target itself and calls `advance_to`.
    pub fn advance(&mut self, dt: f32) {
        let to = self.cursor() + dt * self.evaluated.time_scale;
        self.advance_to(to);
    }

    /// Rebuild [`path_overlays`](Scene::path_overlays) for the cursor: one
    /// dashed polyline per selected entity that is in the middle of a move (see
    /// [`PathPreview`](crate::PathPreview)). Returns before touching the
    /// timeline while the preview is off.
    pub(crate) fn rebuild_path_overlays(&mut self) {
        self.path_overlays.clear();
        let preview = &self.evaluated.path_preview;
        if preview.is_empty() {
            return;
        }
        let (Some(pb), Some(base)) = (&self.playhead, &self.base) else { return };
        let tl = &pb.timeline;
        let t = f64::from(pb.cursor);
        let memo = AodMemo::default();
        let mut paths: Vec<Vec<Vec3>> = Vec::new();

        // shortcut: scene-owned entities only; sequence-spawned atoms and
        // tweezers show no path. Extend if spawned movers need one.
        if preview.atoms {
            let resolved = resolve_bindings(tl, base, &memo, &self.live_seq_atoms, f64::from(tl.total_duration));
            for (id, atom) in &base.atoms {
                if !self.evaluated.atoms.get(id).is_some_and(|a| a.visible) {
                    continue;
                }
                let track = tl.tracks.get(&TrackId::Atom(AtomRef::Scene(id)));
                let bindings = resolved.per_atom.get(&id).map_or(&[][..], Vec::as_slice);
                let mut spans = MoveSpans::default();
                if let Some(tr) = track {
                    spans.add(tr.channel(ChannelKind::Motion), f64::NEG_INFINITY, f64::INFINITY);
                }
                for (from, to, carrier) in holds(bindings) {
                    spans.add_carrier(tl, carrier, from, to, 0);
                }
                let Some(times) = spans.move_at(t) else { continue };
                let home = atom.position;
                paths.push(
                    times
                        .iter()
                        .enumerate()
                        .map(|(i, &s)| {
                            let own = track
                                .and_then(|tr| match i {
                                    0 => tr.motion_at(home, s),
                                    _ => tr.accumulate_before(ChannelKind::Motion, home, s),
                                })
                                .unwrap_or(home);
                            own + carry_offset(bindings, tl, base, &memo, s)
                        })
                        .collect(),
                );
            }
        }
        if preview.tweezers {
            for (id, trap) in &base.traps {
                if trap.kind != crate::TrapKind::Dynamic || !self.evaluated.traps.get(id).is_some_and(|t| t.visible) {
                    continue;
                }
                let carrier = crate::Carrier::Trap(id);
                let mut spans = MoveSpans::default();
                spans.add_carrier(tl, carrier, f64::NEG_INFINITY, f64::INFINITY, 0);
                let Some(times) = spans.move_at(t) else { continue };
                paths.push(carrier_path(tl, base, &memo, carrier, &times));
            }
        }
        if preview.aods {
            for (aod, _) in &base.aods {
                let mut spans = MoveSpans::default();
                spans.add_carrier(tl, crate::Carrier::AodTone { aod, xi: 0, yi: 0 }, f64::NEG_INFINITY, f64::INFINITY, 0);
                let Some(times) = spans.move_at(t) else { continue };
                // The spots that exist when the move starts.
                let Some(state) = aod_state(tl, base, &memo, aod, times[0], false) else { continue };
                for xi in 0..state.x_tones.len() {
                    for yi in 0..state.y_tones.len() {
                        let carrier = crate::Carrier::AodTone { aod, xi, yi };
                        paths.push(carrier_path(tl, base, &memo, carrier, &times));
                    }
                }
            }
        }

        let stroke = preview.resolved_stroke(self.evaluated.background);
        for points in paths {
            // A move that goes nowhere (a carrier that never displaces) has no line.
            if points.windows(2).all(|w| w[0].distance_squared(w[1]) < 1e-12) {
                continue;
            }
            self.path_overlays.push(Shape {
                kind: crate::ShapeKind::Line { points, closed: false },
                style: crate::ShapeStyle {
                    fill: None,
                    stroke: Some(stroke),
                    opacity: 1.0,
                    layer: crate::Layer::Background,
                    label: None,
                },
                visible: true,
            });
        }
    }

    /// Rebuild [`gate_overlays`](Scene::gate_overlays) for the cursor: a dashed
    /// outline around each fired group's live trap positions, plus an optional
    /// zone illumination fill and the gate's name above each group. Cheap and idempotent — runs
    /// on every seek after the entity state is current.
    pub(super) fn rebuild_gate_overlays(&mut self) {
        self.gate_overlays.clear();
        let Some(pb) = &self.playhead else { return };
        let t = f64::from(pb.cursor);
        // Collect active fires first (immutable borrow of the timeline), then
        // build shapes (mutable borrow of `gate_overlays`).
        // An instant fire has no time to ripple, so it shows the outline instead.
        type Fire = (crate::GateStyle, String, Vec<Vec<Vec3>>, Option<crate::ZoneId>, f32, f32, Option<(f32, f32)>);
        let mut fires: Vec<Fire> = Vec::new();
        for (id, track) in &pb.timeline.tracks {
            let TrackId::Gate(gid) = id else { continue };
            let Some(seg) = track.active_at(ChannelKind::Gate, t) else { continue };
            // A fire is momentary, not held: only lit within [start, start+dur).
            // A 0-duration fire shows for the instant it begins.
            if t >= seg.start + seg.duration && seg.duration > 0.0 {
                continue;
            }
            let SegmentKind::GateFire { groups, zone } = &seg.kind else { continue };
            let Some(gate) = self.evaluated.gates.get(*gid) else { continue };
            // Outline size for the gate's animation at this point of the fire.
            let theme = &self.evaluated.theme;
            let kind = gate.style.animation.unwrap_or(theme.gate_animation);
            let amplitude = gate.style.animation_amplitude.unwrap_or(theme.gate_animation_amplitude);
            let phase = seg.progress(t);
            let scale = crate::helpers::gate_animation_scale(kind, amplitude, phase);
            // An instant fire shows its pulse at full strength.
            let pulse = if seg.duration > 0.0 { crate::helpers::gate_pulse(phase) } else { 1.0 };
            let ev = &self.evaluated;
            let positions = groups
                .iter()
                .map(|g| {
                    g.iter()
                        .filter_map(|m| match *m {
                            // Hidden members are skipped, as despawned ones are.
                            crate::GateTarget::Trap(id) => ev.traps.get(id).filter(|t| t.visible).map(|t| t.position),
                            crate::GateTarget::Atom(id) => ev.atoms.get(id).filter(|a| a.visible).map(|a| a.position),
                        })
                        .collect()
                })
                .collect();
            let ripple = (kind == crate::GateAnimation::Ripple && seg.duration > 0.0).then_some((amplitude, phase));
            fires.push((gate.style.clone(), gate.name.clone(), positions, *zone, scale, pulse, ripple));
        }

        // Loss ghosts (from the loss on, fading in with the atom's fade-out) and
        // herald flashes (only while the herald runs), with their progress.
        let mut outcomes: Vec<(AtomRef, SegmentKind, f32)> = Vec::new();
        for (id, track) in &pb.timeline.tracks {
            let TrackId::Atom(r) = id else { continue };
            for seg in track.channel(ChannelKind::Outcome) {
                if t < seg.start {
                    continue;
                }
                let progress = seg.progress(t);
                let live = match seg.kind {
                    SegmentKind::Loss => true,
                    _ => t < seg.start + seg.duration,
                };
                if live {
                    outcomes.push((*r, seg.kind.clone(), progress.min(1.0)));
                }
            }
        }

        for (style, name, groups, zone, scale, pulse, ripple) in fires {
            const TEXT: f32 = crate::DEFAULT_TEXT_SCALE;
            // The lit zone glows inside its own outline, brightest mid-pulse.
            let zone_outline = zone
                .and_then(|zid| self.evaluated.zones.get(zid))
                .and_then(|z| self.evaluated.shapes.get(z.shape_id))
                .map(|s| (s.kind.clone(), s.world_bounds()));
            if let Some((kind, _)) = &zone_outline {
                let fill = crate::ShapeStyle {
                    fill: Some(style.color.with_alpha(0.06 + 0.16 * pulse)),
                    stroke: None,
                    opacity: 1.0,
                    layer: crate::Layer::Background,
                    label: None,
                };
                self.gate_overlays.push(crate::Shape { kind: kind.clone(), style: fill, visible: true });
            }

            for positions in groups {
                if positions.is_empty() {
                    continue;
                }
                let (lo, hi) = positions
                    .iter()
                    .fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
                if let Some((amplitude, phase)) = ripple {
                    self.gate_overlays.extend(crate::helpers::gate_ripple_shapes(&positions, &style, amplitude, phase));
                } else {
                    self.gate_overlays.extend(crate::helpers::gate_pulse_shapes(&positions, &style, pulse));
                    let mut outline = crate::helpers::gate_group_outline(&positions, &style);
                    if scale != 1.0 {
                        let c = positions.iter().copied().sum::<Vec3>() / positions.len() as f32;
                        for p in &mut outline {
                            *p = c + (*p - c) * scale;
                        }
                    }
                    self.gate_overlays.push(crate::helpers::gate_outline_shape(outline, &style));
                }

                // The gate's name just above each group, so every pair a fire
                // acts on says which gate it is, wherever one looks.
                let label_pos = Vec3::new((lo.x + hi.x) * 0.5, hi.y + style.pad + 0.6 * TEXT, 0.0);
                self.gate_overlays.push(crate::Shape {
                    kind: crate::ShapeKind::Text {
                        position: label_pos,
                        text: name.clone(),
                        anchor: crate::Anchor::Center,
                        rotation: 0.0,
                        scale: TEXT,
                        font: None,
                        weight: crate::DEFAULT_FONT_WEIGHT,
                    },
                    style: crate::ShapeStyle {
                        fill: Some(style.color),
                        stroke: None,
                        opacity: 1.0,
                        layer: crate::Layer::Overlay,
                        label: None,
                    },
                    visible: true,
                });
            }
        }
        for (r, kind, progress) in outcomes {
            self.push_outcome_overlay(r, &kind, progress);
        }
    }

    // Shapes for one loss ghost or herald flash on a live atom.
    fn push_outcome_overlay(&mut self, r: AtomRef, kind: &SegmentKind, progress: f32) {
        let Some(id) = resolve_atom(r, &self.live_seq_atoms) else { return };
        let Some(atom) = self.evaluated.atoms.get(id) else { return };
        let center = atom.position;
        let radius = self.resolve_atom_style(atom).radius;
        let theme = &self.evaluated.theme;
        let overlay = |kind, stroke| crate::Shape {
            kind,
            style: crate::ShapeStyle {
                fill: None,
                stroke: Some(stroke),
                opacity: 1.0,
                layer: crate::Layer::Overlay,
                label: None,
            },
            visible: true,
        };
        let mut shapes = Vec::new();
        match kind {
            SegmentKind::Loss => {
                // A dashed ring with a cross, fading in as the atom fades out.
                let base = theme.herald_failure_color;
                let color = base.with_alpha(base.a * progress);
                let width = radius * 0.15;
                let ring = crate::helpers::gate_circle_outline(center, radius * 1.25, 32);
                let dash = crate::DashPattern::new(radius * 0.4, radius * 0.3);
                shapes.push(overlay(
                    crate::ShapeKind::Line { points: ring, closed: true },
                    crate::Stroke::dashed(color, width, dash),
                ));
                let d = radius * 0.6;
                for (a, b) in [
                    (Vec3::new(-d, -d, 0.0), Vec3::new(d, d, 0.0)),
                    (Vec3::new(-d, d, 0.0), Vec3::new(d, -d, 0.0)),
                ] {
                    shapes.push(overlay(
                        crate::ShapeKind::Line { points: vec![center + a, center + b], closed: false },
                        crate::Stroke::new(color, width),
                    ));
                }
            }
            SegmentKind::Herald { success } => {
                // A ring that expands and fades over the herald, starting just
                // outside the trap ring so it is not hidden under it.
                let base = if *success { theme.herald_success_color } else { theme.herald_failure_color };
                let reach = radius.max(theme.trap_radius);
                let ring = crate::helpers::gate_circle_outline(center, reach * (1.15 + 0.6 * progress), 40);
                shapes.push(overlay(
                    crate::ShapeKind::Line { points: ring, closed: true },
                    crate::Stroke::new(base.with_alpha(base.a * (1.0 - progress)), radius * 0.2),
                ));
            }
            _ => {}
        }
        self.gate_overlays.extend(shapes);
    }

    /// Whether a timeline is active (anything was appended since the last
    /// [`commit`](Self::commit), [`stop`](Self::stop) or
    /// [`reset_playback`](Self::reset_playback)).
    pub fn has_timeline(&self) -> bool {
        self.playhead.is_some()
    }

    /// The cursor as a fraction `[0, 1]` of the timeline; `0` with no timeline.
    pub fn timeline_progress(&self) -> f32 {
        self.playhead.as_ref().map_or(0.0, |pb| pb.progress())
    }

    /// Length of the timeline in scene time-units; `0` with no timeline.
    pub fn timeline_duration(&self) -> f32 {
        self.playhead.as_ref().map_or(0.0, |pb| pb.timeline.total_duration)
    }

    /// How far an arrow-key seek moves the cursor: half a second of playback
    /// (`0.5 · time_scale`), or 5 % of the timeline when `coarse`. Shared by
    /// the apps so the same key steps the same amount in each.
    ///
    /// ```
    /// use atomdance_scene::Scene;
    ///
    /// let mut scene = Scene::new();
    /// scene.set_time_scale(150.0);
    /// assert_eq!(scene.seek_step(false), 75.0);
    /// ```
    pub fn seek_step(&self, coarse: bool) -> f32 {
        if coarse { 0.05 * self.timeline_duration() } else { 0.5 * self.time_scale() }
    }

    /// A scene time with the scene's time unit, e.g. `"1.50 µs"`. Without a
    /// unit, scene time is seconds.
    ///
    /// ```
    /// use atomdance_scene::Scene;
    ///
    /// let mut scene = Scene::new();
    /// assert_eq!(scene.format_time(1.5, 2), "1.50 s");
    /// scene.set_time_unit("µs", 1.0);
    /// assert_eq!(scene.format_time(1.5, 1), "1.5 µs");
    /// ```
    pub fn format_time(&self, t: f32, decimals: usize) -> String {
        let unit = self.time_unit().map_or("s", |(label, _)| label);
        format!("{t:.decimals$} {unit}")
    }

    /// The active compiled [`Timeline`] (the schedule of all tracks), if one is
    /// loaded. The entry point for inspecting or editing the schedule directly.
    pub fn timeline(&self) -> Option<&Timeline> {
        self.playhead.as_ref().map(|pb| &pb.timeline)
    }

    /// The [`Track`] for a given owner in the active timeline, if present.
    pub fn track(&self, owner: TrackId) -> Option<&Track> {
        self.timeline().and_then(|tl| tl.track(owner))
    }

    /// Absolute `(from, to)` world positions of a motion segment, for drawing its
    /// path on the canvas. Relative `Move`s accumulate from the entity's base
    /// (t=0) position; `Sampled`/`Teleport` are already absolute. `None` for
    /// sequence-spawned entities (no base) or a bad index.
    pub fn motion_segment_endpoints(&self, owner: TrackId, index: usize) -> Option<(Vec3, Vec3)> {
        let track = self.timeline()?.track(owner)?;
        let seg = track.channel(ChannelKind::Motion).get(index)?;
        let base = match owner {
            TrackId::Atom(AtomRef::Scene(id)) => self.base.as_ref()?.atoms.get(id)?.position,
            TrackId::Trap(TrapRef::Scene(id)) => self.base.as_ref()?.traps.get(id)?.position,
            _ => return None,
        };
        Some((track.motion_at(base, seg.start)?, track.motion_at(base, seg.end())?))
    }

    /// The AOD's evaluated tone state (on/off + tone offsets) at time `t`, folded
    /// from its base over the timeline. For overlays/traces of sweeps.
    pub fn aod_state_at(&self, id: crate::AodId, t: f32) -> Option<crate::AodState> {
        let state = aod_state(self.timeline()?, self.base.as_ref()?, &AodMemo::default(), id, f64::from(t), false)?;
        Some(std::rc::Rc::unwrap_or_clone(state))
    }

    /// A short, human-readable name for a track: the owning entity's label if
    /// it has one, else its kind and slot number. Used by timeline UIs for row
    /// headers and by entity search.
    pub fn track_label(&self, owner: TrackId) -> String {
        use crate::{AtomRef, ShapeRef, TrapRef};
        use slotmap::Key;
        // The low half of the FFI key is the slot index — stable per entity and
        // short enough to read in a label.
        fn slot(k: impl Key) -> u64 {
            k.data().as_ffi() & 0xffff_ffff
        }
        match owner {
            TrackId::Atom(AtomRef::Scene(id)) => self
                .atom(id)
                .and_then(|a| a.style.label.as_ref())
                .map(|l| l.text.clone())
                .unwrap_or_else(|| format!("atom {}", slot(id))),
            TrackId::Atom(AtomRef::Seq(_)) => "atom (spawned)".into(),
            TrackId::Trap(TrapRef::Scene(id)) => self
                .trap(id)
                .map(|t| {
                    t.style.label.as_ref().map(|l| l.text.clone()).unwrap_or_else(|| {
                        // A dynamic trap is a tweezer — labelled distinctly so it
                        // isn't confused with a static trap of the lattice.
                        let word = if t.kind == crate::TrapKind::Dynamic { "tweezer" } else { "trap" };
                        format!("{word} {}", slot(id))
                    })
                })
                .unwrap_or_else(|| format!("trap {}", slot(id))),
            TrackId::Trap(TrapRef::Seq(_)) => "trap (spawned)".into(),
            TrackId::Shape(ShapeRef::Scene(id)) => self
                .shape(id)
                .and_then(|s| s.style.label.clone())
                .unwrap_or_else(|| format!("shape {}", slot(id))),
            TrackId::Shape(ShapeRef::Seq(_)) => "shape (spawned)".into(),
            TrackId::Camera => "camera".into(),
            TrackId::Events => "events".into(),
            // Like atoms/traps, AODs are labelled by slot id, not a name.
            TrackId::Aod(id) => format!("aod {}", slot(id)),
            TrackId::Gate(id) => {
                self.gate(id).map(|g| g.name.clone()).unwrap_or_else(|| format!("gate {}", slot(id)))
            }
            TrackId::Group(id) => {
                self.group(id).map(|g| g.label()).unwrap_or_else(|| format!("group {}", slot(id)))
            }
        }
    }

    /// Absolute start times of every compiled instruction in the active
    /// timeline, in scene time-units.  Empty when no timeline is loaded.  Useful
    /// for UI scrub bars that want to show instruction boundaries as
    /// keyframe ticks.
    pub fn timeline_step_starts(&self) -> Vec<f32> {
        self.playhead
            .as_ref()
            .map(|pb| pb.timeline.steps.iter().map(|s| s.start_time).collect())
            .unwrap_or_default()
    }

    /// Start times of the timeline's instructions, sorted and distinct: every
    /// segment start on every track, every event, and every barrier-delimited
    /// step. Operations that run in parallel start together and count once.
    /// Empty when no timeline is loaded.
    pub fn instruction_starts(&self) -> Vec<f32> {
        let Some(pb) = &self.playhead else { return Vec::new() };
        let tl = &pb.timeline;
        let mut times: Vec<f32> = tl
            .tracks
            .values()
            .flat_map(|track| track.channels.values().flatten().map(|seg| seg.start as f32))
            .chain(tl.events.iter().map(|ev| ev.time))
            .chain(tl.steps.iter().map(|s| s.start_time))
            .collect();
        times.sort_by(f32::total_cmp);
        times.dedup_by(|a, b| (*a - *b).abs() < INSTRUCTION_EPS);
        times
    }

    /// Time of the next instruction start after `t`, or the end of the timeline
    /// once past the last one. `None` at the end or with no timeline. A viewer
    /// steps forward with `scene.seek(scene.next_instruction(scene.cursor())?)`.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene, Sequence};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let a = scene.add_atom(Atom::new(Vec3::ZERO));
    /// let mut seq = Sequence::new(10.0);
    /// seq.move_atom_in(a, Vec3::new(1.0, 0.0, 0.0), 1.0); // instruction at t = 0
    /// seq.move_atom_in(a, Vec3::new(1.0, 0.0, 0.0), 1.0); // instruction at t = 1
    /// scene.append(&seq).unwrap();
    ///
    /// assert_eq!(scene.next_instruction(0.0), Some(1.0));
    /// assert_eq!(scene.next_instruction(1.0), Some(2.0)); // the end
    /// assert_eq!(scene.next_instruction(2.0), None);
    /// assert_eq!(scene.prev_instruction(1.5), Some(1.0));
    /// ```
    pub fn next_instruction(&self, t: f32) -> Option<f32> {
        let end = self.timeline_duration();
        self.instruction_starts()
            .into_iter()
            .find(|&s| s > t + INSTRUCTION_EPS)
            .or_else(|| (end > t + INSTRUCTION_EPS).then_some(end))
    }

    /// Time of the last instruction start before `t`. `None` at or before the
    /// first one.
    pub fn prev_instruction(&self, t: f32) -> Option<f32> {
        self.instruction_starts().into_iter().rev().find(|&s| s < t - INSTRUCTION_EPS)
    }

    /// Is there timeline left to play — a non-empty schedule whose cursor has
    /// not yet reached the end? This is a property of the schedule and cursor,
    /// not of any driver: whether a clock is *running* lives on the driver's
    /// [`Transport`](crate::Transport).
    pub fn is_animating(&self) -> bool {
        self.playhead.as_ref().is_some_and(|pb| {
            !(pb.timeline.tracks.is_empty() && pb.timeline.events.is_empty())
                && pb.cursor < pb.timeline.total_duration
        })
    }

    /// Drop the timeline track owned by a scene entity — used when the entity
    /// is removed so its in-flight tweens stop cleanly. Also drops any marker
    /// that targeted it.
    pub(crate) fn drop_entries_for_atom(&mut self, id: AtomId) {
        self.drop_track(TrackId::Atom(AtomRef::Scene(id)), AnyRef::Atom(AtomRef::Scene(id)));
    }
    pub(crate) fn drop_entries_for_trap(&mut self, id: TrapId) {
        self.drop_track(TrackId::Trap(TrapRef::Scene(id)), AnyRef::Trap(TrapRef::Scene(id)));
    }
    pub(crate) fn drop_entries_for_shape(&mut self, id: ShapeId) {
        self.drop_track(TrackId::Shape(ShapeRef::Scene(id)), AnyRef::Shape(ShapeRef::Scene(id)));
    }

    fn drop_track(&mut self, track: TrackId, marker_target: AnyRef) {
        if let Some(pb) = &mut self.playhead {
            pb.timeline.tracks.remove(&track);
            pb.timeline.events.retain(|e| e.target != Some(marker_target));
            pb.timeline.recompute_duration();
        }
    }
}

/// Merge an ingested timeline into the live one: union tracks, extend each
/// channel (re-sorting), adopt spawn/despawn, and append events/steps. Appended
/// sequence-owned tracks carry fresh keys (no collision); a scene-owned track
/// touched by two sequences merges its channels, disjoint because the second
/// was compiled from the first's end-state.
fn merge_timeline(dst: &mut Timeline, src: Timeline) {
    for (id, track) in src.tracks {
        let into = dst.tracks.entry(id).or_insert_with(|| Track::new(id));
        for (ch, segs) in track.channels {
            let v = into.channels.entry(ch).or_default();
            v.extend(segs);
            v.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }
        if track.spawn.is_some() {
            into.spawn = track.spawn;
        }
        if track.despawn.is_some() {
            into.despawn = track.despawn;
        }
    }
    dst.events.extend(src.events);
    dst.steps.extend(src.steps);
    dst.total_duration = dst.total_duration.max(src.total_duration);
}

/// Resolve a polymorphic atom ref to a real SlotMap key, if the entity is
/// currently live.
fn resolve_atom(r: AtomRef, live: &HashMap<SeqAtomId, AtomId>) -> Option<AtomId> {
    match r {
        AtomRef::Scene(id) => Some(id),
        AtomRef::Seq(sid) => live.get(&sid).copied(),
    }
}
fn resolve_trap(r: TrapRef, live: &HashMap<SeqTrapId, TrapId>) -> Option<TrapId> {
    match r {
        TrapRef::Scene(id) => Some(id),
        TrapRef::Seq(sid) => live.get(&sid).copied(),
    }
}
fn resolve_shape(r: ShapeRef, live: &HashMap<SeqShapeId, ShapeId>) -> Option<ShapeId> {
    match r {
        ShapeRef::Scene(id) => Some(id),
        ShapeRef::Seq(sid) => live.get(&sid).copied(),
    }
}

// Sequence-spawn id remapping (used when appending a freshly compiled timeline).
//
// Each `Sequence` mints its spawn handles from its own slotmap starting at the
// same key, so two appended sequences would collide. On ingest we rewrite every
// `Seq(_)` ref to a fresh scene-global id (minting on first encounter and
// reusing it for later references to the same local id). `Scene(_)` refs — which
// already point at base entities — pass through untouched.

fn map_atom_ref(r: &mut AtomRef, scene: &mut Scene, m: &mut HashMap<SeqAtomId, SeqAtomId>) {
    if let AtomRef::Seq(local) = *r {
        *r = AtomRef::Seq(*m.entry(local).or_insert_with(|| scene.seq_atom_ids.insert(())));
    }
}
fn map_trap_ref(r: &mut TrapRef, scene: &mut Scene, m: &mut HashMap<SeqTrapId, SeqTrapId>) {
    if let TrapRef::Seq(local) = *r {
        *r = TrapRef::Seq(*m.entry(local).or_insert_with(|| scene.seq_trap_ids.insert(())));
    }
}
fn map_shape_ref(r: &mut ShapeRef, scene: &mut Scene, m: &mut HashMap<SeqShapeId, SeqShapeId>) {
    if let ShapeRef::Seq(local) = *r {
        *r = ShapeRef::Seq(*m.entry(local).or_insert_with(|| scene.seq_shape_ids.insert(())));
    }
}

fn map_any_ref(
    target: &mut AnyRef,
    scene: &mut Scene,
    atoms: &mut HashMap<SeqAtomId, SeqAtomId>,
    traps: &mut HashMap<SeqTrapId, SeqTrapId>,
    shapes: &mut HashMap<SeqShapeId, SeqShapeId>,
) {
    match target {
        AnyRef::Atom(r) => map_atom_ref(r, scene, atoms),
        AnyRef::Trap(r) => map_trap_ref(r, scene, traps),
        AnyRef::Shape(r) => map_shape_ref(r, scene, shapes),
    }
}

/// Rekey a track owned by a sequence-spawned entity into the scene's global
/// namespace. Scene-owned tracks, the camera, and the events lane pass through.
fn remap_track_id(
    id: TrackId,
    scene: &mut Scene,
    atoms: &mut HashMap<SeqAtomId, SeqAtomId>,
    traps: &mut HashMap<SeqTrapId, SeqTrapId>,
    shapes: &mut HashMap<SeqShapeId, SeqShapeId>,
) -> TrackId {
    match id {
        TrackId::Atom(mut r) => {
            map_atom_ref(&mut r, scene, atoms);
            TrackId::Atom(r)
        }
        TrackId::Trap(mut r) => {
            map_trap_ref(&mut r, scene, traps);
            TrackId::Trap(r)
        }
        TrackId::Shape(mut r) => {
            map_shape_ref(&mut r, scene, shapes);
            TrackId::Shape(r)
        }
        other => other,
    }
}

/// Rekey the seq id inside a spawn template, reusing the mapping already
/// minted for the owning track (so owner and template stay in lockstep).
fn remap_spawn_template(
    template: &mut SpawnTemplate,
    scene: &mut Scene,
    atoms: &mut HashMap<SeqAtomId, SeqAtomId>,
    traps: &mut HashMap<SeqTrapId, SeqTrapId>,
    shapes: &mut HashMap<SeqShapeId, SeqShapeId>,
) {
    match template {
        SpawnTemplate::Atom { seq_id, .. } => {
            *seq_id = *atoms.entry(*seq_id).or_insert_with(|| scene.seq_atom_ids.insert(()));
        }
        SpawnTemplate::Trap { seq_id, .. } => {
            *seq_id = *traps.entry(*seq_id).or_insert_with(|| scene.seq_trap_ids.insert(()));
        }
        SpawnTemplate::Shape { seq_id, .. } => {
            *seq_id = *shapes.entry(*seq_id).or_insert_with(|| scene.seq_shape_ids.insert(()));
        }
    }
}

fn shift_segment(seg: &mut Segment, offset: f64) {
    if offset == 0.0 {
        return;
    }
    seg.start += offset;
    if let SegmentKind::Sampled { times, .. } = &mut seg.kind {
        for t in times.iter_mut() {
            *t += offset as f32;
        }
    }
}

/// Write the evaluated frame for time `t = playhead.cursor`.
///
/// Per track: materialize the spawn (once), then for each channel binary-search
/// the active segment and write its evaluated value; a gap (`wait`) holds the
/// previous segment's end value, and before the first segment the base persists.
/// Despawn removes the entity and skips its channels. All writes are idempotent,
/// so this runs on every seek without a differential gate.
#[allow(clippy::too_many_arguments)]
fn apply_timeline(
    playhead: &Option<Playhead>,
    atoms: &mut SlotMap<AtomId, Atom>,
    traps: &mut SlotMap<TrapId, Trap>,
    shapes: &mut SlotMap<ShapeId, Shape>,
    camera: &mut Camera,
    aods: &mut SlotMap<crate::AodId, crate::Aod>,
    live_seq_atoms: &mut HashMap<SeqAtomId, AtomId>,
    live_seq_traps: &mut HashMap<SeqTrapId, TrapId>,
    live_seq_shapes: &mut HashMap<SeqShapeId, ShapeId>,
    theme: &crate::Theme,
    base: Option<&BaseState>,
) -> Vec<crate::BindingConflict> {
    let Some(pb) = playhead else { return Vec::new() };
    let t = f64::from(pb.cursor);
    let memo = AodMemo::default();

    for (id, track) in &pb.timeline.tracks {
        // Despawn first: past the despawn time the entity is gone, so don't
        // spawn it at all (checking spawn first would insert then immediately
        // remove it every tick — pointless slotmap churn). The remove handles
        // the rare case where it is already live in this pass.
        if let Some(dt) = track.despawn
            && t >= f64::from(dt) {
                match id {
                    TrackId::Atom(AtomRef::Seq(sid)) => {
                        if let Some(real) = live_seq_atoms.remove(sid) { atoms.remove(real); }
                    }
                    TrackId::Trap(TrapRef::Seq(sid)) => {
                        if let Some(real) = live_seq_traps.remove(sid) { traps.remove(real); }
                    }
                    TrackId::Shape(ShapeRef::Seq(sid)) => {
                        if let Some(real) = live_seq_shapes.remove(sid) { shapes.remove(real); }
                    }
                    _ => {}
                }
                continue;
            }

        // Spawn (sequence-owned entities materialize once their time arrives).
        if let Some(sp) = &track.spawn
            && f64::from(sp.time) <= t {
                match &sp.template {
                    SpawnTemplate::Atom { seq_id, atom } => {
                        live_seq_atoms.entry(*seq_id).or_insert_with(|| atoms.insert(atom.clone()));
                    }
                    SpawnTemplate::Trap { seq_id, trap } => {
                        live_seq_traps.entry(*seq_id).or_insert_with(|| traps.insert(trap.clone()));
                    }
                    SpawnTemplate::Shape { seq_id, shape } => {
                        live_seq_shapes.entry(*seq_id).or_insert_with(|| shapes.insert(shape.clone()));
                    }
                }
            }

        match id {
            TrackId::Atom(r) => {
                let Some(real) = resolve_atom(*r, live_seq_atoms) else { continue };
                let Some(atom) = atoms.get_mut(real) else { continue };
                // `atom.position` is the base (entities were rewound before this
                // pass); the sampler accumulates displacements from it.
                if let Some(p) = track.motion_at(atom.position, t) {
                    atom.position = p;
                }
                // Carry is applied in a dedicated pass after this loop (see below):
                // an atom grabbed only by a smart capture has no track of its own,
                // so it would never be visited here.
                if let Some(c) = track.active_at(ChannelKind::Color, t).and_then(|s| s.eval_color(t)) {
                    atom.style.color = Some(c);
                }
                if let Some(o) = track.active_at(ChannelKind::Opacity, t).and_then(|s| s.eval_scalar(t)) {
                    atom.style.opacity = Some(o);
                }
                if let Some(v) = track.active_at(ChannelKind::Visibility, t).and_then(|s| s.visibility()) {
                    atom.visible = v;
                }
            }
            TrackId::Trap(r) => {
                let Some(real) = resolve_trap(*r, live_seq_traps) else { continue };
                let Some(trap) = traps.get_mut(real) else { continue };
                if let Some(p) = track.motion_at(trap.position, t) {
                    trap.position = p;
                }
                if let Some(c) = track.active_at(ChannelKind::Color, t).and_then(|s| s.eval_color(t)) {
                    trap.style.color = Some(c);
                }
                if let Some(i) = track.active_at(ChannelKind::Intensity, t).and_then(|s| s.eval_scalar(t)) {
                    trap.intensity = i;
                }
                if let Some(v) = track.active_at(ChannelKind::Visibility, t).and_then(|s| s.visibility()) {
                    trap.visible = v;
                }
                // Power on/off (turn-on teleports via a paired Motion segment, so
                // here we only drive the on/off state + its optional fade).
                if let Some((on, fade)) = track.active_at(ChannelKind::Power, t).and_then(|s| s.power_fade(t)) {
                    trap.visible = on;
                    if let Some(f) = fade {
                        trap.intensity = f;
                    }
                }
                // Carry: a tweezer that is a group member rides the group's moves.
                // Bound via explicit Pickup on its own bind channel, so it is read
                // here directly (atom carry, which also resolves smart captures,
                // runs in the dedicated pass below).
                if let Some(base) = base {
                    trap.position += carry_offset(track.channel(ChannelKind::Binding), &pb.timeline, base, &memo, t);
                }
            }
            TrackId::Shape(r) => {
                let Some(real) = resolve_shape(*r, live_seq_shapes) else { continue };
                let Some(shape) = shapes.get_mut(real) else { continue };
                if let Some(seg) = track.active_at(ChannelKind::Color, t) {
                    // The first segment starts each part from its own colour, so a
                    // stroke that differs from the fill doesn't jump at the start.
                    let first = std::ptr::eq(seg, &track.channel(ChannelKind::Color)[0]);
                    let eval = |own: crate::Color| match seg.kind {
                        SegmentKind::Color { to, easing, .. } if first => {
                            Segment { kind: SegmentKind::Color { from: own, to, easing }, ..seg.clone() }.eval_color(t)
                        }
                        _ => seg.eval_color(t),
                    };
                    let st = &mut shape.style;
                    if let Some(f) = &mut st.fill && let Some(c) = eval(*f) { *f = c.with_alpha(f.a); }
                    if let Some(k) = &mut st.stroke && let Some(c) = eval(k.color) { k.color = c.with_alpha(k.color.a); }
                }
                if let Some(o) = track.active_at(ChannelKind::Opacity, t).and_then(|s| s.eval_scalar(t)) {
                    shape.style.opacity = o;
                }
                if let Some(v) = track.active_at(ChannelKind::Visibility, t).and_then(|s| s.visibility()) {
                    shape.visible = v;
                }
            }
            TrackId::Camera => {
                if let CameraMode::Orthographic { center, zoom, rotation } = &mut camera.mode {
                    // Camera center is displacement-native (like an entity): the
                    // CameraCenter channel holds Move/Teleport, accumulated from
                    // the base center.
                    let base_center = Vec3::new(center.x, center.y, 0.0);
                    if let Some(c) = track.accumulate_at(ChannelKind::CameraCenter, base_center, t) {
                        *center = c.truncate();
                    }
                    if let Some(z) = track.active_at(ChannelKind::CameraZoom, t).and_then(|s| s.eval_scalar(t)) {
                        *zoom = z;
                    }
                    if let Some(rot) = track.active_at(ChannelKind::CameraRotation, t).and_then(|s| s.eval_scalar(t)) {
                        *rotation = rot;
                    }
                }
            }
            // The events lane writes nothing — markers are reported to the host
            // via the edge-detection pass in `tick`/`seek`.
            TrackId::Events => {}
            TrackId::Aod(id) => {
                // Fold from the baseline, as carry does, so the spots and the
                // atoms they carry agree.
                if let (Some(aod), Some(s)) = (aods.get_mut(*id), base.and_then(|b| aod_state(&pb.timeline, b, &memo, *id, t, false))) {
                    let s = std::rc::Rc::unwrap_or_clone(s);
                    aod.enabled = s.enabled;
                    aod.x_tones = s.x_tones;
                    aod.y_tones = s.y_tones;
                    // Spot colour and visibility are ordinary channels on the AOD
                    // track, exactly like a trap's.
                    if let Some(c) = track.active_at(ChannelKind::Color, t).and_then(|s| s.eval_color(t)) {
                        aod.style.color = Some(c);
                    }
                    // A timed turn-on/off fades the spots: fold the brightness into
                    // the spot colour's alpha (the renderer reads `aod.style.color`).
                    if s.opacity < 1.0 {
                        let base_c = aod.style.color.unwrap_or_else(|| theme.trap_style().color);
                        aod.style.color = Some(base_c.with_alpha(base_c.a * s.opacity));
                    }
                    if let Some(v) = track.active_at(ChannelKind::Visibility, t).and_then(|s| s.visibility()) {
                        aod.visible = v;
                    }
                }
            }
            // Gate fires don't mutate entities; overlays are derived afterwards
            // by `rebuild_gate_overlays` (which needs trap positions + styles).
            TrackId::Gate(_) => {}
            // A group has no entity to mutate: its Motion channel is a virtual
            // carrier read by members' carry (above for traps, below for atoms).
            TrackId::Group(_) => {}
        }
    }

    // Carry: a bound atom inherits its carrier's *displacement* over each
    // pickup→drop interval (keeping its offset), derived live from the carrier's
    // track — no baked parallel moves. Applied here, after own-motion, over every
    // resolved binding (explicit or smart) so atoms grabbed by a capture but
    // otherwise track-less are carried too.
    //
    // Resolve bindings *after* the track loop: spawns above have populated
    // `live_seq_atoms`, so a sequence-spawned atom's binding now resolves to its
    // live id (resolving up front, before the spawn pass, silently dropped them).
    let resolved = match base {
        Some(b) => resolve_bindings(&pb.timeline, b, &memo, live_seq_atoms, t),
        None => ResolvedBindings::default(),
    };
    if let Some(base) = base {
        for (atom_id, bindings) in &resolved.per_atom {
            if let Some(atom) = atoms.get_mut(*atom_id) {
                atom.position += carry_offset(bindings, &pb.timeline, base, &memo, t);
            }
        }
    }
    resolved.conflicts
}

// Two motion boundaries closer than this (in scene time) touch.
const MOVE_EPS: f64 = 1e-6;

// The time spans an entity is moving, gathered from its own motion and its
// carriers' (see [`Scene::rebuild_path_overlays`]). `times` are the instants
// to sample the position at: span ends plus `Sampled` sample times, enough for
// an exact polyline since `Move`s and AOD sweeps are straight. `breaks` are
// instant jumps (teleports), which split a move in two.
#[derive(Default)]
struct MoveSpans {
    spans: Vec<(f64, f64)>,
    times: Vec<f64>,
    breaks: Vec<f64>,
}

impl MoveSpans {
    // Add the motion in `segs` that falls within `[from, to]`.
    fn add(&mut self, segs: &[Segment], from: f64, to: f64) {
        for seg in segs {
            let (start, end) = (seg.start.max(from), seg.end().min(to));
            match &seg.kind {
                SegmentKind::Move { .. }
                | SegmentKind::Sampled { .. }
                | SegmentKind::AodSweepX { .. }
                | SegmentKind::AodSweepY { .. }
                | SegmentKind::AodSweep { .. }
                    if start < end =>
                {
                    self.spans.push((start, end));
                    self.times.extend([start, end]);
                    if let SegmentKind::Sampled { times, .. } = &seg.kind {
                        self.times.extend(times.iter().map(|&x| f64::from(x)).filter(|x| (start..=end).contains(x)));
                    }
                }
                // A teleport, or a zero-duration move, is a jump.
                SegmentKind::Move { .. } | SegmentKind::Teleport { .. } if (from..=to).contains(&seg.start) => {
                    self.breaks.push(seg.start);
                }
                _ => {}
            }
        }
    }

    // Add the moves `carrier` makes while it holds something over `[from, to]`,
    // including the moves of whatever carries the carrier.
    fn add_carrier(&mut self, tl: &Timeline, carrier: crate::Carrier, from: f64, to: f64, depth: u32) {
        if depth > MAX_CARRY_DEPTH || from >= to {
            return;
        }
        let (id, channel) = match carrier {
            crate::Carrier::Trap(id) => (TrackId::Trap(TrapRef::Scene(id)), ChannelKind::Motion),
            crate::Carrier::Group(id) => (TrackId::Group(id), ChannelKind::Motion),
            crate::Carrier::AodTone { aod, .. } => (TrackId::Aod(aod), ChannelKind::Aod),
        };
        let Some(track) = tl.tracks.get(&id) else { return };
        self.add(track.channel(channel), from, to);
        for (f, t, parent) in holds(track.channel(ChannelKind::Binding)) {
            self.add_carrier(tl, parent, f.max(from), t.min(to), depth + 1);
        }
    }

    // The sample times of the move under `t`: the run of spans containing `t`
    // where each span starts as the previous one ends, with no jump between.
    fn move_at(mut self, t: f64) -> Option<Vec<f64>> {
        self.spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut current: Option<(f64, f64)> = None;
        for (start, end) in self.spans {
            match &mut current {
                Some((_, e))
                    if start <= *e + MOVE_EPS
                        && !self.breaks.iter().any(|&b| b >= *e - MOVE_EPS && b <= start + MOVE_EPS) =>
                {
                    *e = e.max(end);
                }
                _ => {
                    if current.is_some_and(|(s, e)| s <= t && t < e) {
                        break;
                    }
                    current = Some((start, end));
                }
            }
        }
        let (s, e) = current.filter(|&(s, e)| s <= t && t < e)?;
        let mut times: Vec<f64> = self.times.into_iter().filter(|x| (s..=e).contains(x)).collect();
        times.sort_by(f64::total_cmp);
        times.dedup_by(|a, b| (*a - *b).abs() < MOVE_EPS);
        Some(times)
    }
}

// A carrier's positions at `times`. Past the first, each is read just before
// any jump at that instant, so a teleport that ends a move is not drawn as
// part of it.
fn carrier_path(tl: &Timeline, base: &BaseState, memo: &AodMemo, carrier: crate::Carrier, times: &[f64]) -> Vec<Vec3> {
    times.iter().enumerate().filter_map(|(i, &s)| carrier_position(tl, base, memo, carrier, s, i > 0, 0)).collect()
}

// The holds in a binding channel as `(pickup, drop, carrier)`. A hold still
// open at the end runs forever.
fn holds(bindings: &[Segment]) -> Vec<(f64, f64, crate::Carrier)> {
    let mut out = Vec::new();
    let mut open: Option<(f64, crate::Carrier)> = None;
    for seg in bindings {
        match &seg.kind {
            SegmentKind::Pickup { carrier } => {
                if let Some((p, c)) = open.replace((seg.start, *carrier)) {
                    out.push((p, seg.start, c));
                }
            }
            SegmentKind::Drop => {
                if let Some((p, c)) = open.take() {
                    out.push((p, seg.start, c));
                }
            }
            _ => {}
        }
    }
    out.extend(open.map(|(p, c)| (p, f64::INFINITY, c)));
    out
}

// The net carry displacement for an atom at `t`: the sum, over each
// pickup→drop interval on its `Binding` channel, of the carrier's displacement
// since pickup (frozen at the drop). Derived live from the carrier's track, so
// editing the carrier's moves updates the carried atom with no baking.
fn carry_offset(bindings: &[Segment], timeline: &Timeline, base: &BaseState, memo: &AodMemo, t: f64) -> Vec3 {
    carry_offset_at(bindings, timeline, base, memo, t, 0)
}

// Caps recursion through carrier chains (atom → tweezer → group → …). Cycles are
// rejected when a group member is added, so this is only a defensive backstop.
const MAX_CARRY_DEPTH: u32 = 64;

// `carry_offset` threaded with the current carrier-chain `depth`: a carried
// carrier (a tweezer or nested group that is itself a member of a group) adds
// its own carry, so transitive binding composes.
fn carry_offset_at(bindings: &[Segment], timeline: &Timeline, base: &BaseState, memo: &AodMemo, t: f64, depth: u32) -> Vec3 {
    if depth > MAX_CARRY_DEPTH {
        return Vec3::ZERO;
    }
    let mut fold = CarryFold::default();
    fold.feed(bindings, timeline, base, memo, t, depth);
    fold.offset_at(timeline, base, memo, t, depth)
}

// A binding channel folded up to some time: the summed displacement of every
// closed hold, the hold still open, and how many segments have been consumed.
// Closed holds never change, so a caller that samples the same atom at
// increasing times (smart-capture resolution) keeps one fold per atom and feeds
// it only the new segments, instead of replaying every earlier hold each time.
//
// The hold is the half-open interval [pickup, drop) under the same-time order
// **release < carrier-repositioning < grab**. The atom is grabbed at the
// carrier's position *at* the pickup (inclusive): whatever lands on that
// instant — a turn-on placing the carrier, an AOD tone coming into existence,
// a same-instant teleport — is part of the grab state, so the atom keeps its
// offset from there rather than inheriting it as a jump. (To make a held atom
// ride a teleport, schedule it *after* the pickup — the natural authoring.) A
// boundary close (Drop / re-Pickup) reads the carrier in *release* phase, so
// an instant event starting exactly at the drop is neither inherited by this
// hold nor double-counted by the next. The live close at the cursor is
// inclusive, so a teleport while still held carries the atom.
#[derive(Default)]
struct CarryFold {
    closed: Vec3,
    open: Option<(f64, crate::Carrier)>,
    consumed: usize,
}

impl CarryFold {
    // Consume the not-yet-seen segments of `bindings` that start at or before
    // `t`. `bindings` must only have grown at the end since the last call.
    fn feed(&mut self, bindings: &[Segment], timeline: &Timeline, base: &BaseState, memo: &AodMemo, t: f64, depth: u32) {
        for seg in &bindings[self.consumed.min(bindings.len())..] {
            if seg.start > t {
                break; // ordered; a later pickup/drop hasn't happened yet
            }
            self.consumed += 1;
            match &seg.kind {
                SegmentKind::Pickup { carrier } => {
                    self.close(seg.start, timeline, base, memo, depth); // re-pickup closes any prior hold
                    self.open = Some((seg.start, *carrier));
                }
                SegmentKind::Drop => self.close(seg.start, timeline, base, memo, depth),
                _ => {}
            }
        }
    }

    // Close the open hold at a boundary (release phase).
    fn close(&mut self, end: f64, timeline: &Timeline, base: &BaseState, memo: &AodMemo, depth: u32) {
        if let Some((p, carrier)) = self.open.take() {
            self.closed += hold_displacement(timeline, base, memo, carrier, p, end, true, depth);
        }
    }

    // The total carry at `t`: closed holds plus the open hold read live at `t`.
    fn offset_at(&self, timeline: &Timeline, base: &BaseState, memo: &AodMemo, t: f64, depth: u32) -> Vec3 {
        match self.open {
            Some((p, carrier)) => self.closed + hold_displacement(timeline, base, memo, carrier, p, t, false, depth),
            None => self.closed,
        }
    }
}

// The carrier's displacement over one hold, from the grab at `from` to `end`
// (read in release phase when `boundary`). Zero if the carrier is gone.
#[allow(clippy::too_many_arguments)]
fn hold_displacement(
    timeline: &Timeline,
    base: &BaseState,
    memo: &AodMemo,
    carrier: crate::Carrier,
    from: f64,
    end: f64,
    boundary: bool,
    depth: u32,
) -> Vec3 {
    match (
        carrier_position(timeline, base, memo, carrier, from, false, depth),
        carrier_position(timeline, base, memo, carrier, end, boundary, depth),
    ) {
        (Some(a), Some(b)) => b - a,
        _ => Vec3::ZERO,
    }
}

// A carrier's absolute position at `time`: a tweezer's accumulated trap motion,
// or an AOD tone crossing `(xi, yi)` folded from the AOD lane. `None` if the
// carrier or tone is gone. `release` reads the *half-open* instant — events
// starting exactly at `time` are excluded — used at a drop boundary so a
// same-instant repositioning is not inherited (see [`carry_offset`]).
fn carrier_position(
    timeline: &Timeline,
    base: &BaseState,
    memo: &AodMemo,
    carrier: crate::Carrier,
    time: f64,
    release: bool,
    depth: u32,
) -> Option<Vec3> {
    if depth > MAX_CARRY_DEPTH {
        return None;
    }
    match carrier {
        crate::Carrier::Trap(id) => {
            let from = base.traps.get(id)?.position;
            let track = timeline.tracks.get(&TrackId::Trap(TrapRef::Scene(id)));
            let own = track
                .and_then(|tr| {
                    if release {
                        tr.accumulate_before(ChannelKind::Motion, from, time)
                    } else {
                        tr.motion_at(from, time)
                    }
                })
                .unwrap_or(from);
            // A tweezer that is itself a group member rides the group: add its own
            // carry (read from its bind channel) so atom→tweezer→group composes.
            let carry = track
                .map(|tr| carry_offset_at(tr.channel(ChannelKind::Binding), timeline, base, memo, time, depth + 1))
                .unwrap_or(Vec3::ZERO);
            Some(own + carry)
        }
        crate::Carrier::Group(gid) => {
            // The group has no position of its own; it accumulates its moves from
            // the anchor's base position. That reference cancels in the carry
            // difference, so a group or anchor with no baseline entry still
            // carries correctly off its track: fall back to the origin rather
            // than bailing.
            let from = base
                .groups
                .get(gid)
                .and_then(|g| group_anchor_base(base, g.anchor, 0))
                .unwrap_or(Vec3::ZERO);
            let track = timeline.tracks.get(&TrackId::Group(gid));
            let own = track
                .and_then(|tr| {
                    if release {
                        tr.accumulate_before(ChannelKind::Motion, from, time)
                    } else {
                        tr.motion_at(from, time)
                    }
                })
                .unwrap_or(from);
            // A nested group rides its parent the same way a tweezer does.
            let carry = track
                .map(|tr| carry_offset_at(tr.channel(ChannelKind::Binding), timeline, base, memo, time, depth + 1))
                .unwrap_or(Vec3::ZERO);
            Some(own + carry)
        }
        crate::Carrier::AodTone { aod, xi, yi } => {
            let anchor = base.aods.get(aod)?.anchor;
            let s = aod_state(timeline, base, memo, aod, time, release)?;
            Some(anchor + Vec3::new(*s.x_tones.get(xi)?, *s.y_tones.get(yi)?, 0.0))
        }
    }
}

// Per-seek memo of folded AOD states, keyed by (aod, time bits, release). Carry
// reads the same few pickup/drop instants for every carried atom, so folding
// the lane once per instant instead of once per atom and hold keeps a seek
// linear in the atom count.
type AodMemo = std::cell::RefCell<HashMap<(crate::AodId, u64, bool), Option<std::rc::Rc<crate::AodState>>>>;

// The AOD's folded state at `time` (`release`: half-open, see
// [`carrier_position`]), memoised in `memo` and shared, so a hit costs no copy.
// `None` if the AOD is gone.
fn aod_state(
    timeline: &Timeline,
    base: &BaseState,
    memo: &AodMemo,
    aod: crate::AodId,
    time: f64,
    release: bool,
) -> Option<std::rc::Rc<crate::AodState>> {
    memo.borrow_mut()
        .entry((aod, time.to_bits(), release))
        .or_insert_with(|| {
            let base_state = crate::AodState::from(base.aods.get(aod)?);
            let ops = timeline.tracks.get(&TrackId::Aod(aod)).map(|tr| tr.aod_ops()).unwrap_or_default();
            Some(std::rc::Rc::new(if release {
                crate::aod_schedule::state_before(&base_state, &ops, time)
            } else {
                crate::aod_schedule::state_at(&base_state, &ops, time)
            }))
        })
        .clone()
}

// The base (un-moved) position of a group's anchor member, following nested
// anchors. Used as the reference a group's moves accumulate from. Depth-guarded
// against a malformed anchor cycle (membership cycles are rejected on add).
fn group_anchor_base(base: &BaseState, member: crate::GroupMember, depth: u32) -> Option<Vec3> {
    if depth > MAX_CARRY_DEPTH {
        return None;
    }
    match member {
        crate::GroupMember::Atom(a) => base.atoms.get(a).map(|x| x.position),
        crate::GroupMember::Trap(t) => base.traps.get(t).map(|x| x.position),
        crate::GroupMember::Group(g) => {
            let inner = base.groups.get(g)?;
            group_anchor_base(base, inner.anchor, depth + 1)
        }
    }
}

/// Each atom's resolved binding timeline plus the conflicts hit while resolving.
#[derive(Default)]
struct ResolvedBindings {
    per_atom: HashMap<AtomId, Vec<Segment>>,
    conflicts: Vec<crate::BindingConflict>,
}

// Resolve every atom's effective binding up to `t` by folding two sources in
// time order: explicit binds on each atom's `Binding` channel (which name the
// atom) and smart captures on each carrier's `Capture` channel (which name the
// atom only after scanning live positions). One atom holds one binding — a new
// grab closes the prior one (last-wins) and is recorded as a conflict. The
// resolved per-atom pickup/drop lists feed `carry_offset` unchanged, so an atom
// with only explicit binds resolves to exactly its `Binding` channel.
//
// ponytail: smart captures scan scene-owned (base-frame) atoms and carriers
// only — explicit `bind` still works for sequence-spawned entities. Lift to a
// materialized-atom scan if hand-offs to spawned atoms are ever needed.
fn resolve_bindings(
    timeline: &Timeline,
    base: &BaseState,
    memo: &AodMemo,
    live_seq_atoms: &HashMap<SeqAtomId, AtomId>,
    t: f64,
) -> ResolvedBindings {
    use crate::Carrier;
    // phase orders releases/drops (0) before grabs/binds (1) at the same instant,
    // matching `carry_offset`'s "release < reposition < grab" boundary rule.
    enum Ev {
        Bind { atom: AtomId, carrier: Carrier },
        Unbind { atom: AtomId },
        TrapGrab { trap: crate::TrapId, tol: f32 },
        TrapRelease { trap: crate::TrapId },
        AodGrab { aod: crate::AodId, tol: f32 },
        AodRelease { aod: crate::AodId },
    }
    let mut evs: Vec<(f64, u8, Ev)> = Vec::new();
    for (id, track) in &timeline.tracks {
        match id {
            TrackId::Atom(r) => {
                let Some(atom) = resolve_atom(*r, live_seq_atoms) else { continue };
                for seg in track.channel(ChannelKind::Binding) {
                    if seg.start > t { break; }
                    match &seg.kind {
                        SegmentKind::Pickup { carrier } => evs.push((seg.start, 1, Ev::Bind { atom, carrier: *carrier })),
                        SegmentKind::Drop => evs.push((seg.start, 0, Ev::Unbind { atom })),
                        _ => {}
                    }
                }
            }
            TrackId::Trap(TrapRef::Scene(trap)) => {
                for seg in track.channel(ChannelKind::Capture) {
                    if seg.start > t { break; }
                    match &seg.kind {
                        SegmentKind::PickupHere { tol } => evs.push((seg.start, 1, Ev::TrapGrab { trap: *trap, tol: *tol })),
                        SegmentKind::Release => evs.push((seg.start, 0, Ev::TrapRelease { trap: *trap })),
                        _ => {}
                    }
                }
            }
            TrackId::Aod(aod) => {
                for seg in track.channel(ChannelKind::Capture) {
                    if seg.start > t { break; }
                    match &seg.kind {
                        SegmentKind::PickupHere { tol } => evs.push((seg.start, 1, Ev::AodGrab { aod: *aod, tol: *tol })),
                        SegmentKind::Release => evs.push((seg.start, 0, Ev::AodRelease { aod: *aod })),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    // Stable sort: equal-time, equal-phase events keep the gather order, which is
    // `TrackId` order (the track map is ordered), so conflicts resolve the same
    // way on every run.
    evs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));

    let mut out = ResolvedBindings::default();
    let mut holder: HashMap<AtomId, Carrier> = HashMap::new(); // atom -> its single carrier
    let mut folds: HashMap<AtomId, CarryFold> = HashMap::new(); // per-atom carry, advanced per capture

    // Release every atom currently bound to a carrier matching `pred`.
    let release_matching = |out: &mut ResolvedBindings, holder: &mut HashMap<AtomId, Carrier>, time: f64, pred: &dyn Fn(&Carrier) -> bool| {
        let victims: Vec<AtomId> = holder.iter().filter(|(_, c)| pred(c)).map(|(a, _)| *a).collect();
        for atom in victims {
            holder.remove(&atom);
            out.per_atom.entry(atom).or_default().push(Segment { start: time, duration: 0.0, kind: SegmentKind::Drop });
        }
    };

    // Atom positions sampled for the last capture, reused by the next capture at
    // the same instant: a pickup adds zero carry at its own instant, so grabs
    // alone cannot move an atom. Anything else at that instant (a release,
    // unbind or bind, or a grab that displaced an atom from another carrier)
    // may, so it drops the sample.
    let mut sample: Option<(f64, Vec<(AtomId, Vec3)>)> = None;
    for (time, _phase, ev) in evs {
        match ev {
            Ev::Unbind { atom } => {
                sample = None;
                if holder.remove(&atom).is_some() {
                    out.per_atom.entry(atom).or_default().push(Segment { start: time, duration: 0.0, kind: SegmentKind::Drop });
                }
            }
            Ev::TrapRelease { trap } => {
                sample = None;
                release_matching(&mut out, &mut holder, time, &|c| *c == Carrier::Trap(trap));
            }
            Ev::AodRelease { aod } => {
                sample = None;
                release_matching(&mut out, &mut holder, time, &|c| matches!(c, Carrier::AodTone { aod: a, .. } if *a == aod));
            }
            Ev::Bind { atom, carrier } => {
                sample = None;
                do_pickup(&mut out, &mut holder, atom, carrier, time);
            }
            Ev::TrapGrab { trap, tol } => {
                let c = Carrier::Trap(trap);
                let Some(pos) = carrier_position(timeline, base, memo, c, time, false, 0) else { continue };
                let atoms = match sample.take() {
                    Some((at, atoms)) if at == time => atoms,
                    _ => live_atom_positions(timeline, base, memo, &out, &mut folds, live_seq_atoms, time),
                };
                let conflicts = out.conflicts.len();
                if let Some(atom) = nearest_atom(&atoms, pos, tol) {
                    do_pickup(&mut out, &mut holder, atom, c, time);
                }
                if out.conflicts.len() == conflicts {
                    sample = Some((time, atoms));
                }
            }
            Ev::AodGrab { aod, tol } => {
                // Positions are sampled once per grab, not per tone: grabs within
                // this event cannot move any atom (see `sample`).
                let Some((xs, ys, z)) = aod_tone_coords(timeline, base, memo, aod, time) else { continue };
                let atoms = match sample.take() {
                    Some((at, atoms)) if at == time => atoms,
                    _ => live_atom_positions(timeline, base, memo, &out, &mut folds, live_seq_atoms, time),
                };
                let conflicts = out.conflicts.len();
                for (xi, yi, atom) in nearest_atom_per_tone(&atoms, &xs, &ys, z, tol) {
                    do_pickup(&mut out, &mut holder, atom, Carrier::AodTone { aod, xi, yi }, time);
                }
                if out.conflicts.len() == conflicts {
                    sample = Some((time, atoms));
                }
            }
        }
    }
    out
}

// Bind `atom` to `carrier` at `time`, enforcing one binding per atom: a grab on
// an atom already held by a *different* carrier wins (last-wins) and records a
// conflict so an editor can warn; re-grabbing the same carrier is a no-op.
fn do_pickup(
    out: &mut ResolvedBindings,
    holder: &mut HashMap<AtomId, crate::Carrier>,
    atom: AtomId,
    carrier: crate::Carrier,
    time: f64,
) {
    match holder.get(&atom) {
        Some(c) if *c == carrier => return, // already on this carrier
        Some(prev) => {
            out.conflicts.push(crate::BindingConflict { atom, time: time as f32, dropped: *prev, kept: carrier });
            out.per_atom.entry(atom).or_default().push(Segment { start: time, duration: 0.0, kind: SegmentKind::Drop });
        }
        None => {}
    }
    holder.insert(atom, carrier);
    out.per_atom.entry(atom).or_default().push(Segment { start: time, duration: 0.0, kind: SegmentKind::Pickup { carrier } });
}

// Every live atom's resolved position at `t` (own motion + carry from bindings
// resolved so far), over scene-owned atoms and sequence-spawned ones that have
// materialised by `t`. `folds` carries each atom's closed holds between calls;
// calls must come at non-decreasing `t` (resolution runs in time order).
fn live_atom_positions(
    timeline: &Timeline,
    base: &BaseState,
    memo: &AodMemo,
    resolved: &ResolvedBindings,
    folds: &mut HashMap<AtomId, CarryFold>,
    live_seq_atoms: &HashMap<SeqAtomId, AtomId>,
    t: f64,
) -> Vec<(AtomId, Vec3)> {
    let mut out = Vec::new();
    let mut push = |id: AtomId, spawn_pos: Vec3, visible: bool, track: Option<&crate::Track>| {
        // A hidden atom (despawned, lost or hidden) is not there to grab.
        let shown = track
            .and_then(|tr| tr.active_at(ChannelKind::Visibility, t))
            .and_then(Segment::visibility)
            .unwrap_or(visible);
        if !shown {
            return;
        }
        let mut p = track.and_then(|tr| tr.motion_at(spawn_pos, t)).unwrap_or(spawn_pos);
        if let Some(b) = resolved.per_atom.get(&id) {
            let fold = folds.entry(id).or_default();
            fold.feed(b, timeline, base, memo, t, 0);
            p += fold.offset_at(timeline, base, memo, t, 0);
        }
        out.push((id, p));
    };
    for (id, atom) in &base.atoms {
        push(id, atom.position, atom.visible, timeline.tracks.get(&TrackId::Atom(AtomRef::Scene(id))));
    }
    // Sequence-spawned atoms live in the timeline, not the base; include any
    // that have spawned (and not despawned) by `t`, keyed to their live id.
    for (tid, track) in &timeline.tracks {
        let TrackId::Atom(AtomRef::Seq(sid)) = tid else { continue };
        let Some(sp) = &track.spawn else { continue };
        if f64::from(sp.time) > t || track.despawn.is_some_and(|d| t >= f64::from(d)) { continue; }
        let SpawnTemplate::Atom { atom, .. } = &sp.template else { continue };
        let Some(&live_id) = live_seq_atoms.get(sid) else { continue };
        push(live_id, atom.position, atom.visible, Some(track));
    }
    out
}

// The atom nearest to `pos` within `tol`, from positions sampled by
// `live_atom_positions`. Ties keep the first sampled.
fn nearest_atom(atoms: &[(AtomId, Vec3)], pos: Vec3, tol: f32) -> Option<AtomId> {
    let mut best: Option<(f32, AtomId)> = None;
    for &(id, p) in atoms {
        let d = (p - pos).length();
        if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, id));
        }
    }
    best.map(|(_, id)| id)
}

// An enabled AOD's absolute tone coordinates at `time`: world x of each x-tone,
// world y of each y-tone, and the spots' z. `None` if the AOD is off or gone.
// Mirrors the AOD branch of `carrier_position`.
fn aod_tone_coords(
    timeline: &Timeline,
    base: &BaseState,
    memo: &AodMemo,
    aod: crate::AodId,
    t: f64,
) -> Option<(Vec<f32>, Vec<f32>, f32)> {
    let anchor = base.aods.get(aod)?.anchor;
    let s = aod_state(timeline, base, memo, aod, t, false)?;
    if !s.enabled || s.x_tones.is_empty() || s.y_tones.is_empty() {
        return None;
    }
    let xs = s.x_tones.iter().map(|x| anchor.x + x).collect();
    let ys = s.y_tones.iter().map(|y| anchor.y + y).collect();
    Some((xs, ys, anchor.z))
}

// For every tone crossing (xs[xi], ys[yi], z), the nearest atom within `tol`,
// as (xi, yi, atom) in (xi, yi) order. Ties keep the first atom in `atoms`.
//
// Instead of testing every crossing against every atom (O(tones · atoms)), each
// atom looks up only the x- and y-tones within `tol` of it by binary search, so
// the cost is O((atoms + tones) · log tones) plus the few crossings near atoms.
fn nearest_atom_per_tone(
    atoms: &[(AtomId, Vec3)],
    xs: &[f32],
    ys: &[f32],
    z: f32,
    tol: f32,
) -> Vec<(usize, usize, AtomId)> {
    let sorted = |v: &[f32]| {
        let mut s: Vec<(f32, usize)> = v.iter().copied().zip(0..).collect();
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
        s
    };
    let (sx, sy) = (sorted(xs), sorted(ys));
    // A slightly widened window: it only preselects, the exact distance test
    // below decides, so rounding at the window edge cannot drop a match.
    let pad = tol + tol.abs() * 1e-5 + 1e-6;
    let window = |s: &[(f32, usize)], c: f32| {
        let lo = s.partition_point(|p| p.0 < c - pad);
        let hi = s.partition_point(|p| p.0 <= c + pad);
        lo..hi
    };
    let mut best: HashMap<(usize, usize), (f32, AtomId)> = HashMap::new();
    for &(id, p) in atoms {
        for &(x, xi) in &sx[window(&sx, p.x)] {
            for &(y, yi) in &sy[window(&sy, p.y)] {
                let d = (p - Vec3::new(x, y, z)).length();
                if d <= tol {
                    best.entry((xi, yi))
                        .and_modify(|b| if d < b.0 { *b = (d, id) })
                        .or_insert((d, id));
                }
            }
        }
    }
    let mut out: Vec<_> = best.into_iter().map(|((xi, yi), (_, id))| (xi, yi, id)).collect();
    out.sort_unstable_by_key(|&(xi, yi, _)| (xi, yi));
    out
}

#[cfg(test)]
mod tone_match_tests {
    use glam::Vec3;
    use slotmap::SlotMap;

    use super::{nearest_atom, nearest_atom_per_tone};
    use crate::AtomId;

    #[test]
    fn windowed_match_equals_brute_force() {
        // Unsorted, uneven tones; atoms scattered around them, some off-plane,
        // some equidistant from two tones, some near nothing.
        let xs = [4.0, -1.0, 0.3, 2.0, 0.9];
        let ys = [1.0, -2.0, 0.5];
        let z = 0.25;
        let mut keys: SlotMap<AtomId, ()> = SlotMap::with_key();
        let mut atoms = Vec::new();
        let mut v = 0.37_f32;
        for _ in 0..300 {
            // Deterministic pseudo-random coordinates in a box around the grid.
            let mut next = || { v = (v * 97.13 + 0.61).fract(); v };
            let p = Vec3::new(next() * 7.0 - 2.0, next() * 5.0 - 3.0, z + next() * 0.4 - 0.2);
            atoms.push((keys.insert(()), p));
        }
        atoms.push((keys.insert(()), Vec3::new(0.6, 0.5, z))); // midway between x = 0.3 and 0.9
        for tol in [0.05, 0.3, 0.75] {
            let mut brute = Vec::new();
            for (xi, &x) in xs.iter().enumerate() {
                for (yi, &y) in ys.iter().enumerate() {
                    if let Some(a) = nearest_atom(&atoms, Vec3::new(x, y, z), tol) {
                        brute.push((xi, yi, a));
                    }
                }
            }
            assert_eq!(nearest_atom_per_tone(&atoms, &xs, &ys, z, tol), brute, "tol = {tol}");
        }
    }
}

#[cfg(test)]
mod trajectory_tests {
    use glam::Vec3;

    use crate::trajectory::{
        DocEvent, EntityId, EventCategory, Trajectory, TrajectoryError, TrajectoryTrack,
        TRAJECTORY_SCHEMA_VERSION,
    };
    use crate::{Atom, AtomRef, ChannelKind, Scene, TrackId};

    fn track(target: EntityId, times: Vec<f32>, positions: Vec<Vec3>) -> TrajectoryTrack {
        TrajectoryTrack { target, times, positions }
    }

    #[test]
    fn sampled_interpolates_between_keyframes() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut doc = Trajectory::new();
        doc.tracks.push(track(
            EntityId::atom(scene.atom_key(atom)),
            vec![0.0, 2.0, 4.0],
            vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(4.0, 4.0, 0.0)],
        ));
        let report = scene.play_trajectory(&doc).unwrap();
        assert_eq!(report.resolved, 1);

        scene.advance(1.0); // t=1, halfway along first segment
        assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(2.0, 0.0, 0.0));
        scene.advance(2.0); // t=3, halfway along second segment
        assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(4.0, 2.0, 0.0));
        scene.advance(5.0); // past end, snaps to last sample
        assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(4.0, 4.0, 0.0));
    }

    #[test]
    fn single_sample_holds_position() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut doc = Trajectory::new();
        doc.tracks.push(track(
            EntityId::atom(scene.atom_key(atom)),
            vec![0.0],
            vec![Vec3::new(3.0, 3.0, 0.0)],
        ));
        scene.play_trajectory(&doc).unwrap();
        scene.advance(0.5);
        assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(3.0, 3.0, 0.0));
    }

    #[test]
    fn empty_and_mismatched_tracks_are_skipped_not_fatal() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let key = scene.atom_key(atom);
        let mut doc = Trajectory::new();
        doc.tracks.push(track(EntityId::atom(key), vec![], vec![]));
        doc.tracks.push(track(EntityId::atom(key), vec![0.0, 1.0], vec![Vec3::ZERO]));
        let report = scene.play_trajectory(&doc).unwrap();
        assert_eq!(report.resolved, 0);
        assert_eq!(report.unresolved, 2);
    }

    #[test]
    fn unresolved_target_is_reported() {
        let mut scene = Scene::new();
        let mut doc = Trajectory::new();
        doc.tracks.push(track(EntityId::atom(999), vec![0.0, 1.0], vec![Vec3::ZERO, Vec3::X]));
        let report = scene.play_trajectory(&doc).unwrap();
        assert_eq!(report.resolved, 0);
        assert_eq!(report.unresolved, 1);
    }

    #[test]
    fn unsorted_times_are_sorted_with_a_warning() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut doc = Trajectory::new();
        doc.tracks.push(track(
            EntityId::atom(scene.atom_key(atom)),
            vec![2.0, 0.0],
            vec![Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO],
        ));
        let report = scene.play_trajectory(&doc).unwrap();
        assert_eq!(report.resolved, 1);
        assert!(report.warnings.iter().any(|w| w.contains("monotonic")));
        scene.advance(1.0);
        assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(1.0, 0.0, 0.0));
    }

    #[test]
    fn newer_schema_is_rejected() {
        let mut scene = Scene::new();
        let mut doc = Trajectory::new();
        doc.schema_version = TRAJECTORY_SCHEMA_VERSION + 1;
        assert_eq!(
            scene.play_trajectory(&doc).unwrap_err(),
            TrajectoryError::UnsupportedSchema(TRAJECTORY_SCHEMA_VERSION + 1),
        );
    }

    #[test]
    fn seek_then_tick_matches_direct_playback() {
        let build = || {
            let mut scene = Scene::new();
            let atom = scene.add_atom(Atom::new(Vec3::ZERO));
            let mut doc = Trajectory::new();
            doc.tracks.push(track(
                EntityId::atom(scene.atom_key(atom)),
                vec![0.0, 4.0],
                vec![Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0)],
            ));
            scene.play_trajectory(&doc).unwrap();
            (scene, atom)
        };

        let (mut direct, a1) = build();
        direct.advance(3.0);
        let (mut sought, a2) = build();
        sought.seek(3.0);
        assert_eq!(
            direct.atom(a1).unwrap().position,
            sought.atom(a2).unwrap().position
        );
    }

    #[test]
    fn chained_play_appends_and_seeds_from_end_state() {
        use crate::Sequence;
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut s1 = Sequence::new(5.0);
        s1.move_atom(a, Vec3::new(4.0, 0.0, 0.0));
        scene.append(&s1).unwrap();
        let first_end = scene.timeline_duration();

        // Second sequence is compiled from the end-state (atom at x=4) and
        // appended after the first; its move starts at the join.
        let mut s2 = Sequence::new(5.0);
        s2.move_atom(a, Vec3::new(0.0, 4.0, 0.0)); // (4,0) -> (4,4)
        scene.append(&s2).unwrap();

        let segs = scene.track(TrackId::Atom(AtomRef::Scene(a))).unwrap().channel(ChannelKind::Motion);
        assert_eq!(segs.len(), 2, "appended move should add a second motion segment");
        assert!(segs[1].start >= f64::from(first_end) - 1e-4, "second move must start at/after the join");
        // Playing to the end lands at the second target.
        scene.seek(scene.timeline_duration());
        assert!((scene.atom(a).unwrap().position - Vec3::new(4.0, 4.0, 0.0)).length() < 1e-2);
    }

    #[test]
    fn time_scale_stretches_playback() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.set_time_scale(0.5);
        let mut doc = Trajectory::new();
        doc.tracks.push(track(
            EntityId::atom(scene.atom_key(atom)),
            vec![0.0, 2.0],
            vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)],
        ));
        scene.play_trajectory(&doc).unwrap();
        scene.advance(2.0); // 2 wall-seconds * 0.5 = 1.0 scene-time
        assert_eq!(scene.atom(atom).unwrap().position, Vec3::new(1.0, 0.0, 0.0));
    }

    #[test]
    fn events_fire_once_and_not_on_re_tick_or_seek() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut doc = Trajectory::new();
        doc.tracks.push(track(
            EntityId::atom(scene.atom_key(atom)),
            vec![0.0, 4.0],
            vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)],
        ));
        doc.events.push(DocEvent {
            time: 1.0,
            label: "readout".into(),
            target: None,
            category: EventCategory::Measurement,
        });
        scene.play_trajectory(&doc).unwrap();

        scene.advance(0.5); // t=0.5, before the event
        assert!(scene.drain_timeline_events().is_empty());
        scene.advance(1.0); // t=1.5, crosses the event
        let fired = scene.drain_timeline_events();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].label, "readout");
        assert_eq!(fired[0].category, EventCategory::Measurement);
        scene.advance(1.0); // t=2.5, no re-fire
        assert!(scene.drain_timeline_events().is_empty());

        // Seeking back before the event then forward past it does not replay.
        scene.seek(0.0);
        assert!(scene.drain_timeline_events().is_empty());
        scene.advance(0.5); // t=0.5, still before
        assert!(scene.drain_timeline_events().is_empty());
    }

    #[test]
    fn marker_at_zero_fires_on_first_tick() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut doc = Trajectory::new();
        doc.tracks.push(track(
            EntityId::atom(scene.atom_key(atom)),
            vec![0.0, 2.0],
            vec![Vec3::ZERO, Vec3::X],
        ));
        doc.events.push(DocEvent {
            time: 0.0,
            label: "start".into(),
            target: None,
            category: EventCategory::Marker,
        });
        scene.play_trajectory(&doc).unwrap();
        scene.advance(0.1);
        let fired = scene.drain_timeline_events();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].label, "start");
    }

    #[cfg(feature = "serde")]
    #[test]
    fn trajectory_json_roundtrip() {
        let mut doc = Trajectory::new();
        doc.units.time = Some("µs".into());
        doc.units.time_us = Some(1.0);
        doc.tracks.push(track(
            EntityId::atom(42),
            vec![0.0, 1.0],
            vec![Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0)],
        ));
        doc.measurements.push(DocEvent {
            time: 0.5,
            label: "m".into(),
            target: Some(EntityId::atom(42)),
            category: EventCategory::Measurement,
        });
        let json = doc.to_json().unwrap();
        // The document key matches the schema's `trajectories` payload name.
        assert!(json.contains("\"trajectories\""));
        let back = Trajectory::from_json(&json).unwrap();
        assert_eq!(back.tracks.len(), 1);
        assert_eq!(back.tracks[0].times, vec![0.0, 1.0]);
        assert_eq!(back.measurements.len(), 1);
        assert_eq!(back.units.time.as_deref(), Some("µs"));
    }
}

// The track map's iteration order decides spawn materialisation and the
// tiebreak between same-instant captures, so it must not vary between runs.
#[cfg(test)]
mod order_tests {
    use glam::Vec3;

    use crate::{Atom, Scene, Sequence, Trap, TrapKind};

    // Each fresh `Scene` would get its own randomly seeded hash map, so a few
    // rebuilds catch an order that depends on hashing.
    const RUNS: usize = 8;

    #[test]
    fn spawned_atoms_iterate_in_spawn_order() {
        for _ in 0..RUNS {
            let mut scene = Scene::new();
            let mut seq = Sequence::new(5.0);
            for i in 0..16 {
                seq.spawn_atom(Atom::new(Vec3::new(i as f32, 0.0, 0.0)), None);
            }
            scene.append(&seq).unwrap();
            scene.seek(scene.timeline_duration());
            let xs: Vec<f32> = scene.atoms().map(|(_, a)| a.position.x).collect();
            assert_eq!(xs, (0..16).map(|i| i as f32).collect::<Vec<_>>());
        }
    }

    #[test]
    fn same_instant_capture_conflict_has_a_stable_winner() {
        for _ in 0..RUNS {
            let mut scene = Scene::new();
            let first = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
            let second = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
            let atom = scene.add_atom(Atom::new(Vec3::ZERO));
            let mut seq = Sequence::new(5.0);
            seq.pickup(first, 0.5);
            seq.pickup(second, 0.5);
            seq.wait_all(0.0);
            seq.move_tweezer(first, Vec3::new(0.0, 4.0, 0.0));
            seq.move_tweezer(second, Vec3::new(4.0, 0.0, 0.0));
            scene.append(&seq).unwrap();
            scene.seek(scene.timeline_duration());
            // Grabs of a held atom are last-wins; the later-created trap is last.
            let p = scene.atom(atom).unwrap().position;
            assert!((p - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-3, "atom at {p:?}");
            assert_eq!(scene.binding_conflicts().len(), 1);
        }
    }
}
