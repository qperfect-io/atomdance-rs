// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Per-property tween starters (`animate_*`) and one-shot physical moves on
//! [`Scene`].
//!
//! These are not a separate system: each call **appends a [`Segment`] to the
//! session timeline** at the current cursor, so it scrubs, replays, and exports
//! exactly like a compiled [`Sequence`](crate::Sequence). Property tweens
//! (colour, opacity, intensity, camera) carry an [`Easing`](crate::Easing);
//! **position is always physical** — it moves along a motion profile, never an
//! eased visual tween — so positions change only through `move_*_in`,
//! [`Sequence`](crate::Sequence) moves, or a [`Trajectory`](crate::trajectory::Trajectory).

use glam::Vec3;

use super::Scene;
use crate::playback::Playhead;
use crate::timeline::{
    fade_segment, is_spawned, sane_duration, ChannelKind, Segment, SegmentKind, SpawnSegment,
    SpawnTemplate, Timeline, TrackId,
};
use crate::{
    AodId, Atom, AtomId, AtomRef, Carrier, Color, Curve, SeqAtomId, SeqShapeId, SeqTrapId,
    Shape, ShapeRef, Trap, Transition, TrapId, TrapRef,
};

impl Scene {
    /// Move a scene atom to `to` in exactly `duration`, starting at the current
    /// cursor. Physical (constant-jerk S-curve) — the replacement for the old
    /// eased position tween. `to` is in world units; `duration` in scene-time
    /// units.
    ///
    /// NOTE: This `Scene::move_*_in` takes an **absolute** target (`to` — a
    /// go-to position), whereas the same-named
    /// [`Sequence::move_atom_in`](crate::Sequence::move_atom_in) takes a
    /// **relative** displacement (`delta`). The verbs match but the semantics
    /// are opposite; the divergence is intentional (renaming either is a
    /// wrapper/ABI break) but easy to confuse — pick the one matching your
    /// argument's meaning.
    /// Returns `false` if `id` is stale (nothing moves), letting a caller
    /// surface the miss instead of silently no-oping.
    pub fn move_atom_in(&mut self, id: AtomId, to: Vec3, duration: f32) -> bool {
        let Some(atom) = self.evaluated.atoms.get(id) else { return false };
        let from = atom.position;
        let start = self.cursor();
        self.push_segment(self.atom_owner(id), ChannelKind::Motion, Segment::cj_move(f64::from(start), to - from, duration));
        true
    }

    /// Trap analogue of [`move_atom_in`](Self::move_atom_in). `to` is an
    /// **absolute** target in world units; `duration` in scene-time units.
    ///
    /// NOTE: like [`move_atom_in`](Self::move_atom_in), this is absolute (go-to)
    /// while the same-named
    /// [`Sequence::move_trap_in`](crate::Sequence::move_trap_in) is relative
    /// (displacement).
    pub fn move_trap_in(&mut self, id: TrapId, to: Vec3, duration: f32) -> bool {
        let Some(trap) = self.evaluated.traps.get(id) else { return false };
        let from = trap.position;
        let start = self.cursor();
        self.push_segment(self.trap_owner(id), ChannelKind::Motion, Segment::cj_move(f64::from(start), to - from, duration));
        true
    }

    /// Tween an atom's colour to `to`, starting at the cursor plus the
    /// transition's delay. Returns `false` if the atom does not exist.
    pub fn animate_atom_color(&mut self, id: AtomId, to: Color, transition: Transition) -> bool {
        let Some(atom) = self.evaluated.atoms.get(id) else { return false };
        // Resolve against the theme so a tween starting from a `None` override
        // animates from the current visible colour, not a null.
        let from = atom.style.color.unwrap_or_else(|| self.evaluated.theme.atom_style().color);
        let start = self.cursor() + transition.delay;
        self.push_segment(self.atom_owner(id), ChannelKind::Color, Segment {
            start: f64::from(start),
            duration: f64::from(transition.duration),
            kind: SegmentKind::Color { from, to, easing: transition.easing },
        });
        true
    }

    /// Tween a trap's colour to `to`, starting at the cursor plus the
    /// transition's delay. Returns `false` if the trap does not exist.
    pub fn animate_trap_color(&mut self, id: TrapId, to: Color, transition: Transition) -> bool {
        let Some(trap) = self.evaluated.traps.get(id) else { return false };
        let from = trap.style.color.unwrap_or_else(|| self.evaluated.theme.trap_style().color);
        let start = self.cursor() + transition.delay;
        self.push_segment(self.trap_owner(id), ChannelKind::Color, Segment {
            start: f64::from(start),
            duration: f64::from(transition.duration),
            kind: SegmentKind::Color { from, to, easing: transition.easing },
        });
        true
    }

    /// Tween an atom's opacity to `to`, starting at the cursor plus the
    /// transition's delay. Returns `false` if the atom does not exist.
    pub fn animate_atom_opacity(&mut self, id: AtomId, to: f32, transition: Transition) -> bool {
        let Some(atom) = self.evaluated.atoms.get(id) else { return false };
        let from = atom.style.opacity.unwrap_or_else(|| self.evaluated.theme.atom_style().opacity);
        let start = self.cursor() + transition.delay;
        self.push_segment(self.atom_owner(id), ChannelKind::Opacity, Segment {
            start: f64::from(start),
            duration: f64::from(transition.duration),
            kind: SegmentKind::Opacity { from, to, easing: transition.easing },
        });
        true
    }

    /// Tween a trap's intensity to `to`, starting at the cursor plus the
    /// transition's delay. Returns `false` if the trap does not exist.
    pub fn animate_trap_intensity(&mut self, id: TrapId, to: f32, transition: Transition) -> bool {
        let Some(trap) = self.evaluated.traps.get(id) else { return false };
        let from = trap.intensity;
        let start = self.cursor() + transition.delay;
        self.push_segment(self.trap_owner(id), ChannelKind::Intensity, Segment {
            start: f64::from(start),
            duration: f64::from(transition.duration),
            kind: SegmentKind::Intensity { from, to, easing: transition.easing },
        });
        true
    }

    // Instant changes at the cursor — the Animate-mode equivalent of editing a
    // property. Each appends a zero-duration segment on the relevant channel.

    /// Instantly set an atom's position at the cursor (a `Teleport`).
    pub fn teleport_atom(&mut self, id: AtomId, to: Vec3) {
        let start = self.cursor();
        self.push_segment(self.atom_owner(id), ChannelKind::Motion, Segment {
            start: f64::from(start), duration: 0.0, kind: SegmentKind::Teleport { to },
        });
    }

    /// Instantly set a trap's position at the cursor (a `Teleport`).
    pub fn teleport_trap(&mut self, id: TrapId, to: Vec3) {
        let start = self.cursor();
        self.push_segment(self.trap_owner(id), ChannelKind::Motion, Segment {
            start: f64::from(start), duration: 0.0, kind: SegmentKind::Teleport { to },
        });
    }

    /// Instantly flip an atom's visibility at the cursor.
    pub fn set_atom_visible_at(&mut self, id: AtomId, visible: bool) {
        let start = self.cursor();
        self.push_segment(self.atom_owner(id), ChannelKind::Visibility, Segment {
            start: f64::from(start), duration: 0.0, kind: SegmentKind::Visibility { visible },
        });
    }

    /// Instantly flip a trap's visibility at the cursor.
    pub fn set_trap_visible_at(&mut self, id: TrapId, visible: bool) {
        let start = self.cursor();
        self.push_segment(self.trap_owner(id), ChannelKind::Visibility, Segment {
            start: f64::from(start), duration: 0.0, kind: SegmentKind::Visibility { visible },
        });
    }

    /// Instantly (re)turn-on an AOD at the cursor with the given tone offsets —
    /// the Animate-mode result of editing its tones. Turning on an on array just
    /// re-instantiates the tones.
    pub fn aod_turn_on_at(&mut self, id: AodId, x_tones: Vec<f32>, y_tones: Vec<f32>, duration: f32) {
        let start = self.cursor();
        self.push_segment(TrackId::Aod(id), ChannelKind::Aod, Segment {
            start: f64::from(start), duration: f64::from(duration.max(0.0)), kind: SegmentKind::AodTurnOn { x_tones, y_tones },
        });
    }

    /// Turn an AOD off at the cursor (`duration > 0` fades the spots out).
    pub fn aod_turn_off_at(&mut self, id: AodId, duration: f32) {
        let start = self.cursor();
        self.push_segment(TrackId::Aod(id), ChannelKind::Aod, Segment {
            start: f64::from(start), duration: f64::from(duration.max(0.0)), kind: SegmentKind::AodTurnOff,
        });
    }

    /// Append a combined AOD tone sweep at the cursor: displace x-tones by `dx`
    /// and y-tones by `dy` over `duration` (either list empty for a still axis),
    /// shaped by `profile`. The Animate-mode result of dragging the tone lines.
    pub fn aod_sweep_at(
        &mut self,
        id: AodId,
        dx: Vec<f32>,
        dy: Vec<f32>,
        duration: f32,
        profile: Curve,
    ) {
        let start = self.cursor();
        self.push_segment(TrackId::Aod(id), ChannelKind::Aod, Segment {
            start: f64::from(start),
            duration: f64::from(duration.max(1e-3)),
            kind: SegmentKind::AodSweep { dx, dy, profile: profile.to_unit_motion_profile() },
        });
    }

    /// Turn a tweezer on at the cursor, teleporting it to `to` and enabling it.
    /// A real on/off instruction (like an AOD's), distinct from a visibility flip:
    /// the trap jumps to `to` (a Motion teleport) and the Power lane marks it on.
    /// `duration > 0` fades it in; the marker renders as a diamond (0) or bar (>0).
    pub fn turn_trap_on_at(&mut self, id: TrapId, to: Vec3, duration: f32) {
        let start = self.cursor();
        let owner = self.trap_owner(id);
        // Position: a teleport composes with the displacement-based Motion channel.
        self.push_segment(owner, ChannelKind::Motion, Segment {
            start: f64::from(start),
            duration: 0.0,
            kind: SegmentKind::Teleport { to },
        });
        self.push_segment(owner, ChannelKind::Power, Segment {
            start: f64::from(start),
            duration: f64::from(duration.max(0.0)),
            kind: SegmentKind::TurnOn { to },
        });
    }

    /// Fire `gate` on `groups` at the cursor for `duration`, optionally
    /// illuminating `zone` — the Animate-mode result of firing a gate on a
    /// selection. Each inner list is one simultaneous gate instance, whose
    /// members are traps or atoms (see [`GateTarget`](crate::GateTarget)).
    pub fn fire_gate_at<T: Into<crate::GateTarget>>(
        &mut self,
        gate: crate::GateId,
        groups: Vec<Vec<T>>,
        zone: Option<crate::ZoneId>,
        duration: f32,
    ) {
        let start = self.cursor();
        self.push_segment(TrackId::Gate(gate), ChannelKind::Gate, Segment {
            start: f64::from(start),
            duration: f64::from(duration.max(0.0)),
            kind: SegmentKind::GateFire { groups: crate::timeline::gate_groups(groups), zone },
        });
    }

    /// Turn a tweezer off at the cursor (`duration > 0` fades it out).
    pub fn turn_trap_off_at(&mut self, id: TrapId, duration: f32) {
        let start = self.cursor();
        self.push_segment(self.trap_owner(id), ChannelKind::Power, Segment {
            start: f64::from(start),
            duration: f64::from(duration.max(0.0)),
            kind: SegmentKind::TurnOff,
        });
    }

    /// Mark `atom` as bound to `carrier` at the cursor (a pickup). A visible
    /// timeline marker; the carried motion is realized as moves on the atom's
    /// Motion channel when the carrier subsequently moves.
    pub fn bind_atom_at(&mut self, atom: AtomId, carrier: Carrier) {
        let start = self.cursor();
        self.push_segment(self.atom_owner(atom), ChannelKind::Binding, Segment {
            start: f64::from(start),
            duration: 0.0,
            kind: SegmentKind::Pickup { carrier },
        });
    }

    /// Mark `atom` as released at the cursor (a drop). See [`bind_atom_at`](Self::bind_atom_at).
    pub fn unbind_atom_at(&mut self, atom: AtomId) {
        let start = self.cursor();
        self.push_segment(self.atom_owner(atom), ChannelKind::Binding, Segment {
            start: f64::from(start),
            duration: 0.0,
            kind: SegmentKind::Drop,
        });
    }

    /// Lose `atom` at the cursor: it drops off its carrier, fades out over
    /// `fade` and leaves a ghost marker. The Animate-mode form of
    /// [`Sequence::lose`](crate::Sequence::lose); also records a `"loss"`
    /// measurement event.
    pub fn lose_atom_at(&mut self, atom: AtomId, fade: f32) {
        let start = self.cursor();
        let fade = fade.max(0.0);
        let owner = self.atom_owner(atom);
        self.push_segment(owner, ChannelKind::Binding, Segment { start: f64::from(start), duration: 0.0, kind: SegmentKind::Drop });
        if fade > 0.0 {
            let from = self.atom(atom).and_then(|a| a.style.opacity).unwrap_or(1.0);
            self.push_segment(owner, ChannelKind::Opacity, Segment {
                start: f64::from(start),
                duration: f64::from(fade),
                kind: SegmentKind::Opacity { from, to: 0.0, easing: crate::Easing::Linear },
            });
        }
        self.push_segment(owner, ChannelKind::Visibility, Segment {
            start: f64::from(start + fade), duration: 0.0, kind: SegmentKind::Visibility { visible: false },
        });
        self.push_segment(owner, ChannelKind::Outcome, Segment { start: f64::from(start), duration: f64::from(fade), kind: SegmentKind::Loss });
        self.push_outcome_event(start, owner, "loss");
    }

    /// Herald `atoms` at the cursor: a ring flash over `duration` in the
    /// theme's success or failure colour. The Animate-mode form of
    /// [`Sequence::herald`](crate::Sequence::herald); also records one
    /// measurement event per atom.
    pub fn herald_at(&mut self, atoms: &[AtomId], success: bool, duration: f32) {
        let start = self.cursor();
        let label = if success { "herald: success" } else { "herald: failure" };
        for &atom in atoms {
            let owner = self.atom_owner(atom);
            self.push_segment(owner, ChannelKind::Outcome, Segment {
                start: f64::from(start), duration: f64::from(duration.max(0.0)), kind: SegmentKind::Herald { success },
            });
            self.push_outcome_event(start, owner, label);
        }
    }

    fn push_outcome_event(&mut self, time: f32, owner: TrackId, label: &str) {
        let TrackId::Atom(r) = owner else { return };
        if let Some(pb) = self.playhead.as_mut() {
            pb.timeline.push_event(crate::timeline::EventSegment {
                time,
                label: label.into(),
                target: Some(crate::AnyRef::Atom(r)),
                category: crate::EventCategory::Measurement,
            });
        }
    }

    /// Smart pickup at the cursor: at playback the tweezer grabs whatever atom
    /// sits within `tol` of its position. Unlike [`bind_atom_at`](Self::bind_atom_at)
    /// this names no atom — it is resolved against live positions, so editing
    /// earlier moves changes who is grabbed.
    pub fn trap_pickup_at(&mut self, trap: TrapId, tol: f32) {
        let start = self.cursor();
        self.push_segment(self.trap_owner(trap), ChannelKind::Capture, Segment {
            start: f64::from(start),
            duration: 0.0,
            kind: SegmentKind::PickupHere { tol },
        });
    }

    /// Release whatever the tweezer holds, at the cursor.
    pub fn trap_release_at(&mut self, trap: TrapId) {
        let start = self.cursor();
        self.push_segment(self.trap_owner(trap), ChannelKind::Capture, Segment {
            start: f64::from(start),
            duration: 0.0,
            kind: SegmentKind::Release,
        });
    }

    /// Smart pickup at the cursor on an AOD: grab one atom per occupied tone
    /// sitting within `tol`. See [`trap_pickup_at`](Self::trap_pickup_at).
    pub fn aod_pickup_at(&mut self, aod: AodId, tol: f32) {
        let start = self.cursor();
        self.push_segment(TrackId::Aod(aod), ChannelKind::Capture, Segment {
            start: f64::from(start),
            duration: 0.0,
            kind: SegmentKind::PickupHere { tol },
        });
    }

    /// Release every atom the AOD holds, at the cursor.
    pub fn aod_release_at(&mut self, aod: AodId) {
        let start = self.cursor();
        self.push_segment(TrackId::Aod(aod), ChannelKind::Capture, Segment {
            start: f64::from(start),
            duration: 0.0,
            kind: SegmentKind::Release,
        });
    }

    /// Animate an AOD's spot colour on its Color channel (duration 0 = instant).
    pub fn animate_aod_color(&mut self, id: AodId, to: Color, transition: Transition) {
        let Some(aod) = self.evaluated.aods.get(id) else { return };
        let from = aod.style.color.unwrap_or_else(|| self.evaluated.theme.trap_style().color);
        let start = self.cursor() + transition.delay;
        self.push_segment(TrackId::Aod(id), ChannelKind::Color, Segment {
            start: f64::from(start),
            duration: f64::from(transition.duration),
            kind: SegmentKind::Color { from, to, easing: transition.easing },
        });
    }

    /// Instantly flip an AOD's spot visibility at the cursor.
    pub fn set_aod_visible_at(&mut self, id: AodId, visible: bool) {
        let start = self.cursor();
        self.push_segment(TrackId::Aod(id), ChannelKind::Visibility, Segment {
            start: f64::from(start), duration: 0.0, kind: SegmentKind::Visibility { visible },
        });
    }

    /// Spawn an atom into existence at the cursor (Animate-mode lifecycle op):
    /// it does not exist before this time. `fade > 0` ramps its opacity 0 → full
    /// over that duration. Returns a stable [`SeqAtomId`] handle — pass it to
    /// [`despawn_atom_at`](Self::despawn_atom_at), and resolve it to the live
    /// [`AtomId`] (only valid while materialized) via
    /// [`atom_ref`](Self::atom_ref) / [`resolve_atom`](Self::resolve_atom).
    pub fn spawn_atom_at(&mut self, template: Atom, fade: Option<f32>) -> SeqAtomId {
        let fade = sane_duration(fade);
        let time = self.cursor();
        let seq_id = self.seq_atom_ids.insert(());
        let r = AtomRef::Seq(seq_id);
        let target_op = template.style.resolve(&self.evaluated.theme).opacity;
        self.set_track_spawn(
            TrackId::Atom(r),
            SpawnSegment { template: SpawnTemplate::Atom { seq_id, atom: template }, time },
        );
        if let Some(d) = fade {
            self.push_segment(TrackId::Atom(r), ChannelKind::Opacity, fade_segment(ChannelKind::Opacity, time, d, 0.0, target_op));
        }
        seq_id
    }

    /// Trap analogue of [`spawn_atom_at`](Self::spawn_atom_at): a **new** trap
    /// enters the scene. To blink an *existing* tweezer on/off (keeping its id),
    /// use [`turn_trap_on_at`](Self::turn_trap_on_at) instead. `fade > 0` ramps
    /// the new trap's intensity in (linear).
    pub fn spawn_trap_at(&mut self, template: Trap, fade: Option<f32>) -> SeqTrapId {
        let fade = sane_duration(fade);
        let time = self.cursor();
        let seq_id = self.seq_trap_ids.insert(());
        let r = TrapRef::Seq(seq_id);
        let target_i = template.intensity;
        self.set_track_spawn(
            TrackId::Trap(r),
            SpawnSegment { template: SpawnTemplate::Trap { seq_id, trap: template }, time },
        );
        if let Some(d) = fade {
            self.push_segment(TrackId::Trap(r), ChannelKind::Intensity, fade_segment(ChannelKind::Intensity, time, d, 0.0, target_i));
        }
        seq_id
    }

    /// Shape analogue of [`spawn_atom_at`](Self::spawn_atom_at).
    pub fn spawn_shape_at(&mut self, template: Shape, fade: Option<f32>) -> SeqShapeId {
        let fade = sane_duration(fade);
        let time = self.cursor();
        let seq_id = self.seq_shape_ids.insert(());
        let r = ShapeRef::Seq(seq_id);
        let target_op = template.style.opacity;
        self.set_track_spawn(
            TrackId::Shape(r),
            SpawnSegment { template: SpawnTemplate::Shape { seq_id, shape: template }, time },
        );
        if let Some(d) = fade {
            self.push_segment(TrackId::Shape(r), ChannelKind::Opacity, fade_segment(ChannelKind::Opacity, time, d, 0.0, target_op));
        }
        seq_id
    }

    /// Make an atom go away at the cursor, whatever its origin. A spawned atom
    /// (a [`SeqAtomId`], or the live [`AtomId`] of one) no longer exists past
    /// this time. A scene-owned atom is hidden instead: it stays in the base
    /// frame, so seeking before this time shows it again. To delete a
    /// scene-owned atom at all times, use [`remove_atom`](Self::remove_atom).
    /// `fade > 0` ramps opacity out first, then it goes.
    ///
    /// ```
    /// use atomdance_scene::{Atom, Scene};
    /// use glam::Vec3;
    ///
    /// let mut scene = Scene::new();
    /// let a = scene.add_atom(Atom::new(Vec3::ZERO));
    /// scene.despawn_atom_at(a, Some(1.0)); // fades out over 0..1, then hides
    /// scene.seek(2.0);
    /// assert!(!scene.atom(a).unwrap().visible);
    /// scene.seek(0.5); // mid-fade: still there
    /// assert!(scene.atom(a).unwrap().visible);
    /// ```
    pub fn despawn_atom_at(&mut self, id: impl Into<AtomRef>, fade: Option<f32>) {
        let r = match id.into() {
            AtomRef::Scene(live) => self.atom_ref(live),
            seq => seq,
        };
        self.end_presence_at(TrackId::Atom(r), ChannelKind::Opacity, fade);
    }

    /// Trap analogue of [`despawn_atom_at`](Self::despawn_atom_at). Fades intensity.
    pub fn despawn_trap_at(&mut self, id: impl Into<TrapRef>, fade: Option<f32>) {
        let r = match id.into() {
            TrapRef::Scene(live) => self.trap_ref(live),
            seq => seq,
        };
        self.end_presence_at(TrackId::Trap(r), ChannelKind::Intensity, fade);
    }

    /// Shape analogue of [`despawn_atom_at`](Self::despawn_atom_at).
    pub fn despawn_shape_at(&mut self, id: impl Into<ShapeRef>, fade: Option<f32>) {
        let r = match id.into() {
            ShapeRef::Scene(live) => self.shape_ref(live),
            seq => seq,
        };
        self.end_presence_at(TrackId::Shape(r), ChannelKind::Opacity, fade);
    }

    // A spawned entity gets a despawn cut; a scene-owned one lives in the base
    // frame, so it is hidden instead.
    fn end_presence_at(&mut self, owner: TrackId, channel: ChannelKind, fade: Option<f32>) {
        let time = self.cursor();
        let end = self.fade_out_before_despawn(owner, channel, time, fade);
        if is_spawned(owner) {
            self.set_track_despawn(owner, end);
        } else {
            self.push_segment(owner, ChannelKind::Visibility, Segment {
                start: f64::from(end), duration: 0.0, kind: SegmentKind::Visibility { visible: false },
            });
        }
    }

    // ponytail: fade from a fixed 1.0 → 0.0. The common case despawns a
    // fully-shown entity; tracking the live opacity to start the ramp exactly
    // would need a per-tick read for a barely-visible difference.
    fn fade_out_before_despawn(
        &mut self,
        owner: TrackId,
        channel: ChannelKind,
        time: f32,
        fade: Option<f32>,
    ) -> f32 {
        let Some(d) = sane_duration(fade) else { return time };
        self.push_segment(owner, channel, fade_segment(channel, time, d, 1.0, 0.0));
        time + d
    }

    fn ensure_playback(&mut self) {
        if self.playhead.is_none() {
            self.base = Some(super::base::BaseState::capture(&self.evaluated));
            self.playhead = Some(Playhead::new(Timeline::new()));
        }
    }

    // Track owning a live entity, resolving spawned (sequence-owned) entities to
    // their stable `Seq` ref so an edit by live id lands on the real track, not
    // the transient per-seek key. `Scene` ownership for base-frame entities.
    fn atom_owner(&self, id: AtomId) -> TrackId {
        TrackId::Atom(self.atom_ref(id))
    }
    fn trap_owner(&self, id: TrapId) -> TrackId {
        TrackId::Trap(self.trap_ref(id))
    }

    // Spawn/despawn live on the track itself, not on a channel, so they bypass
    // push_segment.
    fn set_track_spawn(&mut self, owner: TrackId, spawn: SpawnSegment) {
        self.ensure_playback();
        let pb = self.playhead.as_mut().expect("playback present");
        pb.timeline.track_mut(owner).spawn = Some(spawn);
        pb.timeline.recompute_duration();
    }

    fn set_track_despawn(&mut self, owner: TrackId, time: f32) {
        self.ensure_playback();
        let pb = self.playhead.as_mut().expect("playhead present");
        pb.timeline.track_mut(owner).despawn = Some(time);
        pb.timeline.recompute_duration();
    }

    /// Append a tween segment to the session timeline, creating it (and
    /// capturing the base [`Frame`](crate::Frame)) on first use. Extending the
    /// schedule past the cursor makes the scene animate again on its own — no
    /// transport to nudge, since that lives on the driver.
    ///
    /// A channel is single-valued in time, so starting a tween **replaces**
    /// whatever was in flight on that channel: any segment starting at or after
    /// the new one is dropped, and a segment straddling its start is truncated.
    /// This keeps the channel disjoint and ordered (the invariant `active_at`
    /// relies on) even when `animate_*` is called mid-playback.
    pub(crate) fn push_segment(&mut self, owner: TrackId, channel: ChannelKind, seg: Segment) {
        self.ensure_playback();
        let pb = self.playhead.as_mut().expect("playhead present");
        let segs = pb.timeline.track_mut(owner).channels.entry(channel).or_default();
        segs.retain(|s| s.start < seg.start - 1e-6);
        if let Some(prev) = segs.last_mut()
            && prev.end() > seg.start {
                prev.duration = (seg.start - prev.start).max(0.0);
            }
        segs.push(seg);
        pb.timeline.recompute_duration();
    }
}

#[cfg(test)]
mod tests {
    use crate::{Atom, Scene, Trap, TrapKind};
    use glam::Vec3;

    #[test]
    fn edit_at_cursor_keeps_a_trailing_dwell() {
        use crate::Sequence;
        let mut scene = Scene::new();
        let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let mut seq = Sequence::new(1.0);
        seq.wait_all(0.5);
        seq.wait(t, 0.25);
        scene.append(&seq).unwrap();
        assert!((scene.timeline_duration() - 0.75).abs() < 1e-6);
        scene.set_trap_visible_at(t, false);
        assert!((scene.timeline_duration() - 0.75).abs() < 1e-6, "got {}", scene.timeline_duration());
    }

    #[test]
    fn move_reports_stale_id() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        assert!(scene.move_atom_in(a, Vec3::new(5.0, 0.0, 0.0), 1.0), "live atom moves");
        scene.remove_atom(a);
        assert!(!scene.move_atom_in(a, Vec3::new(5.0, 0.0, 0.0), 1.0), "stale id is a no-op and reports false");
    }

    #[test]
    fn tweezer_turn_on_teleports_and_enables_then_off_disables() {
        let mut scene = Scene::new();
        let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        // Turn on at the cursor, teleporting to (5, 2); later turn it off.
        scene.turn_trap_on_at(t, Vec3::new(5.0, 2.0, 0.0), 0.0);
        scene.seek(0.0);
        let trap = scene.trap(t).unwrap();
        assert!(trap.visible, "turned-on tweezer is drawn");
        assert!((trap.position.x - 5.0).abs() < 1e-4 && (trap.position.y - 2.0).abs() < 1e-4, "teleported to target, got {:?}", trap.position);

        scene.seek(1.0);
        scene.turn_trap_off_at(t, 0.0);
        scene.seek(1.0);
        assert!(!scene.trap(t).unwrap().visible, "turned-off tweezer is hidden");
    }
}
