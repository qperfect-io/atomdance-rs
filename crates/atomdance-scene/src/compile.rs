// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use std::collections::{HashMap, HashSet};
use std::fmt;

use glam::{Vec2, Vec3};

use crate::animation::Easing;
use crate::camera::CameraMode;
use crate::sequence::{BindTarget, CaptureTarget, CompiledMotion, Instruction, Profile, Sequence};
use crate::timeline::*;
use crate::trajectory::EventCategory;
use crate::{
    AnyRef, AtomId, AtomRef, Color, Scene, SeqAtomId, SeqShapeId, SeqTrapId, ShapeId, ShapeRef,
    TrapId, TrapRef,
};

/// Compile a move's profile (`spec`, or the sequence `default`) into a
/// [`CompiledMotion`] for the given `distance`. The profile is self-contained —
/// it carries its own budget and optional pinned duration — so this is just a
/// dispatch to [`Profile::trajectory`].
fn move_profile(spec: &Option<Profile>, default: &Profile, distance: f32) -> Result<CompiledMotion, CompileError> {
    spec.as_ref().unwrap_or(default).trajectory(distance)
}

// Channel sinks: a compiled `Timeline` groups segments by track + channel.
// The compiler walks instructions forward in time, so each push stays disjoint
// within its channel by construction (no overlap check needed here).

fn push_seg(tl: &mut Timeline, owner: TrackId, channel: ChannelKind, seg: Segment) {
    tl.track_mut(owner).push(channel, seg);
}

// Relative move (displace by `delta`).
fn push_move(tl: &mut Timeline, owner: TrackId, start: f64, dur: f64, delta: Vec3, profile: MotionProfile) {
    push_seg(tl, owner, ChannelKind::Motion, Segment {
        start,
        duration: dur,
        kind: SegmentKind::Move { delta, profile },
    });
}

fn push_teleport(tl: &mut Timeline, owner: TrackId, start: f64, to: Vec3) {
    push_seg(tl, owner, ChannelKind::Motion, Segment {
        start,
        duration: 0.0,
        kind: SegmentKind::Teleport { to },
    });
}

// `start`/`dur` come from the f64 lane cursor, so the segment bounds stay exact;
// the absolute `f32` sample times are only for evaluation.
fn push_sampled(tl: &mut Timeline, owner: TrackId, start: f64, dur: f64, times: Vec<f32>, positions: Vec<Vec3>) {
    push_seg(tl, owner, ChannelKind::Motion, Segment {
        start,
        duration: dur,
        kind: SegmentKind::Sampled { times, positions },
    });
}

/// Sample a straight-polyline path move into `(normalised-time fractions,
/// positions, duration)` for a [`SegmentKind::Sampled`] motion segment.
///
/// `points` is the full polyline (the entity's start position prepended, then
/// the waypoints). One speed profile spans the whole arc length, so the entity
/// rests only at the endpoints. Samples combine a uniform time grid with the
/// exact waypoint-crossing times (found by bisecting the monotone profile) so
/// corners stay crisp under the linear interpolation `Sampled` applies.
fn sample_path_move(
    points: &[Vec3],
    profile: &Option<Profile>,
    default_profile: &Profile,
) -> Result<(Vec<f32>, Vec<Vec3>, f32), CompileError> {
    let start_pos = points.first().copied().unwrap_or(Vec3::ZERO);

    // Cumulative arc length at each vertex.
    let mut cum = vec![0.0f32];
    let mut total = 0.0f32;
    for w in points.windows(2) {
        total += (w[1] - w[0]).length();
        cum.push(total);
    }

    // No motion: a single resting sample.
    if total < 1e-9 {
        return Ok((vec![0.0], vec![start_pos], 0.0));
    }

    // One speed profile spans the whole arc length.
    let cm = move_profile(profile, default_profile, total)?;
    let mp = cm.profile;
    let dur = cm.duration;

    // 3D position at arc distance `s` along the polyline.
    let pos_at = |s: f32| -> Vec3 {
        let s = s.clamp(0.0, total);
        let mut k = 0usize;
        while k + 1 < cum.len() && cum[k + 1] < s {
            k += 1;
        }
        if k + 1 >= points.len() {
            return points[points.len() - 1];
        }
        let seg_len = cum[k + 1] - cum[k];
        let f = if seg_len > 1e-9 { (s - cum[k]) / seg_len } else { 0.0 };
        points[k] + (points[k + 1] - points[k]) * f
    };

    // Uniform time grid, ~16 samples per segment, bounded.
    let num_segments = points.len().saturating_sub(1).max(1);
    let grid = (16 * num_segments).clamp(32, 256);
    let mut fracs: Vec<f32> = (0..=grid).map(|i| i as f32 / grid as f32).collect();

    // Exact interior-waypoint crossing times: bisect `f` on
    // `mp.eval_frac(f, total) == cum[k]` (the profile is monotone in `f`).
    for &target in cum.iter().take(cum.len().saturating_sub(1)).skip(1) {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if mp.eval_frac(mid, total) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        fracs.push(0.5 * (lo + hi));
    }
    fracs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    fracs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

    let positions: Vec<Vec3> = fracs.iter().map(|&f| pos_at(mp.eval_frac(f, total))).collect();
    Ok((fracs, positions, dur))
}

/// Error during sequence compilation.
#[derive(Debug)]
pub enum CompileError {
    /// The sequence references an atom that is not in the scene.
    UnknownAtom(AtomId),
    /// The sequence references a trap that is not in the scene.
    UnknownTrap(TrapId),
    /// The sequence references a shape that is not in the scene.
    UnknownShape(ShapeId),
    /// A seq-spawned atom was referenced before its `SpawnAtom` instruction.
    SeqAtomNotYetSpawned(SeqAtomId),
    /// A seq-spawned trap was referenced before its `SpawnTrap` instruction.
    SeqTrapNotYetSpawned(SeqTrapId),
    /// A seq-spawned shape was referenced before its `SpawnShape` instruction.
    SeqShapeNotYetSpawned(SeqShapeId),
    /// A seq-spawned entity was referenced after it was despawned.
    SeqAtomAlreadyDespawned(SeqAtomId),
    /// A seq-spawned trap was referenced after it was despawned.
    SeqTrapAlreadyDespawned(SeqTrapId),
    /// A seq-spawned shape was referenced after it was despawned.
    SeqShapeAlreadyDespawned(SeqShapeId),
    /// Tweezer is not holding any atom (on Drop).
    TweezerEmpty(TrapRef),
    /// Tweezer already holding an atom (on Pickup).
    TweezerOccupied(TrapRef),
    /// A compiler-internal invariant was violated — e.g. `ensure_atom` /
    /// `ensure_trap` returned `Ok` but the property map was missing the key
    /// immediately afterwards. Should never happen with well-formed input;
    /// report a bug with the sequence that triggered it.
    Internal(&'static str),
    /// An AOD op sequence violates the on/off / tone-count state machine
    /// (see [`AodScheduleError`](crate::AodScheduleError)).
    Aod(crate::AodScheduleError),
    /// A move was pinned to a duration its motion budget cannot achieve — the
    /// implied peak velocity (`k·distance/duration`) exceeds the profile's
    /// `max_allowed_velocity`. A nonzero move pinned to zero time also fails
    /// here (use a teleport for an instant jump).
    InfeasiblePinnedDuration {
        /// Length of the move.
        distance: f32,
        /// The pinned duration.
        pinned: f32,
        /// The profile's velocity limit.
        max_allowed_velocity: f32,
    },
    /// A [`move_atom_to`](crate::Sequence::move_atom_to) targets an atom whose
    /// position the compiler cannot know: it rides an AOD tone, or a smart
    /// pickup earlier in the sequence may have carried it. Use a relative move.
    UnknownPosition(AtomRef),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::UnknownAtom(id) => write!(f, "unknown atom {id:?}"),
            CompileError::UnknownTrap(id) => write!(f, "unknown trap {id:?}"),
            CompileError::UnknownShape(id) => write!(f, "unknown shape {id:?}"),
            CompileError::SeqAtomNotYetSpawned(id) => {
                write!(f, "seq atom {id:?} referenced before its SpawnAtom")
            }
            CompileError::SeqTrapNotYetSpawned(id) => {
                write!(f, "seq trap {id:?} referenced before its SpawnTrap")
            }
            CompileError::SeqShapeNotYetSpawned(id) => {
                write!(f, "seq shape {id:?} referenced before its SpawnShape")
            }
            CompileError::SeqAtomAlreadyDespawned(id) => {
                write!(f, "seq atom {id:?} referenced after DespawnAtom")
            }
            CompileError::SeqTrapAlreadyDespawned(id) => {
                write!(f, "seq trap {id:?} referenced after DespawnTrap")
            }
            CompileError::SeqShapeAlreadyDespawned(id) => {
                write!(f, "seq shape {id:?} referenced after DespawnShape")
            }
            CompileError::TweezerEmpty(id) => write!(f, "tweezer {id:?} is not holding an atom"),
            CompileError::TweezerOccupied(id) => {
                write!(f, "tweezer {id:?} already holds an atom")
            }
            CompileError::Internal(msg) => write!(f, "internal compile error: {msg}"),
            CompileError::Aod(e) => write!(f, "invalid AOD op sequence: {e:?}"),
            CompileError::InfeasiblePinnedDuration { distance, pinned, max_allowed_velocity } => write!(
                f,
                "move of distance {distance} pinned to {pinned} is infeasible: requires peak velocity above the budget's max of {max_allowed_velocity}",
            ),
            CompileError::UnknownPosition(r) => write!(
                f,
                "move_atom_to: position of atom {r:?} is decided at playback (AOD tone or smart pickup); use a relative move",
            ),
        }
    }
}

/// Running per-entity state built while walking the instruction stream.
struct CompileState {
    /// Snapshot of the scene's theme at compile time; used to resolve `None`
    /// fields on atom spawn templates into concrete values for tween `from`
    /// baselines.
    theme: crate::Theme,
    /// Baseline time for entities that haven't been touched yet in the
    /// current step. Updated by `Barrier` to the global max cursor. Fresh
    /// seq-spawned entities and unseen scene entities start from here.
    step_start: f64,
    // Per-entity time cursors
    atom_cursor: HashMap<AtomRef, f64>,
    trap_cursor: HashMap<TrapRef, f64>,
    shape_cursor: HashMap<ShapeRef, f64>,
    aod_cursor: HashMap<crate::AodId, f64>,
    gate_cursor: HashMap<crate::GateId, f64>,

    // Running property state (used to resolve `from` for tweens)
    atom_pos: HashMap<AtomRef, Vec3>,
    trap_pos: HashMap<TrapRef, Vec3>,
    atom_colors: HashMap<AtomRef, Color>,
    atom_opacities: HashMap<AtomRef, f32>,
    trap_intensities: HashMap<TrapRef, f32>,
    shape_opacities: HashMap<ShapeRef, f32>,
    shape_colors: HashMap<ShapeRef, Color>,
    /// Atoms whose `atom_pos` no longer matches playback because a carry the
    /// compiler does not model (AOD tone, smart pickup) may have moved them.
    // shortcut: sticky for the rest of the sequence; model AOD/capture carry
    // here if `move_atom_to` after those becomes a common need.
    atom_pos_unknown: HashSet<AtomRef>,

    // Track which seq entities have been spawned and which are already despawned.
    spawned_atoms: HashSet<SeqAtomId>,
    spawned_traps: HashSet<SeqTrapId>,
    spawned_shapes: HashSet<SeqShapeId>,
    despawned_atoms: HashSet<SeqAtomId>,
    despawned_traps: HashSet<SeqTrapId>,
    despawned_shapes: HashSet<SeqShapeId>,
}

/// The colour a shape animates from: its fill, else its stroke.
fn shape_color(shape: &crate::Shape) -> Color {
    shape.style.fill.or(shape.style.stroke.map(|s| s.color)).unwrap_or(Color::WHITE)
}

impl CompileState {
    fn from_scene(scene: &Scene) -> Self {
        let mut s = Self {
            theme: scene.theme().clone(),
            step_start: 0.0,
            atom_cursor: HashMap::new(),
            trap_cursor: HashMap::new(),
            shape_cursor: HashMap::new(),
            aod_cursor: HashMap::new(),
            gate_cursor: HashMap::new(),
            atom_pos: HashMap::new(),
            trap_pos: HashMap::new(),
            atom_colors: HashMap::new(),
            atom_opacities: HashMap::new(),
            trap_intensities: HashMap::new(),
            shape_opacities: HashMap::new(),
            shape_colors: HashMap::new(),
            atom_pos_unknown: HashSet::new(),
            spawned_atoms: HashSet::new(),
            spawned_traps: HashSet::new(),
            spawned_shapes: HashSet::new(),
            despawned_atoms: HashSet::new(),
            despawned_traps: HashSet::new(),
            despawned_shapes: HashSet::new(),
        };
        for (id, a) in scene.atoms() {
            let r = AtomRef::Scene(id);
            let resolved = scene.resolve_atom_style(a);
            s.atom_pos.insert(r, a.position);
            s.atom_colors.insert(r, resolved.color);
            s.atom_opacities.insert(r, resolved.opacity);
        }
        for (id, t) in scene.traps() {
            let r = TrapRef::Scene(id);
            s.trap_pos.insert(r, t.position);
            s.trap_intensities.insert(r, t.intensity);
        }
        for (id, sh) in scene.shapes() {
            let r = ShapeRef::Scene(id);
            s.shape_opacities.insert(r, sh.style.opacity);
            s.shape_colors.insert(r, shape_color(sh));
        }
        s
    }

    /// Current cursor of any entity — `step_start` if it has not been touched
    /// yet in this step.
    fn cursor_of(&self, r: AnyRef) -> f64 {
        match r {
            AnyRef::Atom(a) => self.atom_cursor.get(&a).copied(),
            AnyRef::Trap(t) => self.trap_cursor.get(&t).copied(),
            AnyRef::Shape(sh) => self.shape_cursor.get(&sh).copied(),
        }
        .unwrap_or(self.step_start)
    }

    fn set_cursor(&mut self, r: AnyRef, t: f64) {
        match r {
            AnyRef::Atom(a) => self.atom_cursor.insert(a, t),
            AnyRef::Trap(tr) => self.trap_cursor.insert(tr, t),
            AnyRef::Shape(sh) => self.shape_cursor.insert(sh, t),
        };
    }

    /// Check that an atom ref is usable (scene-owned OR spawned-and-not-despawned).
    fn ensure_atom(&self, r: AtomRef) -> Result<(), CompileError> {
        match r {
            AtomRef::Scene(id) => {
                if self.atom_pos.contains_key(&r) { Ok(()) } else { Err(CompileError::UnknownAtom(id)) }
            }
            AtomRef::Seq(id) => {
                if self.despawned_atoms.contains(&id) {
                    Err(CompileError::SeqAtomAlreadyDespawned(id))
                } else if !self.spawned_atoms.contains(&id) {
                    Err(CompileError::SeqAtomNotYetSpawned(id))
                } else {
                    Ok(())
                }
            }
        }
    }

    fn ensure_trap(&self, r: TrapRef) -> Result<(), CompileError> {
        match r {
            TrapRef::Scene(id) => {
                if self.trap_pos.contains_key(&r) { Ok(()) } else { Err(CompileError::UnknownTrap(id)) }
            }
            TrapRef::Seq(id) => {
                if self.despawned_traps.contains(&id) {
                    Err(CompileError::SeqTrapAlreadyDespawned(id))
                } else if !self.spawned_traps.contains(&id) {
                    Err(CompileError::SeqTrapNotYetSpawned(id))
                } else {
                    Ok(())
                }
            }
        }
    }

    fn ensure_shape(&self, r: ShapeRef) -> Result<(), CompileError> {
        match r {
            ShapeRef::Scene(id) => {
                if self.shape_opacities.contains_key(&r) { Ok(()) } else { Err(CompileError::UnknownShape(id)) }
            }
            ShapeRef::Seq(id) => {
                if self.despawned_shapes.contains(&id) {
                    Err(CompileError::SeqShapeAlreadyDespawned(id))
                } else if !self.spawned_shapes.contains(&id) {
                    Err(CompileError::SeqShapeNotYetSpawned(id))
                } else {
                    Ok(())
                }
            }
        }
    }

    /// Lower an absolute `Move*To` to its relative `Move*`, with the delta taken
    /// from the entity's tracked position; `None` for any other instruction.
    fn lower_move_to(&self, instr: &Instruction) -> Result<Option<Instruction>, CompileError> {
        Ok(Some(match instr {
            Instruction::MoveTweezerTo { tweezer, to, profile } => {
                self.ensure_trap(*tweezer)?;
                let from = *self.trap_pos.get(tweezer)
                    .ok_or(CompileError::Internal("move_tweezer_to: trap_pos missing after ensure_trap"))?;
                Instruction::MoveTweezer { tweezer: *tweezer, delta: *to - from, profile: profile.clone() }
            }
            Instruction::MoveTrapTo { id, to, profile } => {
                self.ensure_trap(*id)?;
                let from = *self.trap_pos.get(id)
                    .ok_or(CompileError::Internal("move_trap_to: trap_pos missing after ensure_trap"))?;
                Instruction::MoveTrap { id: *id, delta: *to - from, profile: profile.clone() }
            }
            Instruction::MoveAtomTo { id, to, profile } => {
                self.ensure_atom(*id)?;
                if self.atom_pos_unknown.contains(id) {
                    return Err(CompileError::UnknownPosition(*id));
                }
                let from = *self.atom_pos.get(id)
                    .ok_or(CompileError::Internal("move_atom_to: atom_pos missing after ensure_atom"))?;
                Instruction::MoveAtom { id: *id, delta: *to - from, profile: profile.clone() }
            }
            _ => return Ok(None),
        }))
    }
}

impl Sequence {
    /// Compile this sequence against the current scene state.
    ///
    /// Each entity has its own time cursor. `MoveTweezer` on a tweezer that
    /// is holding an atom produces paired timeline entries (trap + atom) with
    /// identical timing. `Pickup` / `Drop` update the association.
    pub fn compile(&self, scene: &Scene) -> Result<Timeline, CompileError> {
        let mut timeline = Timeline::new();
        let mut s = CompileState::from_scene(scene);

        // Camera state — independent cursors so center/zoom/rotation animate in parallel.
        let mut cam_center_cursor: f64 = 0.0;
        let mut cam_zoom_cursor: f64 = 0.0;
        let mut cam_rotation_cursor: f64 = 0.0;
        let (mut cam_center, mut cam_zoom, mut cam_rotation) = match scene.camera().mode {
            CameraMode::Orthographic { center, zoom, rotation } => (center, zoom, rotation),
            _ => (Vec2::ZERO, 10.0, 0.0),
        };

        // Tweezer -> held atom association.
        let mut held: HashMap<TrapRef, AtomRef> = HashMap::new();
        // AOD -> atoms bound to its tones, so sweeps advance their cursors (the
        // AOD analogue of `held`); else a later Unbind lands its Drop back at
        // pickup time and the carry collapses to nothing.
        let mut held_aod: HashMap<crate::AodId, Vec<AtomRef>> = HashMap::new();

        let mut step_infos = Vec::new();
        let mut step_idx = 0usize;
        let mut step_start = 0.0f64;

        for instr in &self.instructions {
            let lowered = s.lower_move_to(instr)?;
            let instr = lowered.as_ref().unwrap_or(instr);
            match instr {
                Instruction::Barrier => {
                    let cam_max = cam_center_cursor.max(cam_zoom_cursor).max(cam_rotation_cursor);
                    let gm = global_end(&s.atom_cursor, &s.trap_cursor, &s.shape_cursor, &s.aod_cursor, &s.gate_cursor, cam_max);
                    step_infos.push(StepInfo {
                        index: step_idx,
                        start_time: step_start as f32,
                        duration: (gm - step_start) as f32,
                    });
                    step_idx += 1;
                    step_start = gm;
                    s.step_start = gm;
                    for v in s.atom_cursor.values_mut() { *v = gm; }
                    for v in s.trap_cursor.values_mut() { *v = gm; }
                    for v in s.shape_cursor.values_mut() { *v = gm; }
                    for v in s.aod_cursor.values_mut() { *v = gm; }
                    for v in s.gate_cursor.values_mut() { *v = gm; }
                    cam_center_cursor = gm;
                    cam_zoom_cursor = gm;
                    cam_rotation_cursor = gm;
                }

                // Selective barrier: no step boundary and no `step_start` change —
                // entities outside both sets must stay unaffected.
                Instruction::PartialBarrier { waiters, signalers } => {
                    let frontier = waiters
                        .iter()
                        .chain(signalers)
                        .map(|r| s.cursor_of(*r))
                        .fold(f64::NEG_INFINITY, f64::max);
                    if frontier.is_finite() {
                        for r in waiters {
                            s.set_cursor(*r, frontier);
                        }
                    }
                }

                // NOTE: cursor first-touch defaults to `s.step_start`, not 0.0 —
                // an entity first moved after a barrier must start at the current
                // step time, not retroactively at the timeline origin.
                // Explicit bind: names the atom, no scan. One binding per atom is
                // enforced at playback (last-wins + a recorded conflict), so the
                // compiler does not reject a re-bind here.
                Instruction::Bind { atom, target } => {
                    s.ensure_atom(*atom)?;
                    match target {
                        BindTarget::Trap(tweezer) => {
                            s.ensure_trap(*tweezer)?;
                            // Sync atom and tweezer cursors so they start together.
                            // No snap: the atom keeps its offset and inherits the
                            // tweezer's displacements at playback.
                            let tc = s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start);
                            let ac = s.atom_cursor.get(atom).copied().unwrap_or(s.step_start);
                            let sync = tc.max(ac);
                            s.trap_cursor.insert(*tweezer, sync);
                            s.atom_cursor.insert(*atom, sync);
                            // Track the association for tweezer-move cursor-sync.
                            held.insert(*tweezer, *atom);
                            if let TrapRef::Scene(tid) = *tweezer {
                                push_seg(&mut timeline, TrackId::Atom(*atom), ChannelKind::Binding, Segment {
                                    start: sync,
                                    duration: 0.0,
                                    kind: SegmentKind::Pickup { carrier: Carrier::Trap(tid) },
                                });
                            }
                        }
                        BindTarget::AodTone { aod, xi, yi } => {
                            let ac = s.aod_cursor.get(aod).copied().unwrap_or(s.step_start);
                            let at = s.atom_cursor.get(atom).copied().unwrap_or(s.step_start);
                            let sync = ac.max(at);
                            s.aod_cursor.insert(*aod, sync);
                            s.atom_cursor.insert(*atom, sync);
                            held_aod.entry(*aod).or_default().push(*atom);
                            s.atom_pos_unknown.insert(*atom);
                            push_seg(&mut timeline, TrackId::Atom(*atom), ChannelKind::Binding, Segment {
                                start: sync,
                                duration: 0.0,
                                kind: SegmentKind::Pickup { carrier: Carrier::AodTone { aod: *aod, xi: *xi, yi: *yi } },
                            });
                        }
                    }
                }

                Instruction::Unbind { atom } => {
                    s.ensure_atom(*atom)?;
                    let t = s.atom_cursor.get(atom).copied().unwrap_or(s.step_start);
                    held.retain(|_, a| a != atom); // forget the cursor-sync association
                    for atoms in held_aod.values_mut() { atoms.retain(|a| a != atom); }
                    push_seg(&mut timeline, TrackId::Atom(*atom), ChannelKind::Binding, Segment {
                        start: t,
                        duration: 0.0,
                        kind: SegmentKind::Drop,
                    });
                }

                // Smart capture: the carrier grabs whoever is within `tol` at
                // playback (resolved against live positions), so the compiler can
                // not know — and does not track — which atom is held.
                Instruction::CapturePickup { carrier, tol } => {
                    s.atom_pos_unknown.extend(s.atom_pos.keys().copied());
                    let (track, start) = match carrier {
                        CaptureTarget::Trap(tweezer) => {
                            s.ensure_trap(*tweezer)?;
                            (TrackId::Trap(*tweezer), s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start))
                        }
                        CaptureTarget::Aod(aod) => {
                            (TrackId::Aod(*aod), s.aod_cursor.get(aod).copied().unwrap_or(s.step_start))
                        }
                    };
                    push_seg(&mut timeline, track, ChannelKind::Capture, Segment {
                        start,
                        duration: 0.0,
                        kind: SegmentKind::PickupHere { tol: *tol },
                    });
                }

                Instruction::CaptureRelease { carrier } => {
                    let (track, start) = match carrier {
                        CaptureTarget::Trap(tweezer) => {
                            s.ensure_trap(*tweezer)?;
                            (TrackId::Trap(*tweezer), s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start))
                        }
                        CaptureTarget::Aod(aod) => {
                            (TrackId::Aod(*aod), s.aod_cursor.get(aod).copied().unwrap_or(s.step_start))
                        }
                    };
                    push_seg(&mut timeline, track, ChannelKind::Capture, Segment {
                        start,
                        duration: 0.0,
                        kind: SegmentKind::Release,
                    });
                }

                Instruction::Marker { label, target, category } => {
                    // A marker is instantaneous and mutates nothing, so it does
                    // not advance any cursor. It lands at its target entity's
                    // cursor when one is given, otherwise at the global frontier
                    // (after everything programmed so far).
                    let cam_max =
                        cam_center_cursor.max(cam_zoom_cursor).max(cam_rotation_cursor);
                    let time = match target {
                        Some(AnyRef::Atom(r)) => {
                            s.atom_cursor.get(r).copied().unwrap_or(s.step_start)
                        }
                        Some(AnyRef::Trap(r)) => {
                            s.trap_cursor.get(r).copied().unwrap_or(s.step_start)
                        }
                        Some(AnyRef::Shape(r)) => {
                            s.shape_cursor.get(r).copied().unwrap_or(s.step_start)
                        }
                        None => global_end(
                            &s.atom_cursor,
                            &s.trap_cursor,
                            &s.shape_cursor,
                            &s.aod_cursor,
                            &s.gate_cursor,
                            cam_max,
                        ),
                    };
                    timeline.push_event(EventSegment {
                        time: time as f32,
                        label: label.clone(),
                        target: *target,
                        category: category.unwrap_or(EventCategory::Marker),
                    });
                }

                Instruction::AodTurnOn { aod, x_tones, y_tones, duration } => {
                    let start = s.aod_cursor.get(aod).copied().unwrap_or(s.step_start);
                    push_seg(&mut timeline, TrackId::Aod(*aod), ChannelKind::Aod, Segment {
                        start,
                        duration: f64::from(duration.max(0.0)),
                        kind: SegmentKind::AodTurnOn { x_tones: x_tones.clone(), y_tones: y_tones.clone() },
                    });
                    s.aod_cursor.insert(*aod, start + f64::from(duration.max(0.0)));
                }
                Instruction::AodSweepX { aod, duration, profile, .. }
                | Instruction::AodSweepY { aod, duration, profile, .. }
                | Instruction::AodSweep { aod, duration, profile, .. } => {
                    let start = s.aod_cursor.get(aod).copied().unwrap_or(s.step_start);
                    let shape = profile.to_unit_motion_profile();
                    let kind = match instr {
                        Instruction::AodSweepX { deltas, .. } => SegmentKind::AodSweepX { deltas: deltas.clone(), profile: shape },
                        Instruction::AodSweepY { deltas, .. } => SegmentKind::AodSweepY { deltas: deltas.clone(), profile: shape },
                        Instruction::AodSweep { dx, dy, .. } => SegmentKind::AodSweep { dx: dx.clone(), dy: dy.clone(), profile: shape },
                        _ => unreachable!(),
                    };
                    push_seg(&mut timeline, TrackId::Aod(*aod), ChannelKind::Aod, Segment { start, duration: f64::from(*duration), kind });
                    s.aod_cursor.insert(*aod, start + f64::from(*duration));
                    for at in held_aod.get(aod).into_iter().flatten() {
                        s.atom_cursor.insert(*at, start + f64::from(*duration));
                    }
                }
                Instruction::AodTurnOff { aod, duration } => {
                    let start = s.aod_cursor.get(aod).copied().unwrap_or(s.step_start);
                    push_seg(&mut timeline, TrackId::Aod(*aod), ChannelKind::Aod, Segment {
                        start,
                        duration: f64::from(duration.max(0.0)),
                        kind: SegmentKind::AodTurnOff,
                    });
                    s.aod_cursor.insert(*aod, start + f64::from(duration.max(0.0)));
                }

                Instruction::PlaceAtom { id, at } => {
                    s.ensure_atom(*id)?;
                    s.atom_pos.insert(*id, *at);
                    let start = s.atom_cursor.get(id).copied().unwrap_or(s.step_start);
                    push_teleport(&mut timeline, TrackId::Atom(*id), start, *at);
                }

                Instruction::TeleportTweezer { tweezer, at } => {
                    s.ensure_trap(*tweezer)?;
                    let start = s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start);
                    let tw_from = s.trap_pos.get(tweezer).copied().unwrap_or(*at);
                    s.trap_pos.insert(*tweezer, *at);
                    push_teleport(&mut timeline, TrackId::Trap(*tweezer), start, *at);
                    // A held atom inherits the jump (offset preserved) at playback,
                    // derived from its Binding lane — track its pos for chaining.
                    if let Some(&atom_id) = held.get(tweezer) {
                        let d = *at - tw_from;
                        if let Some(p) = s.atom_pos.get_mut(&atom_id) {
                            *p += d;
                        }
                        s.atom_cursor.insert(atom_id, start);
                    }
                }

                Instruction::TweezerOn { tweezer, to, duration } => {
                    s.ensure_trap(*tweezer)?;
                    let start = s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start);
                    let dur = f64::from(duration.max(0.0));
                    // Position: a teleport (composes with later relative moves).
                    push_teleport(&mut timeline, TrackId::Trap(*tweezer), start, *to);
                    let tw_from = s.trap_pos.insert(*tweezer, *to).unwrap_or(*to);
                    // A held atom rides the jump at playback, as for `TeleportTweezer`.
                    if let Some(&atom_id) = held.get(tweezer) {
                        if let Some(p) = s.atom_pos.get_mut(&atom_id) {
                            *p += *to - tw_from;
                        }
                        let ac = s.atom_cursor.get(&atom_id).copied().unwrap_or(s.step_start);
                        s.atom_cursor.insert(atom_id, ac.max(start));
                    }
                    // Power on (optional fade over `duration`).
                    push_seg(&mut timeline, TrackId::Trap(*tweezer), ChannelKind::Power, Segment {
                        start,
                        duration: dur,
                        kind: SegmentKind::TurnOn { to: *to },
                    });
                    s.trap_cursor.insert(*tweezer, start + dur);
                }

                Instruction::TweezerOff { tweezer, duration } => {
                    s.ensure_trap(*tweezer)?;
                    let start = s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start);
                    let dur = f64::from(duration.max(0.0));
                    push_seg(&mut timeline, TrackId::Trap(*tweezer), ChannelKind::Power, Segment {
                        start,
                        duration: dur,
                        kind: SegmentKind::TurnOff,
                    });
                    s.trap_cursor.insert(*tweezer, start + dur);
                }

                Instruction::GateFire { gate, groups, zone, duration } => {
                    let start = s.gate_cursor.get(gate).copied().unwrap_or(s.step_start);
                    let dur = f64::from(duration.max(0.0));
                    push_seg(&mut timeline, TrackId::Gate(*gate), ChannelKind::Gate, Segment {
                        start,
                        duration: dur,
                        kind: SegmentKind::GateFire { groups: groups.clone(), zone: *zone },
                    });
                    s.gate_cursor.insert(*gate, start + dur);
                }

                Instruction::Lose { atom, fade } => {
                    s.ensure_atom(*atom)?;
                    let t = s.atom_cursor.get(atom).copied().unwrap_or(s.step_start);
                    // A lost atom stays where it was lost: end any carry.
                    held.retain(|_, a| a != atom);
                    for atoms in held_aod.values_mut() { atoms.retain(|a| a != atom); }
                    push_seg(&mut timeline, TrackId::Atom(*atom), ChannelKind::Binding, Segment {
                        start: t, duration: 0.0, kind: SegmentKind::Drop,
                    });
                    let fade = sane_duration(Some(*fade)).map_or(0.0, f64::from);
                    if fade > 0.0 {
                        let from_op = *s.atom_opacities.get(atom).unwrap_or(&1.0);
                        push_seg(&mut timeline, TrackId::Atom(*atom), ChannelKind::Opacity, Segment {
                            start: t, duration: fade,
                            kind: SegmentKind::Opacity { from: from_op, to: 0.0, easing: Easing::Linear },
                        });
                    }
                    push_visibility(&mut timeline, TrackId::Atom(*atom), t + fade, false);
                    push_seg(&mut timeline, TrackId::Atom(*atom), ChannelKind::Outcome, Segment {
                        start: t, duration: fade, kind: SegmentKind::Loss,
                    });
                    timeline.push_event(EventSegment {
                        time: t as f32,
                        label: "loss".into(),
                        target: Some(AnyRef::Atom(*atom)),
                        category: EventCategory::Measurement,
                    });
                    s.atom_cursor.insert(*atom, t + fade);
                }

                Instruction::Herald { atoms, success, duration } => {
                    for a in atoms {
                        s.ensure_atom(*a)?;
                    }
                    let start = atoms
                        .iter()
                        .map(|a| s.atom_cursor.get(a).copied().unwrap_or(s.step_start))
                        .fold(s.step_start, f64::max);
                    let duration = f64::from(*duration);
                    let label = if *success { "herald: success" } else { "herald: failure" };
                    for a in atoms {
                        push_seg(&mut timeline, TrackId::Atom(*a), ChannelKind::Outcome, Segment {
                            start, duration, kind: SegmentKind::Herald { success: *success },
                        });
                        timeline.push_event(EventSegment {
                            time: start as f32,
                            label: label.into(),
                            target: Some(AnyRef::Atom(*a)),
                            category: EventCategory::Measurement,
                        });
                        s.atom_cursor.insert(*a, start + duration);
                    }
                }

                Instruction::MoveTweezer { tweezer, delta, profile }
                | Instruction::MoveTrap { id: tweezer, delta, profile } => {
                    s.ensure_trap(*tweezer)?;
                    let from = *s.trap_pos.get(tweezer)
                        .ok_or(CompileError::Internal("move_tweezer: trap_pos missing after ensure_trap"))?;
                    let dist = delta.length();
                    let cm = move_profile(profile, &self.default_profile, dist)?;
                    let (dur, mp) = (f64::from(cm.duration), cm.profile);

                    let mut start = s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start);
                    if let Some(&atom_id) = held.get(tweezer) {
                        let ac = s.atom_cursor.get(&atom_id).copied().unwrap_or(s.step_start);
                        start = start.max(ac);
                    }

                    push_move(&mut timeline, TrackId::Trap(*tweezer), start, dur, *delta, mp);
                    s.trap_cursor.insert(*tweezer, start + dur);
                    s.trap_pos.insert(*tweezer, from + *delta);

                    // A held atom inherits this displacement at *playback* (derived
                    // from its Binding lane — no baked move). Track its cursor/pos
                    // so later own-moves chain correctly.
                    if let Some(&atom_id) = held.get(tweezer) {
                        let atom_from = *s.atom_pos.get(&atom_id)
                            .ok_or(CompileError::Internal("move_tweezer: held atom_pos missing"))?;
                        s.atom_cursor.insert(atom_id, start + dur);
                        s.atom_pos.insert(atom_id, atom_from + *delta);
                    }
                }

                Instruction::MoveAtom { id, delta, profile } => {
                    s.ensure_atom(*id)?;
                    let start = s.atom_cursor.get(id).copied().unwrap_or(s.step_start);
                    let from = *s.atom_pos.get(id)
                        .ok_or(CompileError::Internal("move_atom: atom_pos missing after ensure_atom"))?;
                    let dist = delta.length();
                    let cm = move_profile(profile, &self.default_profile, dist)?;
                    let (dur, mp) = (f64::from(cm.duration), cm.profile);
                    push_move(&mut timeline, TrackId::Atom(*id), start, dur, *delta, mp);
                    s.atom_cursor.insert(*id, start + dur);
                    s.atom_pos.insert(*id, from + *delta); // running pos, for later path moves
                }

                Instruction::MoveTweezerTo { .. } | Instruction::MoveAtomTo { .. } | Instruction::MoveTrapTo { .. } => {
                    return Err(CompileError::Internal("move_to reached the compiler without lowering"));
                }

                Instruction::MoveTweezerPath { tweezer, waypoints, profile }
                | Instruction::MoveTrapPath { id: tweezer, waypoints, profile } => {
                    s.ensure_trap(*tweezer)?;
                    let tw_from = *s.trap_pos.get(tweezer)
                        .ok_or(CompileError::Internal("move_tweezer_path: trap_pos missing after ensure_trap"))?;
                    let mut pts = Vec::with_capacity(waypoints.len() + 1);
                    pts.push(tw_from);
                    pts.extend_from_slice(waypoints);
                    let (fracs, positions, dur) = sample_path_move(&pts, profile, &self.default_profile)?;
                    let dur = f64::from(dur);

                    let mut start = s.trap_cursor.get(tweezer).copied().unwrap_or(s.step_start);
                    if let Some(&atom_id) = held.get(tweezer) {
                        let ac = s.atom_cursor.get(&atom_id).copied().unwrap_or(s.step_start);
                        start = start.max(ac);
                    }
                    let times: Vec<f32> = fracs.iter().map(|f| (start + f64::from(*f) * dur) as f32).collect();
                    let tw_to = *positions.last().unwrap_or(&tw_from);
                    push_sampled(&mut timeline, TrackId::Trap(*tweezer), start, dur, times.clone(), positions.clone());
                    s.trap_cursor.insert(*tweezer, start + dur);
                    s.trap_pos.insert(*tweezer, tw_to);

                    // A held atom follows the path (offset preserved) at playback,
                    // derived from its Binding lane — track its cursor/pos only.
                    if let Some(&atom_id) = held.get(tweezer) {
                        let atom_from = *s.atom_pos.get(&atom_id)
                            .ok_or(CompileError::Internal("move_tweezer_path: held atom_pos missing"))?;
                        s.atom_cursor.insert(atom_id, start + dur);
                        s.atom_pos.insert(atom_id, atom_from + (tw_to - tw_from));
                    }
                }

                Instruction::MoveAtomPath { id, waypoints, profile } => {
                    s.ensure_atom(*id)?;
                    let from = *s.atom_pos.get(id)
                        .ok_or(CompileError::Internal("move_atom_path: atom_pos missing after ensure_atom"))?;
                    let mut pts = Vec::with_capacity(waypoints.len() + 1);
                    pts.push(from);
                    pts.extend_from_slice(waypoints);
                    let (fracs, positions, dur) = sample_path_move(&pts, profile, &self.default_profile)?;
                    let dur = f64::from(dur);
                    let start = s.atom_cursor.get(id).copied().unwrap_or(s.step_start);
                    let times: Vec<f32> = fracs.iter().map(|f| (start + f64::from(*f) * dur) as f32).collect();
                    let to = *positions.last().unwrap_or(&from);
                    push_sampled(&mut timeline, TrackId::Atom(*id), start, dur, times, positions);
                    s.atom_cursor.insert(*id, start + dur);
                    s.atom_pos.insert(*id, to);
                }

                Instruction::SetColor { id, to, duration } => {
                    s.ensure_atom(*id)?;
                    retarget(&mut s, &mut timeline, *id, *duration, ChannelKind::Color,
                        |s| &mut s.atom_colors, *to, color_seg,
                        "set_color: atom_colors missing after ensure_atom")?;
                }
                Instruction::SetOpacity { id, to, duration } => {
                    s.ensure_atom(*id)?;
                    retarget(&mut s, &mut timeline, *id, *duration, AtomRef::FADE,
                        AtomRef::fade_values, *to, AtomRef::ramp,
                        "set_opacity: atom_opacities missing after ensure_atom")?;
                }
                Instruction::SetShapeColor { id, to, duration } => {
                    s.ensure_shape(*id)?;
                    retarget(&mut s, &mut timeline, *id, *duration, ChannelKind::Color,
                        |s| &mut s.shape_colors, *to, color_seg,
                        "set_shape_color: shape_colors missing after ensure_shape")?;
                }
                Instruction::SetShapeOpacity { id, to, duration } => {
                    s.ensure_shape(*id)?;
                    retarget(&mut s, &mut timeline, *id, *duration, ShapeRef::FADE,
                        ShapeRef::fade_values, *to, ShapeRef::ramp,
                        "set_shape_opacity: shape_opacities missing after ensure_shape")?;
                }
                Instruction::SetIntensity { id, to, duration } => {
                    s.ensure_trap(*id)?;
                    retarget(&mut s, &mut timeline, *id, *duration, TrapRef::FADE,
                        TrapRef::fade_values, *to, TrapRef::ramp,
                        "set_intensity: trap_intensities missing after ensure_trap")?;
                }
                Instruction::SetCameraCenter { to, duration, .. } => {
                    let seg = Segment::camera_center(cam_center_cursor, cam_center, *to, duration.unwrap_or(0.0));
                    cam_center_cursor = seg.end();
                    push_seg(&mut timeline, TrackId::Camera, ChannelKind::CameraCenter, seg);
                    cam_center = *to;
                }
                Instruction::SetCameraZoom { to, duration, easing } => {
                    let start = cam_zoom_cursor;
                    let dur = f64::from(duration.unwrap_or(0.0));
                    let ease = easing.unwrap_or(Easing::CubicInOut);
                    push_seg(&mut timeline, TrackId::Camera, ChannelKind::CameraZoom, Segment {
                        start, duration: dur,
                        kind: SegmentKind::CameraZoom { from: cam_zoom, to: *to, easing: ease },
                    });
                    cam_zoom_cursor = start + dur;
                    cam_zoom = *to;
                }
                Instruction::SetCameraRotation { to, duration, easing } => {
                    let start = cam_rotation_cursor;
                    let dur = f64::from(duration.unwrap_or(0.0));
                    let ease = easing.unwrap_or(Easing::CubicInOut);
                    push_seg(&mut timeline, TrackId::Camera, ChannelKind::CameraRotation, Segment {
                        start, duration: dur,
                        kind: SegmentKind::CameraRotation { from: cam_rotation, to: *to, easing: ease },
                    });
                    cam_rotation_cursor = start + dur;
                    cam_rotation = *to;
                }

                // Lifecycle: spawn

                Instruction::SpawnAtom { seq_id, template, fade } => {
                    let r = AtomRef::Seq(*seq_id);
                    // Currently only a single spawn cycle per SeqAtomId is supported.
                    if s.spawned_atoms.contains(seq_id) || s.despawned_atoms.contains(seq_id) {
                        return Err(CompileError::SeqAtomAlreadyDespawned(*seq_id));
                    }
                    s.spawned_atoms.insert(*seq_id);
                    let resolved = template.style.resolve(&s.theme);
                    s.atom_pos.insert(r, template.position);
                    s.atom_colors.insert(r, resolved.color);
                    let tpl = SpawnTemplate::Atom { seq_id: *seq_id, atom: template.clone() };
                    spawn_in(&mut s, &mut timeline, r, tpl, resolved.opacity, *fade);
                }
                Instruction::SpawnTrap { seq_id, template, fade } => {
                    let r = TrapRef::Seq(*seq_id);
                    if s.spawned_traps.contains(seq_id) || s.despawned_traps.contains(seq_id) {
                        return Err(CompileError::SeqTrapAlreadyDespawned(*seq_id));
                    }
                    s.spawned_traps.insert(*seq_id);
                    s.trap_pos.insert(r, template.position);
                    let tpl = SpawnTemplate::Trap { seq_id: *seq_id, trap: template.clone() };
                    spawn_in(&mut s, &mut timeline, r, tpl, template.intensity, *fade);
                }
                Instruction::SpawnShape { seq_id, template, fade } => {
                    let r = ShapeRef::Seq(*seq_id);
                    if s.spawned_shapes.contains(seq_id) || s.despawned_shapes.contains(seq_id) {
                        return Err(CompileError::SeqShapeAlreadyDespawned(*seq_id));
                    }
                    s.spawned_shapes.insert(*seq_id);
                    s.shape_colors.insert(r, shape_color(template));
                    let tpl = SpawnTemplate::Shape { seq_id: *seq_id, shape: template.clone() };
                    spawn_in(&mut s, &mut timeline, r, tpl, template.style.opacity, *fade);
                }

                // Lifecycle: despawn

                // A scene-owned target falls through to the Hide arm below.
                Instruction::DespawnAtom { target: target @ AtomRef::Seq(seq_id), fade } => {
                    despawn(&mut s, &mut timeline, *target, *fade)?;
                    s.spawned_atoms.remove(seq_id);
                    s.despawned_atoms.insert(*seq_id);
                }
                Instruction::DespawnTrap { target: target @ TrapRef::Seq(seq_id), fade } => {
                    despawn(&mut s, &mut timeline, *target, *fade)?;
                    s.spawned_traps.remove(seq_id);
                    s.despawned_traps.insert(*seq_id);
                }
                Instruction::DespawnShape { target: target @ ShapeRef::Seq(seq_id), fade } => {
                    despawn(&mut s, &mut timeline, *target, *fade)?;
                    s.spawned_shapes.remove(seq_id);
                    s.despawned_shapes.insert(*seq_id);
                }

                // Visibility toggle

                Instruction::ShowAtom { target, fade } => show(&mut s, &mut timeline, *target, *fade)?,
                Instruction::ShowTrap { target, fade } => show(&mut s, &mut timeline, *target, *fade)?,
                Instruction::ShowShape { target, fade } => show(&mut s, &mut timeline, *target, *fade)?,

                // Despawning a scene-owned entity hides it: it stays in the base frame.
                Instruction::HideAtom { target, fade }
                | Instruction::DespawnAtom { target: target @ AtomRef::Scene(_), fade } => {
                    hide(&mut s, &mut timeline, *target, *fade)?;
                }
                Instruction::HideTrap { target, fade }
                | Instruction::DespawnTrap { target: target @ TrapRef::Scene(_), fade } => {
                    hide(&mut s, &mut timeline, *target, *fade)?;
                }
                Instruction::HideShape { target, fade }
                | Instruction::DespawnShape { target: target @ ShapeRef::Scene(_), fade } => {
                    hide(&mut s, &mut timeline, *target, *fade)?;
                }

                // A negative, NaN or infinite wait is no wait: it would move the
                // lane back or poison every later time.
                Instruction::Wait { target, duration } => match (target, sane_duration(Some(*duration)).map_or(0.0, f64::from)) {
                    (Some(AnyRef::Atom(r)), duration) => {
                        let c = s.atom_cursor.get(r).copied().unwrap_or(s.step_start);
                        s.atom_cursor.insert(*r, c + duration);
                    }
                    (Some(AnyRef::Trap(r)), duration) => {
                        let c = s.trap_cursor.get(r).copied().unwrap_or(s.step_start);
                        s.trap_cursor.insert(*r, c + duration);
                    }
                    (Some(AnyRef::Shape(r)), duration) => {
                        let c = s.shape_cursor.get(r).copied().unwrap_or(s.step_start);
                        s.shape_cursor.insert(*r, c + duration);
                    }
                    // Timed barrier: close the current step at the frontier, then
                    // dwell `duration` (the idle becomes the next step's lead-in).
                    (None, duration) => {
                        let cam_max = cam_center_cursor.max(cam_zoom_cursor).max(cam_rotation_cursor);
                        let gm = global_end(&s.atom_cursor, &s.trap_cursor, &s.shape_cursor, &s.aod_cursor, &s.gate_cursor, cam_max);
                        step_infos.push(StepInfo {
                            index: step_idx,
                            start_time: step_start as f32,
                            duration: (gm - step_start) as f32,
                        });
                        step_idx += 1;
                        let resume = gm + duration;
                        step_start = resume;
                        s.step_start = resume;
                        for v in s.atom_cursor.values_mut() { *v = resume; }
                        for v in s.trap_cursor.values_mut() { *v = resume; }
                        for v in s.shape_cursor.values_mut() { *v = resume; }
                        for v in s.aod_cursor.values_mut() { *v = resume; }
                        for v in s.gate_cursor.values_mut() { *v = resume; }
                        cam_center_cursor = resume;
                        cam_zoom_cursor = resume;
                        cam_rotation_cursor = resume;
                    }
                },
            }
        }

        // Validate each AOD lane against the array's base state (the on/off and
        // tone-count state machine), and include AOD sweep ends in the duration.
        let mut aod_max = step_start;
        for (id, track) in &timeline.tracks {
            let TrackId::Aod(aod_id) = id else { continue };
            let base = scene.aod(*aod_id).map_or(crate::AodState::default(), crate::AodState::from);
            let segs = track.channel(ChannelKind::Aod);
            crate::aod_schedule::validate(&base, &track.aod_ops()).map_err(CompileError::Aod)?;
            if let Some(last) = segs.last() {
                aod_max = aod_max.max(last.end());
            }
        }

        // Gate lanes carry their own cursors too (like AOD); fold their ends in.
        let mut gate_max = step_start;
        for (id, track) in &timeline.tracks {
            let TrackId::Gate(_) = id else { continue };
            if let Some(last) = track.channel(ChannelKind::Gate).last() {
                gate_max = gate_max.max(last.end());
            }
        }

        let cam_max = cam_center_cursor.max(cam_zoom_cursor).max(cam_rotation_cursor);
        let total = global_end(&s.atom_cursor, &s.trap_cursor, &s.shape_cursor, &s.aod_cursor, &s.gate_cursor, cam_max)
            .max(step_start)
            .max(aod_max)
            .max(gate_max);
        step_infos.push(StepInfo {
            index: step_idx,
            start_time: step_start as f32,
            duration: (total - step_start) as f32,
        });

        timeline.steps = step_infos;
        timeline.total_duration = crate::timeline::end_f32(total);
        Ok(timeline)
    }
}

/// What differs between atoms, traps and shapes when compiling their
/// lifecycle, visibility and fades: the cursor and fade-value maps, the track,
/// and the channel a fade ramps (opacity, or intensity for traps).
trait Lane: Copy + Eq + std::hash::Hash {
    const FADE: ChannelKind;
    fn track(self) -> TrackId;
    fn ensure(self, s: &CompileState) -> Result<(), CompileError>;
    fn cursors(s: &mut CompileState) -> &mut HashMap<Self, f64>;
    fn fade_values(s: &mut CompileState) -> &mut HashMap<Self, f32>;
    fn ramp(from: f32, to: f32) -> SegmentKind {
        match Self::FADE {
            ChannelKind::Intensity => SegmentKind::Intensity { from, to, easing: Easing::Linear },
            _ => SegmentKind::Opacity { from, to, easing: Easing::Linear },
        }
    }
}

impl Lane for AtomRef {
    const FADE: ChannelKind = ChannelKind::Opacity;
    fn track(self) -> TrackId { TrackId::Atom(self) }
    fn ensure(self, s: &CompileState) -> Result<(), CompileError> { s.ensure_atom(self) }
    fn cursors(s: &mut CompileState) -> &mut HashMap<Self, f64> { &mut s.atom_cursor }
    fn fade_values(s: &mut CompileState) -> &mut HashMap<Self, f32> { &mut s.atom_opacities }
}

impl Lane for TrapRef {
    const FADE: ChannelKind = ChannelKind::Intensity;
    fn track(self) -> TrackId { TrackId::Trap(self) }
    fn ensure(self, s: &CompileState) -> Result<(), CompileError> { s.ensure_trap(self) }
    fn cursors(s: &mut CompileState) -> &mut HashMap<Self, f64> { &mut s.trap_cursor }
    fn fade_values(s: &mut CompileState) -> &mut HashMap<Self, f32> { &mut s.trap_intensities }
}

impl Lane for ShapeRef {
    const FADE: ChannelKind = ChannelKind::Opacity;
    fn track(self) -> TrackId { TrackId::Shape(self) }
    fn ensure(self, s: &CompileState) -> Result<(), CompileError> { s.ensure_shape(self) }
    fn cursors(s: &mut CompileState) -> &mut HashMap<Self, f64> { &mut s.shape_cursor }
    fn fade_values(s: &mut CompileState) -> &mut HashMap<Self, f32> { &mut s.shape_opacities }
}

fn lane_cursor<L: Lane>(s: &mut CompileState, r: L) -> f64 {
    let start = s.step_start;
    L::cursors(s).get(&r).copied().unwrap_or(start)
}

fn fade_value<L: Lane>(s: &mut CompileState, r: L) -> f32 {
    L::fade_values(s).get(&r).copied().unwrap_or(1.0)
}

fn color_seg(from: Color, to: Color) -> SegmentKind {
    SegmentKind::Color { from, to, easing: Easing::Linear }
}

/// Ramp one of `r`'s values (colour, opacity, intensity) to `to` from its
/// cursor, and record `to` as its new value. `missing` is the error message
/// for a value `ensure` failed to seed.
#[allow(clippy::too_many_arguments)]
fn retarget<L: Lane, V: Copy>(
    s: &mut CompileState,
    tl: &mut Timeline,
    r: L,
    duration: Option<f32>,
    channel: ChannelKind,
    values: fn(&mut CompileState) -> &mut HashMap<L, V>,
    to: V,
    seg: fn(V, V) -> SegmentKind,
    missing: &'static str,
) -> Result<(), CompileError> {
    let start = lane_cursor(s, r);
    let from = *values(s).get(&r)
        .ok_or(CompileError::Internal(missing))?;
    let dur = f64::from(duration.unwrap_or(0.0));
    push_seg(tl, r.track(), channel, Segment { start, duration: dur, kind: seg(from, to) });
    L::cursors(s).insert(r, start + dur);
    values(s).insert(r, to);
    Ok(())
}

/// Materialise a spawned entity at its cursor, fading in to `target` if asked.
fn spawn_in<L: Lane>(s: &mut CompileState, tl: &mut Timeline, r: L, template: SpawnTemplate, target: f32, fade: Option<f32>) {
    let time = lane_cursor(s, r);
    L::fade_values(s).insert(r, target);
    tl.track_mut(r.track()).spawn = Some(SpawnSegment { template, time: time as f32 });
    let fade = sane_duration(fade);
    let d = fade.map_or(0.0, f64::from);
    if fade.is_some() {
        push_seg(tl, r.track(), L::FADE, Segment { start: time, duration: d, kind: L::ramp(0.0, target) });
    }
    L::cursors(s).insert(r, time + d);
}

/// Ramp `r` down to zero over `fade` from its cursor; returns when it ends.
fn fade_out<L: Lane>(s: &mut CompileState, tl: &mut Timeline, r: L, fade: Option<f32>) -> Result<f64, CompileError> {
    r.ensure(s)?;
    let time = lane_cursor(s, r);
    let Some(d) = sane_duration(fade).map(f64::from) else { return Ok(time) };
    let from = fade_value(s, r);
    push_seg(tl, r.track(), L::FADE, Segment { start: time, duration: d, kind: L::ramp(from, 0.0) });
    Ok(time + d)
}

/// Remove a spawned entity once its fade-out ends.
fn despawn<L: Lane>(s: &mut CompileState, tl: &mut Timeline, r: L, fade: Option<f32>) -> Result<(), CompileError> {
    let end = fade_out(s, tl, r, fade)?;
    tl.track_mut(r.track()).despawn = Some(end as f32);
    L::cursors(s).insert(r, end);
    Ok(())
}

/// Hide an entity once its fade-out ends.
fn hide<L: Lane>(s: &mut CompileState, tl: &mut Timeline, r: L, fade: Option<f32>) -> Result<(), CompileError> {
    let end = fade_out(s, tl, r, fade)?;
    push_visibility(tl, r.track(), end, false);
    L::cursors(s).insert(r, end);
    Ok(())
}

/// Show an entity, fading in to its value. Without a fade the value is still
/// asserted, so a show after a fade-out is not stuck at the hide's 0.
fn show<L: Lane>(s: &mut CompileState, tl: &mut Timeline, r: L, fade: Option<f32>) -> Result<(), CompileError> {
    r.ensure(s)?;
    let time = lane_cursor(s, r);
    push_visibility(tl, r.track(), time, true);
    let to = fade_value(s, r);
    let (from, d) = match sane_duration(fade) { Some(d) => (0.0, f64::from(d)), None => (to, 0.0) };
    push_seg(tl, r.track(), L::FADE, Segment { start: time, duration: d, kind: L::ramp(from, to) });
    L::cursors(s).insert(r, time + d);
    Ok(())
}

/// Append an instantaneous visibility flip to a track's `Visibility` channel.
fn push_visibility(tl: &mut Timeline, owner: TrackId, time: f64, visible: bool) {
    push_seg(tl, owner, ChannelKind::Visibility, Segment {
        start: time,
        duration: 0.0,
        kind: SegmentKind::Visibility { visible },
    });
}

fn global_end(
    atom_cursor: &HashMap<AtomRef, f64>,
    trap_cursor: &HashMap<TrapRef, f64>,
    shape_cursor: &HashMap<ShapeRef, f64>,
    aod_cursor: &HashMap<crate::AodId, f64>,
    gate_cursor: &HashMap<crate::GateId, f64>,
    camera_cursor: f64,
) -> f64 {
    let mut m = camera_cursor;
    for &v in atom_cursor.values() { if v > m { m = v; } }
    for &v in trap_cursor.values() { if v > m { m = v; } }
    for &v in shape_cursor.values() { if v > m { m = v; } }
    for &v in aod_cursor.values() { if v > m { m = v; } }
    for &v in gate_cursor.values() { if v > m { m = v; } }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sequence::{CjBudget, Curve};
    use crate::{Atom, Trap, TrapKind};

    #[test]
    fn lost_atom_is_hidden_at_the_end() {
        // The f32 fade widens to 1.3000000119; the end must not round below it.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(10.0);
        seq.wait(a, 1.0);
        seq.lose(a, 0.3);
        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        assert!(!scene.atom(a).unwrap().visible);
    }

    #[test]
    fn short_stored_duration_is_raised_on_append() {
        // A file saved with the end rounded down still reaches its last segment.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(10.0);
        seq.wait(a, 1.0);
        seq.lose(a, 0.3);
        let mut tl = seq.compile(&scene).unwrap();
        tl.total_duration = 1.3;
        scene.append_timeline(tl);
        scene.seek(scene.timeline_duration());
        assert!(!scene.atom(a).unwrap().visible);
    }

    #[test]
    fn second_append_keeps_the_first_end_state() {
        // The join is the first timeline's end, so its last segment stays applied.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let b = scene.add_atom(Atom::new(Vec3::X));
        let mut first = Sequence::new(10.0);
        first.wait(a, 1.0);
        first.lose(a, 0.3);
        scene.append(&first).unwrap();
        let mut second = Sequence::new(10.0);
        second.wait(b, 1.0);
        scene.append(&second).unwrap();
        assert!(!scene.atom(a).unwrap().visible);
    }

    // A fade that is zero, negative or NaN means "no fade", as on the
    // `Timeline`/`Scene` paths. Passed through, it gave segments a negative
    // or NaN duration and moved lane cursors backwards.
    #[test]
    fn bad_fades_mean_no_fade() {
        for fade in [0.0, -1.0, f32::NAN] {
            let mut scene = Scene::new();
            let a = scene.add_atom(crate::Atom::new(Vec3::ZERO));
            let b = scene.add_atom(crate::Atom::new(Vec3::X));
            let t = scene.add_trap(crate::Trap::new(Vec3::Y, crate::TrapKind::Static));
            let mut seq = Sequence::new(10.0);
            seq.wait(a, 1.0);
            seq.hide_atom(a, Some(fade));
            seq.show_atom(a, Some(fade));
            seq.hide_trap(t, Some(fade));
            let sp = seq.spawn_atom(crate::Atom::new(Vec3::NEG_X), Some(fade));
            seq.despawn_atom(sp, Some(fade));
            seq.lose(b, fade);
            scene.append(&seq).unwrap();

            let tl = scene.timeline().unwrap();
            assert_eq!(tl.total_duration, 1.0, "fade {fade}");
            for track in tl.tracks.values() {
                for seg in track.channels.values().flatten() {
                    assert!(seg.start >= 0.0 && seg.duration >= 0.0, "fade {fade}: {seg:?}");
                }
                assert!(track.despawn.is_none_or(|d| d >= 0.0), "fade {fade}");
            }
            // Hidden and shown again at t = 1, at full opacity.
            scene.seek(1.0);
            let atom = scene.atom(a).unwrap();
            assert!(atom.visible, "fade {fade}");
            assert_eq!(scene.resolve_atom_style(atom).opacity, 1.0, "fade {fade}");
        }
    }

    /// Motion-channel segments of a track (empty if the track is absent).
    fn motion(tl: &Timeline, owner: TrackId) -> &[Segment] {
        tl.track(owner).map(|t| t.channel(ChannelKind::Motion)).unwrap_or(&[])
    }

    /// Total motion segments across every track.
    fn total_motion(tl: &Timeline) -> usize {
        tl.tracks.values().map(|t| t.channel(ChannelKind::Motion).len()).sum()
    }

    #[test]
    fn tweezer_pickup_move_drop() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(6.0, 0.0, 0.0));
        seq.unbind(atom);
        seq.move_tweezer(tw, Vec3::ZERO);

        // Carry is derived (no baked atom move): the atom rides the tweezer +6
        // while held, then stays put when the tweezer moves back after the drop.
        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        assert!((scene.atom(atom).unwrap().position.x - 6.0).abs() < 0.05, "atom held +6 then dropped");
    }

    #[test]
    fn carry_ignores_teleport_between_holds() {
        // A carrier teleport while *not* holding must not move the atom, and must
        // not be double-counted by the holds on either side of it (it shares an
        // instant with the drop that opens the gap and the pickup that closes it).
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(3.0, 0.0, 0.0)); // hold 1: +3
        seq.unbind(atom);
        seq.teleport_tweezer(tw, Vec3::new(100.0, 0.0, 0.0)); // gap: must NOT move atom
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(1.0, 0.0, 0.0)); // hold 2: +1
        seq.unbind(atom);
        scene.append(&seq).unwrap();
        let dur = scene.timeline_duration();

        // Seek to the end…
        scene.seek(dur);
        let via_seek = scene.atom(atom).unwrap().position;
        assert!((via_seek.x - 4.0).abs() < 0.05, "seek: expected 4, got {via_seek:?}");

        // …and reach it by advancing — both paths must agree (no seek/advance drift).
        scene.seek(0.0);
        let mut tacc = 0.0;
        while tacc < dur {
            scene.advance(0.05);
            tacc += 0.05;
        }
        scene.advance(1.0);
        let via_tick = scene.atom(atom).unwrap().position;
        assert!((via_tick.x - 4.0).abs() < 0.05, "tick: expected 4, got {via_tick:?}");
    }

    #[test]
    fn gate_outline_follows_the_animation() {
        use crate::{Gate, GateAnimation, ShapeKind};
        let mut scene = Scene::new();
        let a = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let cz = scene.add_gate(Gate::new("X"));
        let mut seq = Sequence::new(5.0);
        seq.gate(cz, vec![vec![a]], 2.0);
        scene.append(&seq).unwrap();

        // Radius of the single-trap circle outline at time t.
        let radius = |scene: &mut Scene, t: f32| {
            scene.seek(t);
            scene
                .gate_overlays()
                .iter()
                .find_map(|s| match &s.kind {
                    ShapeKind::Line { points, closed: true } => Some(points[0].length()),
                    _ => None,
                })
                .unwrap()
        };
        let pad = crate::GateStyle::default().pad;

        scene.set_gate_animation(GateAnimation::None, 0.25);
        assert!((radius(&mut scene, 0.1) - pad).abs() < 1e-5);

        scene.set_gate_animation(GateAnimation::Grow, 0.25);
        let early = radius(&mut scene, 0.1);
        let late = radius(&mut scene, 1.9);
        assert!(early < late && late <= pad + 1e-5, "{early} {late}");
    }

    #[test]
    fn gate_on_atoms_outlines_them_without_traps() {
        use crate::{Gate, ShapeKind};
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let a = scene.add_atom(crate::Atom::new(Vec3::ZERO));
        let b = scene.add_atom(crate::Atom::new(Vec3::new(6.0, 0.0, 0.0)));
        let cz = scene.add_gate(Gate::new("CZ"));
        let mut seq = Sequence::new(10.0);
        // The tweezer carries `a` next to `b`, then the gate fires on the pair.
        seq.bind(a, tw);
        seq.move_tweezer_in(tw, Vec3::new(4.0, 0.0, 0.0), 1.0);
        seq.wait_all(0.0);
        seq.gate(cz, vec![vec![a, b]], 1.0);
        scene.append(&seq).unwrap();

        scene.seek(1.5);
        let outline = scene
            .gate_overlays()
            .iter()
            .find_map(|s| match &s.kind {
                ShapeKind::Line { points, closed: true } => Some(points.clone()),
                _ => None,
            })
            .expect("an outline around the pair");
        let center = outline.iter().copied().sum::<Vec3>() / outline.len() as f32;
        assert!((center.x - 5.0).abs() < 0.05, "outline centred between the atoms: {center:?}");
    }

    #[test]
    fn lost_atom_stays_where_it_was_lost() {
        // Explicit bind and smart pickup both end at the loss.
        for smart in [false, true] {
            let mut scene = Scene::new();
            let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
            let atom = scene.add_atom(crate::Atom::new(Vec3::ZERO));
            let mut seq = Sequence::new(10.0);
            if smart {
                seq.pickup(tw, 0.1);
            } else {
                seq.bind(atom, tw);
            }
            seq.move_tweezer_in(tw, Vec3::new(2.0, 0.0, 0.0), 1.0);
            seq.wait_all(0.0); // a smart pickup does not advance the atom's cursor
            seq.lose(atom, 0.5);
            seq.wait_all(0.0);
            seq.move_tweezer_in(tw, Vec3::new(3.0, 0.0, 0.0), 1.0);
            scene.append(&seq).unwrap();

            scene.seek(scene.timeline_duration());
            let a = scene.atom(atom).unwrap();
            assert!((a.position.x - 2.0).abs() < 1e-4, "smart={smart}: {:?}", a.position);
            assert!(!a.visible);
            assert!((scene.trap(tw).unwrap().position.x - 5.0).abs() < 1e-4);
        }
    }

    #[test]
    fn loss_leaves_a_ghost_and_herald_flashes_once() {
        use crate::{EventCategory, ShapeKind};
        let mut scene = Scene::new();
        let a = scene.add_atom(crate::Atom::new(Vec3::ZERO));
        let b = scene.add_atom(crate::Atom::new(Vec3::new(3.0, 0.0, 0.0)));
        let mut seq = Sequence::new(10.0);
        seq.wait(a, 1.0);
        seq.lose(a, 0.5); // lost at t = 1
        seq.wait(b, 0.1);
        seq.herald(vec![b.into()], true, 0.4); // t = 0.1
        scene.append(&seq).unwrap();

        let rings = |scene: &Scene| {
            scene.gate_overlays().iter().filter(|s| matches!(s.kind, ShapeKind::Line { closed: true, .. })).count()
        };
        scene.seek(0.3);
        assert_eq!(rings(&scene), 1, "herald flash on b");
        scene.seek(0.6);
        assert_eq!(rings(&scene), 0, "flash over, a not lost yet");
        scene.seek(1.2);
        assert_eq!(rings(&scene), 1, "ghost ring on a");
        assert_eq!(scene.gate_overlays().len(), 3, "ring + cross");
        scene.seek(5.0);
        assert_eq!(rings(&scene), 1, "the ghost stays");

        scene.seek(0.0);
        scene.advance(2.0);
        let events = scene.drain_timeline_events();
        let labels: Vec<_> = events.iter().map(|e| (e.label.as_str(), e.category)).collect();
        assert!(labels.contains(&("loss", EventCategory::Measurement)), "{labels:?}");
        assert!(labels.contains(&("herald: success", EventCategory::Measurement)), "{labels:?}");
    }

    #[test]
    fn gate_fire_derives_overlay_inside_interval_only() {
        use crate::{Gate, ShapeKind};
        let mut scene = Scene::new();
        let a = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let b = scene.add_trap(Trap::new(Vec3::new(2.0, 0.0, 0.0), TrapKind::Static));
        let cz = scene.add_gate(Gate::new("CZ"));

        let mut seq = Sequence::new(5.0);
        seq.wait_all(1.0); // gate fires in [1, 3)
        seq.gate(cz, vec![vec![a, b]], 2.0);
        scene.append(&seq).unwrap();

        let count_outlines = |scene: &Scene| {
            scene
                .gate_overlays()
                .iter()
                .filter(|s| matches!(s.kind, ShapeKind::Line { closed: true, .. }))
                .count()
        };
        let labels = |scene: &Scene| {
            scene
                .gate_overlays()
                .iter()
                .filter_map(|s| match &s.kind {
                    ShapeKind::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        scene.seek(0.5); // before the fire
        assert_eq!(count_outlines(&scene), 0, "no overlay before fire");

        scene.seek(2.0); // inside the fire
        assert_eq!(count_outlines(&scene), 1, "one stadium overlay for the pair");
        assert!(labels(&scene).contains(&"CZ".to_string()), "gate name labelled");

        scene.seek(4.0); // after the fire
        assert_eq!(count_outlines(&scene), 0, "overlay gone after fire");
    }

    #[test]
    fn gate_fire_in_a_zone_glows_the_outline_and_labels_each_group() {
        use crate::{Gate, ShapeKind, Zone, ZoneStyle};
        let mut scene = Scene::new();
        let traps: Vec<_> = (0..6)
            .map(|i| scene.add_trap(Trap::new(Vec3::new(0.0, i as f32, 0.0), TrapKind::Static)))
            .collect();
        let zone = Zone::from_traps(&mut scene, Some("interaction"), &traps, ZoneStyle::default());
        let (zone_shape, zone_label) = (zone.shape_id, zone.label_id.unwrap());
        let zid = scene.add_zone(zone);
        let cz = scene.add_gate(Gate::new("CZ"));
        let mut seq = Sequence::new(5.0);
        seq.gate_in_zone(cz, vec![vec![traps[0], traps[1]], vec![traps[2], traps[3]], vec![traps[4], traps[5]]], zid, 1.0);
        scene.append(&seq).unwrap();
        scene.seek(0.5);

        // The glow has the zone outline's own geometry.
        let outline = format!("{:?}", scene.shape(zone_shape).unwrap().kind);
        assert!(scene.gate_overlays().iter().any(|s| format!("{:?}", s.kind) == outline), "glow fills the zone outline");

        // A "CZ" above each pair, so every pair says which gate it is.
        let label_y = |kind: &ShapeKind| match kind {
            ShapeKind::Text { position, .. } => position.y,
            _ => unreachable!(),
        };
        let mut ys: Vec<f32> = scene
            .gate_overlays()
            .iter()
            .filter(|s| matches!(&s.kind, ShapeKind::Text { text, .. } if text == "CZ"))
            .map(|s| label_y(&s.kind))
            .collect();
        ys.sort_by(f32::total_cmp);
        assert_eq!(ys.len(), 3, "one label per group");
        for (y, top) in ys.iter().zip([1.0, 3.0, 5.0]) {
            assert!(*y > top, "label {y} above its pair's top trap at {top}");
        }
        let _ = zone_label;
    }

    #[test]
    fn gate_fire_pulses_under_a_still_outline() {
        use crate::{Gate, Layer, ShapeKind};
        let mut scene = Scene::new();
        let trap = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let h = scene.add_gate(Gate::new("H"));
        let mut seq = Sequence::new(5.0);
        seq.gate(h, vec![vec![trap]], 1.0);
        scene.append(&seq).unwrap();
        let pulse_fills = |scene: &Scene| {
            scene.gate_overlays().iter().filter(|s| matches!(s.kind, ShapeKind::Polygon { .. })).count()
        };
        let outline = |scene: &Scene| {
            scene.gate_overlays().iter().find(|s| s.style.stroke.is_some()).map(|s| format!("{:?}", s.kind))
        };

        // The pulse is dark at the start of the fire and full mid-fire,
        // drawn under the atoms; the outline does not move.
        scene.seek(0.0);
        assert_eq!(pulse_fills(&scene), 0);
        let still = outline(&scene);
        scene.seek(0.5);
        assert!(pulse_fills(&scene) > 0);
        assert!(scene
            .gate_overlays()
            .iter()
            .filter(|s| matches!(s.kind, ShapeKind::Polygon { .. }))
            .all(|s| s.style.layer == Layer::Background));
        assert_eq!(outline(&scene), still, "default themes keep the outline still");
    }

    #[test]
    fn path_move_passes_through_waypoint_without_stopping() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let waypoint = Vec3::new(4.0, 0.0, 0.0);
        let dest = Vec3::new(4.0, 4.0, 0.0);

        let mut seq = Sequence::new(5.0);
        seq.move_tweezer_path(tw, vec![waypoint, dest]);
        let tl = seq.compile(&scene).unwrap();
        // One Sampled motion segment, no zero-endpoint moves.
        assert_eq!(total_motion(&tl), 1);
        assert!(matches!(motion(&tl, TrackId::Trap(tw.into()))[0].kind, SegmentKind::Sampled { .. }));

        let dur = tl.total_duration;
        assert!(dur > 0.0);
        scene.append_timeline(tl);

        let n = 200;
        let dt = dur / n as f32;
        let mut positions = vec![scene.trap(tw).unwrap().position];
        for _ in 0..n {
            scene.advance(dt);
            positions.push(scene.trap(tw).unwrap().position);
        }

        // Ends exactly at the destination.
        let last = *positions.last().unwrap();
        assert!((last - dest).length() < 1e-2, "ended at {last:?}, want {dest:?}");
        // The polyline corner is hit (closest approach to the waypoint is tiny).
        let nearest = positions.iter().map(|p| (*p - waypoint).length()).fold(f32::INFINITY, f32::min);
        assert!(nearest < 0.1, "closest approach to waypoint was {nearest}");
        // Speed is nonzero through the interior — it never stops at the waypoint,
        // only at the two true endpoints.
        let speeds: Vec<f32> = positions.windows(2).map(|w| (w[1] - w[0]).length() / dt).collect();
        let interior = &speeds[speeds.len() / 10..speeds.len() * 9 / 10];
        let min_interior = interior.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(min_interior > 0.1, "interior speed dipped to {min_interior} — stopped mid-path");
    }

    #[test]
    fn path_move_carries_held_atom() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer_path(tw, vec![Vec3::new(3.0, 0.0, 0.0), Vec3::new(3.0, 3.0, 0.0)]);
        let tl = seq.compile(&scene).unwrap();
        // Only the tweezer's path is baked; the held atom follows it at playback
        // (derived from its Binding lane).
        assert_eq!(total_motion(&tl), 1);

        let dur = tl.total_duration;
        scene.append_timeline(tl);
        scene.advance(dur + 0.5);
        assert!((scene.atom(atom).unwrap().position - Vec3::new(3.0, 3.0, 0.0)).length() < 1e-2);
    }

    #[test]
    fn tweezer_move_without_atom() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));

        let mut seq = Sequence::new(5.0);
        seq.move_tweezer(tw, Vec3::new(3.0, 0.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        assert_eq!(total_motion(&tl), 1);
    }

    #[test]
    fn per_entity_chaining() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let b = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(a, Vec3::new(10.0, 0.0, 0.0));
        seq.move_atom(b, Vec3::new(2.0, 0.0, 0.0));
        seq.move_atom(b, Vec3::new(2.0, 4.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        assert_eq!(total_motion(&tl), 3);

        // b starts with a, not after it, and its two moves chain back-to-back.
        let b_segs = motion(&tl, TrackId::Atom(b.into()));
        assert_eq!(b_segs.len(), 2);
        assert_eq!(b_segs[0].start, 0.0);
        assert!((b_segs[1].start - b_segs[0].end()).abs() < 1e-5);
    }

    #[test]
    fn barrier_synchronises() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let b = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(a, Vec3::new(10.0, 0.0, 0.0));
        seq.move_atom(b, Vec3::new(1.0, 0.0, 0.0));
        seq.barrier();
        seq.move_atom(b, Vec3::new(1.0, 5.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        let a_end = motion(&tl, TrackId::Atom(a.into()))[0].end();
        let b_post = motion(&tl, TrackId::Atom(b.into()))[1].start;
        assert!((b_post - a_end).abs() < 1e-5);
    }

    #[test]
    fn first_touch_after_barrier_starts_at_step_start() {
        // An entity first moved after a barrier must start at the barrier time,
        // not retroactively at the timeline origin.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let c = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(a, Vec3::new(10.0, 0.0, 0.0)); // defines the barrier time
        seq.barrier();
        seq.move_atom(c, Vec3::new(1.0, 0.0, 0.0)); // c first touched here

        let tl = seq.compile(&scene).unwrap();
        let a_end = motion(&tl, TrackId::Atom(a.into()))[0].end();
        let c_start = motion(&tl, TrackId::Atom(c.into()))[0].start;
        assert!(a_end > 0.0);
        assert!(
            (c_start - a_end).abs() < 1e-5,
            "c first-touched after barrier should start at {a_end}, got {c_start}"
        );
    }

    #[test]
    fn compile_unknown_atom_error() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.remove_atom(atom);

        let mut seq = Sequence::new(5.0);
        seq.move_atom(atom, Vec3::X);
        let result = seq.compile(&scene);
        assert!(result.is_err());
        assert!(matches!(result.unwrap_err(), CompileError::UnknownAtom(_)));
    }

    #[test]
    fn compile_unknown_trap_error() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        scene.remove_trap(tw);

        let mut seq = Sequence::new(5.0);
        seq.move_tweezer(tw, Vec3::X);
        let result = seq.compile(&scene);
        assert!(result.is_err());
        assert!(matches!(result.unwrap_err(), CompileError::UnknownTrap(_)));
    }

    #[test]
    fn unbind_without_bind_compiles() {
        // Releasing an atom that was never bound is harmless — just a Drop marker
        // that resolves to no carry. Binding conflicts are a playback concern now,
        // not a compile error.
        let mut scene = Scene::new();
        scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.unbind(atom);
        assert!(seq.compile(&scene).is_ok());
    }

    #[test]
    fn rebinding_an_atom_compiles_and_last_wins() {
        // An atom bound twice no longer errors: the later bind wins at playback
        // and the displaced carrier is surfaced via `Scene::binding_conflicts`.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let other = scene.add_trap(Trap::new(Vec3::X, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.bind(atom, other);
        seq.move_tweezer(other, Vec3::new(1.0, 0.0, 0.0));
        // The atom rides `other`, the later carrier, keeping its offset.
        play_to_end(&mut scene, &seq);
        assert!((scene.atom(atom).unwrap().position.x - 1.0).abs() < 1e-3);
    }

    #[test]
    fn compile_place_atom() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.place_atom(atom, Vec3::new(3.0, 4.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        let segs = motion(&tl, TrackId::Atom(atom.into()));
        assert_eq!(segs.len(), 1);
        assert!(segs[0].duration.abs() < 1e-9, "PlaceAtom should have zero duration");
        match &segs[0].kind {
            SegmentKind::Teleport { to } => {
                assert!((to.x - 3.0).abs() < 0.01);
                assert!((to.y - 4.0).abs() < 0.01);
            }
            _ => panic!("expected a Teleport segment"),
        }
    }

    #[test]
    fn compile_teleport_tweezer_with_held_atom() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.wait_all(1.0); // teleport happens *after* the grab, so the atom rides it
        seq.teleport_tweezer(tw, Vec3::new(5.0, 5.0, 0.0));

        // The held atom rides the teleport (offset 0 → lands on the tweezer).
        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        assert!((scene.atom(atom).unwrap().position - Vec3::new(5.0, 5.0, 0.0)).length() < 0.05);
    }

    #[test]
    fn displace_and_teleport_accumulate_through_playback() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)));
        let mut seq = Sequence::new(5.0);
        seq.move_atom(atom, Vec3::new(2.0, 0.0, 0.0)); // (1,0) -> (3,0)
        seq.place_atom(atom, Vec3::new(10.0, 0.0, 0.0)); // teleport -> (10,0)
        seq.move_atom(atom, Vec3::new(0.0, 5.0, 0.0)); // -> (10,5)

        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p - Vec3::new(10.0, 5.0, 0.0)).length() < 1e-3, "got {p:?}");

        // Midway through the first displace the atom is halfway from (1,0)→(3,0).
        let first = scene.timeline().unwrap().track(TrackId::Atom(atom.into())).unwrap()
            .channel(ChannelKind::Motion)[0].clone();
        scene.seek((first.start + first.duration / 2.0) as f32);
        assert!((scene.atom(atom).unwrap().position - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-3);
    }

    /// Append `seq` and seek to its end.
    fn play_to_end(scene: &mut Scene, seq: &Sequence) {
        scene.append(seq).unwrap();
        scene.seek(scene.timeline_duration());
    }

    #[test]
    fn move_to_after_relative_move_and_teleport() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)));
        let mut seq = Sequence::new(5.0);
        seq.move_tweezer(tw, Vec3::new(4.0, 2.0, 0.0));
        seq.move_tweezer_to(tw, Vec3::new(1.0, 1.0, 0.0), None);
        seq.place_atom(atom, Vec3::new(10.0, 0.0, 0.0));
        seq.move_atom_to(atom, Vec3::new(10.0, 5.0, 0.0), None);

        // Lowered to an ordinary relative move with delta = target − tracked pos.
        let tl = seq.compile(&scene).unwrap();
        match &motion(&tl, TrackId::Trap(tw.into()))[1].kind {
            SegmentKind::Move { delta, .. } => assert!((*delta - Vec3::new(-3.0, -1.0, 0.0)).length() < 1e-6),
            k => panic!("expected a Move, got {k:?}"),
        }

        play_to_end(&mut scene, &seq);
        assert!((scene.trap(tw).unwrap().position - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-3);
        assert!((scene.atom(atom).unwrap().position - Vec3::new(10.0, 5.0, 0.0)).length() < 1e-3);
    }

    #[test]
    fn move_to_after_tweezer_on_and_trap_move_to() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let trap = scene.add_trap(Trap::new(Vec3::new(5.0, 5.0, 0.0), TrapKind::Static));
        let mut seq = Sequence::new(5.0);
        seq.tweezer_on(tw, Vec3::new(3.0, 0.0, 0.0), 0.0);
        seq.move_tweezer_to(tw, Vec3::new(3.0, 4.0, 0.0), None);
        seq.move_trap_to(trap, Vec3::new(0.0, 5.0, 0.0), None);

        play_to_end(&mut scene, &seq);
        assert!((scene.trap(tw).unwrap().position - Vec3::new(3.0, 4.0, 0.0)).length() < 1e-3);
        assert!((scene.trap(trap).unwrap().position - Vec3::new(0.0, 5.0, 0.0)).length() < 1e-3);
    }

    #[test]
    fn move_to_current_position_is_a_zero_move() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::new(2.0, 2.0, 0.0), TrapKind::Dynamic));
        let mut seq = Sequence::new(5.0);
        seq.move_tweezer_to(tw, Vec3::new(2.0, 2.0, 0.0), None);
        // A pinned duration on a zero-length move is fine and holds the lane.
        seq.move_tweezer_to(tw, Vec3::new(2.0, 2.0, 0.0), Some(Profile::constant_jerk_v(5.0).with_duration(1.0)));

        let tl = seq.compile(&scene).unwrap();
        assert!((tl.total_duration - 1.0).abs() < 1e-6);
        play_to_end(&mut scene, &seq);
        assert!((scene.trap(tw).unwrap().position - Vec3::new(2.0, 2.0, 0.0)).length() < 1e-6);
    }

    #[test]
    fn move_to_honours_profile_and_pinned_duration() {
        let scene = {
            let mut s = Scene::new();
            s.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
            s
        };
        let tw = scene.traps().next().unwrap().0;
        let target = Vec3::new(6.0, 8.0, 0.0); // distance 10
        let profile = Profile::constant_jerk_v(2.0);
        let mut seq = Sequence::new(5.0);
        seq.move_tweezer_to(tw, target, Some(profile.clone()));
        let expected = profile.trajectory(10.0).unwrap().duration;
        assert!((seq.compile(&scene).unwrap().total_duration - expected).abs() < 1e-4);

        let mut too_fast = Sequence::new(5.0);
        too_fast.move_tweezer_to(tw, target, Some(profile.with_duration(0.1)));
        assert!(matches!(too_fast.compile(&scene), Err(CompileError::InfeasiblePinnedDuration { .. })));
    }

    #[test]
    fn move_atom_to_while_bound_to_a_tweezer_lands_on_target() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(4.0, 0.0, 0.0));
        // Tracked position includes the carry: own move = target − (4, 0).
        seq.move_atom_to(atom, Vec3::new(4.0, 3.0, 0.0), None);

        play_to_end(&mut scene, &seq);
        assert!((scene.atom(atom).unwrap().position - Vec3::new(4.0, 3.0, 0.0)).length() < 1e-3);
    }

    #[test]
    fn move_atom_to_after_held_tweezer_turns_on_elsewhere() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.wait_all(1.0);
        seq.tweezer_on(tw, Vec3::new(5.0, 0.0, 0.0), 0.0);
        seq.move_atom_to(atom, Vec3::new(5.0, 2.0, 0.0), None);

        play_to_end(&mut scene, &seq);
        assert!((scene.atom(atom).unwrap().position - Vec3::new(5.0, 2.0, 0.0)).length() < 1e-3);
    }

    #[test]
    fn move_tweezer_to_carries_held_atom() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::new(1.0, 0.0, 0.0), TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)));
        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer_to(tw, Vec3::new(1.0, 6.0, 0.0), None);
        seq.unbind(atom);
        seq.move_tweezer_to(tw, Vec3::new(1.0, 0.0, 0.0), None);

        play_to_end(&mut scene, &seq);
        assert!((scene.atom(atom).unwrap().position - Vec3::new(1.0, 6.0, 0.0)).length() < 1e-3);
        assert!((scene.trap(tw).unwrap().position - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-3);
    }

    #[test]
    fn move_atom_to_after_playback_resolved_carry_fails() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let aod = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 1, 1, 2.0, crate::TrapStyle::default()));

        // Smart pickup: who gets grabbed is decided at playback.
        let mut seq = Sequence::new(5.0);
        seq.pickup(tw, 0.5);
        seq.move_tweezer(tw, Vec3::new(3.0, 0.0, 0.0));
        seq.release(tw);
        seq.move_atom_to(atom, Vec3::new(0.0, 2.0, 0.0), None);
        assert!(matches!(seq.compile(&scene), Err(CompileError::UnknownPosition(r)) if r == atom.into()));

        // AOD tone carry is not modelled by the compiler either.
        let mut seq = Sequence::new(5.0);
        seq.aod_turn_on(aod, vec![0.0], vec![0.0]);
        seq.bind_tone(atom, aod, 0, 0);
        seq.move_atom_to(atom, Vec3::new(0.0, 2.0, 0.0), None);
        assert!(matches!(seq.compile(&scene), Err(CompileError::UnknownPosition(_))));

        // The tweezer itself stays resolvable.
        let mut seq = Sequence::new(5.0);
        seq.pickup(tw, 0.5);
        seq.move_tweezer_to(tw, Vec3::new(0.0, 2.0, 0.0), None);
        assert!(seq.compile(&scene).is_ok());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn move_to_roundtrips_json_and_postcard() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.move_tweezer_to(tw, Vec3::new(3.0, 0.0, 0.0), None);
        seq.move_trap_to(tw, Vec3::new(3.0, 1.0, 0.0), Some(Profile::min_jerk(2.0)));
        seq.move_atom_to(atom, Vec3::new(0.0, 4.0, 0.0), Some(Profile::constant_jerk_v(5.0).with_duration(2.0)));

        let from_json = Sequence::from_json(&seq.to_json().unwrap()).unwrap();
        let from_postcard = Sequence::from_postcard(&seq.to_postcard().unwrap()).unwrap();
        let tl = seq.compile(&scene).unwrap();
        for other in [from_json, from_postcard] {
            assert!(matches!(other.instructions[2], Instruction::MoveAtomTo { .. }));
            let tl2 = other.compile(&scene).unwrap();
            assert_eq!(total_motion(&tl), total_motion(&tl2));
            assert!((tl.total_duration - tl2.total_duration).abs() < 1e-6);
        }
    }

    #[test]
    fn compile_set_color() {
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.set_color(atom, crate::Color::RED, Some(0.5));

        let tl = seq.compile(&scene).unwrap();
        let segs = tl.track(TrackId::Atom(atom.into())).unwrap().channel(ChannelKind::Color);
        assert_eq!(segs.len(), 1);
        assert!((segs[0].duration - 0.5).abs() < 0.01);
        match &segs[0].kind {
            SegmentKind::Color { to, .. } => assert_eq!(*to, crate::Color::RED),
            _ => panic!("expected a Color segment"),
        }
    }

    #[test]
    fn compile_multiple_barriers() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(a, Vec3::new(5.0, 0.0, 0.0));
        seq.barrier();
        seq.move_atom(a, Vec3::new(10.0, 0.0, 0.0));
        seq.barrier();
        seq.move_atom(a, Vec3::new(15.0, 0.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        assert_eq!(total_motion(&tl), 3);
        assert_eq!(tl.steps.len(), 3);
    }

    #[test]
    fn carried_atom_inherits_tweezer_displacement() {
        // No snap: the atom keeps its offset and rides the tweezer's moves.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::new(5.0, 0.0, 0.0), TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO)); // -5 offset from the tweezer
        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(5.0, 0.0, 0.0)); // tweezer moves +5
        seq.unbind(atom);
        // Atom started at 0, inherits the +5 displacement → ends at 5 (offset kept).
        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        let end = scene.atom(atom).unwrap().position;
        assert!((end.x - 5.0).abs() < 0.05, "atom ended at {end:?}");
    }

    #[test]
    fn acceleration_limited_move_has_expected_duration() {
        // An acceleration-bounded move collapses to the equivalent peak
        // velocity for its distance; the compiled duration must match.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let mut seq = Sequence::new(5.0);
        seq.move_tweezer_limited(tw, Vec3::new(10.0, 0.0, 0.0), CjBudget::Acceleration(5.0));
        let tl = seq.compile(&scene).unwrap();
        let dur = motion(&tl, TrackId::Trap(tw.into()))[0].duration;
        let v0 = CjBudget::Acceleration(5.0).peak_velocity(10.0);
        // Constant-jerk k = 1.5.
        let expected = 1.5 * 10.0 / v0;
        assert!((dur - f64::from(expected)).abs() < 1e-3, "duration {dur} != expected {expected}");
    }

    #[test]
    fn pickup_offset_preserves_offset_across_moves() {
        // An atom held with a nonzero offset must keep that offset as the
        // tweezer is moved (it is carried rigidly), across multiple moves.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::new(0.5, 0.0, 0.0))); // +0.5 x offset

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(3.0, 0.0, 0.0));
        seq.move_tweezer(tw, Vec3::new(0.0, 2.0, 0.0));

        // Atom starts at (0.5,0,0) and inherits the tweezer's displacements at
        // playback. Tweezer moved (3,0) then (0,2); the atom keeps its +0.5 x
        // offset, ending at (3.5, 2, 0) — not snapped onto the tweezer.
        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        let atom_to = scene.atom(atom).unwrap().position;
        assert!(
            (atom_to - Vec3::new(3.5, 2.0, 0.0)).length() < 0.05,
            "offset not preserved: atom ended at {atom_to:?}"
        );
    }

    #[test]
    fn smart_pickup_grabs_atom_under_tweezer() {
        // `pickup` names no atom: at playback the tweezer grabs whatever sits
        // within `tol` of it, then carries it.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.pickup(tw, 0.1);
        seq.move_tweezer(tw, Vec3::new(4.0, 0.0, 0.0));

        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p - Vec3::new(4.0, 0.0, 0.0)).length() < 0.05, "grabbed atom ended at {p:?}");
    }

    #[test]
    fn smart_pickup_ignores_atom_out_of_tolerance() {
        // An atom outside `tol` is not grabbed, so it stays put.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0))); // 2.0 away

        let mut seq = Sequence::new(5.0);
        seq.pickup(tw, 0.1);
        seq.move_tweezer(tw, Vec3::new(4.0, 0.0, 0.0));

        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p - Vec3::new(2.0, 0.0, 0.0)).length() < 0.05, "atom should not move, was {p:?}");
    }

    #[test]
    fn own_move_and_carry_sum() {
        // A bound atom's own move and the carrier's move compose by summing —
        // the atom's motion is evaluated in the carrier's moving frame.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_atom(atom, Vec3::new(0.0, 3.0, 0.0)); // own motion
        seq.move_tweezer(tw, Vec3::new(4.0, 0.0, 0.0)); // carried displacement

        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p - Vec3::new(4.0, 3.0, 0.0)).length() < 0.05, "own+carry should sum to (4,3), was {p:?}");
    }

    #[test]
    fn rebinding_records_a_conflict() {
        // Binding an already-held atom to a second carrier wins (last-wins) and
        // is surfaced as a conflict for editors to warn on.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let other = scene.add_trap(Trap::new(Vec3::new(5.0, 0.0, 0.0), TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(1.0, 0.0, 0.0)); // advance the cursor between binds
        seq.bind(atom, other);

        scene.append(&seq).unwrap();
        scene.seek(scene.timeline_duration());
        assert!(!scene.binding_conflicts().is_empty(), "re-bind should record a conflict");
    }

    #[test]
    fn compile_empty_sequence() {
        let scene = Scene::new();
        let seq = Sequence::new(5.0);
        let tl = seq.compile(&scene).unwrap();
        assert!(tl.tracks.is_empty() && tl.events.is_empty());
        assert!((tl.total_duration - 0.0).abs() < 1e-9);
    }

    #[test]
    fn spawn_atom_emits_spawn_entry() {
        let scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        let sa = seq.spawn_atom(Atom::new(Vec3::ZERO), None);
        seq.move_atom(sa, Vec3::new(3.0, 0.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        let track = tl.track(TrackId::Atom(AtomRef::Seq(sa))).expect("seq atom track");
        assert!(track.spawn.is_some());
        assert!(!track.channel(ChannelKind::Motion).is_empty());
    }

    #[test]
    fn despawn_scene_owned_lowers_to_hide() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.despawn_atom(a, None);
        let tl = seq.compile(&scene).unwrap();
        let track = tl.track(TrackId::Atom(a.into())).unwrap();
        assert!(track.despawn.is_none(), "scene-owned atoms keep their base entry");
        let flips: Vec<bool> = track.channel(ChannelKind::Visibility).iter().filter_map(|s| s.visibility()).collect();
        assert_eq!(flips, vec![false]);
    }

    #[test]
    fn use_before_spawn_fails() {
        let scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        // Allocate a SeqAtomId but never emit SpawnAtom for it — forge a ref.
        let forged = seq.seq_atoms.insert(());
        seq.move_atom(AtomRef::Seq(forged), Vec3::X);
        let result = seq.compile(&scene);
        assert!(matches!(result.unwrap_err(), CompileError::SeqAtomNotYetSpawned(_)));
    }

    #[test]
    fn spawn_with_fade_emits_opacity_tween() {
        let scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        let sa = seq.spawn_atom(Atom::new(Vec3::ZERO), Some(0.3));
        let tl = seq.compile(&scene).unwrap();
        let segs = tl.track(TrackId::Atom(AtomRef::Seq(sa))).unwrap().channel(ChannelKind::Opacity);
        assert!(
            segs.iter().any(|s| matches!(s.kind, SegmentKind::Opacity { from: 0.0, .. })),
            "spawn with fade should emit opacity 0→target tween"
        );
    }

    #[test]
    fn hide_then_show_toggles_visibility() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.hide_atom(a, None);
        seq.show_atom(a, None);
        let tl = seq.compile(&scene).unwrap();
        let segs = tl.track(TrackId::Atom(a.into())).unwrap().channel(ChannelKind::Visibility);
        let flips: Vec<bool> = segs.iter().filter_map(|s| s.visibility()).collect();
        assert_eq!(flips, vec![false, true]);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn sequence_json_roundtrip_recompiles() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(6.0, 0.0, 0.0));
        seq.unbind(atom);

        let json = seq.to_json().expect("to_json");
        let seq2 = Sequence::from_json(&json).expect("from_json");

        let tl1 = seq.compile(&scene).expect("compile original");
        let tl2 = seq2.compile(&scene).expect("compile reloaded");
        assert_eq!(total_motion(&tl1), total_motion(&tl2));
        assert!((tl1.total_duration - tl2.total_duration).abs() < 1e-4);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn sequence_with_spawns_roundtrips_and_keeps_its_handles() {
        let scene = Scene::new();
        let mut seq = Sequence::new(5.0);
        let first = seq.spawn_atom(Atom::new(Vec3::ZERO), None);
        let second = seq.spawn_atom(Atom::new(Vec3::X), None);
        seq.spawn_trap(Trap::new(Vec3::ZERO, TrapKind::Static), None);

        let from_json = Sequence::from_json(&seq.to_json().expect("to_json")).expect("from_json");
        let from_postcard =
            Sequence::from_postcard(&seq.to_postcard().expect("to_postcard")).expect("from_postcard");

        for mut reloaded in [from_json, from_postcard] {
            // A handle minted before the save still names its atom, and the
            // next spawn gets a fresh one.
            reloaded.move_atom(second, Vec3::new(2.0, 0.0, 0.0));
            let third = reloaded.spawn_atom(Atom::new(Vec3::Y), None);
            assert!(third != first && third != second);
            let tl = reloaded.compile(&scene).expect("compile reloaded");
            assert_eq!(motion(&tl, TrackId::Atom(second.into())).len(), 1);
        }
    }

    #[test]
    fn wait_delays_a_single_entity() {
        // A per-entity wait inserts a gap: the next move starts later, but the
        // entity holds its position through the gap.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(a, Vec3::new(3.0, 0.0, 0.0));
        let after_first = motion(&seq.compile(&scene).unwrap(), TrackId::Atom(a.into()))[0].end();

        seq.wait(a, 2.0);
        seq.move_atom(a, Vec3::new(6.0, 0.0, 0.0));
        let tl = seq.compile(&scene).unwrap();
        let segs = motion(&tl, TrackId::Atom(a.into()));
        assert_eq!(segs.len(), 2);
        assert!((segs[1].start - (after_first + 2.0)).abs() < 1e-5, "wait gap not honoured");
    }

    #[test]
    fn negative_or_nan_wait_is_no_wait() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        for bad in [-1.0, f32::NAN, f32::INFINITY] {
            let mut seq = Sequence::new(5.0);
            seq.move_atom(a, Vec3::new(3.0, 0.0, 0.0));
            seq.wait(a, bad);
            seq.wait_all(bad);
            seq.move_atom(a, Vec3::new(6.0, 0.0, 0.0));
            let tl = seq.compile(&scene).unwrap();
            let segs = motion(&tl, TrackId::Atom(a.into()));
            assert_eq!(segs[1].start, segs[0].end(), "wait({bad}) moved the lane");
            assert!(tl.total_duration.is_finite(), "wait({bad}) poisoned the duration");
        }
    }

    #[test]
    fn wait_all_is_a_timed_barrier() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let b = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(a, Vec3::new(10.0, 0.0, 0.0)); // long move sets the frontier
        seq.move_atom(b, Vec3::new(1.0, 0.0, 0.0)); // short move
        seq.wait_all(1.0);
        seq.move_atom(b, Vec3::new(1.0, 5.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        let a_end = motion(&tl, TrackId::Atom(a.into()))[0].end();
        let b_resume = motion(&tl, TrackId::Atom(b.into()))[1].start;
        assert!((b_resume - (a_end + 1.0)).abs() < 1e-4, "wait_all should sync then dwell 1.0");
    }

    #[test]
    fn partial_barrier_syncs_only_its_members() {
        // a: long move (sets the frontier), b: short, c: untouched by the barrier.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let b = scene.add_atom(Atom::new(Vec3::ZERO));
        let c = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(a, Vec3::new(10.0, 0.0, 0.0));
        seq.move_atom(b, Vec3::new(1.0, 0.0, 0.0));
        seq.move_atom(c, Vec3::new(1.0, 0.0, 0.0));
        seq.barrier_for([a, b]);
        seq.move_atom(b, Vec3::new(0.0, 1.0, 0.0));
        seq.move_atom(c, Vec3::new(0.0, 1.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        let a_end = motion(&tl, TrackId::Atom(a.into()))[0].end();
        let b = motion(&tl, TrackId::Atom(b.into()));
        let c = motion(&tl, TrackId::Atom(c.into()));
        assert!((b[1].start - a_end).abs() < 1e-4, "b should wait for a");
        assert!((c[1].start - c[0].end()).abs() < 1e-4, "c is outside the barrier");
    }

    #[test]
    fn barrier_after_is_one_way() {
        // `a` waits for `b`; `b` keeps flowing at its own cursor.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let b = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.move_atom(b, Vec3::new(10.0, 0.0, 0.0));
        seq.barrier_after([a], [b]);
        seq.move_atom(a, Vec3::new(1.0, 0.0, 0.0));
        seq.move_atom(b, Vec3::new(0.0, 1.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        let b_segs = motion(&tl, TrackId::Atom(b.into()));
        let a_start = motion(&tl, TrackId::Atom(a.into()))[0].start;
        assert!((a_start - b_segs[0].end()).abs() < 1e-4, "a should wait for b");
        assert!(
            (b_segs[1].start - b_segs[0].end()).abs() < 1e-4,
            "the signaller must not be delayed by the barrier"
        );
    }

    #[test]
    fn fixed_duration_move_is_honoured_exactly() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.move_atom_in(a, Vec3::new(7.0, 0.0, 0.0), 2.5);
        let tl = seq.compile(&scene).unwrap();
        let track = tl.track(TrackId::Atom(a.into())).unwrap();
        let seg = &track.channel(ChannelKind::Motion)[0];
        assert!((seg.duration - 2.5).abs() < 1e-5, "fixed move duration {} != 2.5", seg.duration);
        // Still a physical S-curve: midpoint at half the distance (atom from origin).
        assert!((track.motion_at(Vec3::ZERO, seg.start + 1.25).unwrap().x - 3.5).abs() < 1e-3);
    }

    #[test]
    fn sequence_duration_matches_total() {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        // Budget high enough that both pinned 1.0s moves are feasible
        // (move_*_in now budget-checks against the default profile).
        let mut seq = Sequence::new(20.0);
        seq.move_atom_in(a, Vec3::new(4.0, 0.0, 0.0), 1.0);
        seq.wait(a, 0.5);
        seq.move_atom_in(a, Vec3::new(8.0, 0.0, 0.0), 1.0);
        assert!((seq.duration(&scene).unwrap() - 2.5).abs() < 1e-4);
    }

    #[test]
    fn per_shape_budget_duration_is_k_d_over_v() {
        // Each shape's budget-driven duration is exactly k·d/v.
        let d = 8.0;
        let v = 4.0;
        let cases: &[(Profile, f32)] = &[
            (Profile::Linear { v_max: v, duration: None }, 1.0),
            (Profile::constant_jerk_v(v), 1.5),
            (Profile::min_jerk(v), 1.875),
            (Profile::smooth_7(v), 2.1875),
        ];
        for (p, k) in cases {
            let dur = p.trajectory(d).unwrap().duration;
            assert!((dur - k * d / v).abs() < 1e-2, "got {dur} for k={k}");
        }
    }

    #[test]
    fn cj_budget_peak_velocity_matches_old_conversions() {
        let d = 10.0;
        assert!((CjBudget::Velocity(3.0).peak_velocity(d) - 3.0).abs() < 1e-6);
        assert!((CjBudget::Acceleration(5.0).peak_velocity(d) - (3.0 * 5.0 * d / 8.0).sqrt()).abs() < 1e-4);
        assert!((CjBudget::Jerk(2.0).peak_velocity(d) - (9.0 * 2.0 * d * d / 32.0).cbrt()).abs() < 1e-4);
    }

    #[test]
    fn pinned_too_fast_is_infeasible() {
        // A short pin that demands a velocity above the budget is rejected for
        // every shape.
        let d = 100.0;
        let profiles = [
            Profile::Linear { v_max: 5.0, duration: Some(0.1) },
            Profile::ConstantJerk { budget: CjBudget::Velocity(5.0), duration: Some(0.1) },
            Profile::ConstantJerk { budget: CjBudget::Acceleration(5.0), duration: Some(0.1) },
            Profile::ConstantJerk { budget: CjBudget::Jerk(5.0), duration: Some(0.1) },
            Profile::min_jerk(5.0).with_duration(0.1),
        ];
        for p in profiles {
            assert!(
                matches!(p.trajectory(d), Err(CompileError::InfeasiblePinnedDuration { .. })),
                "expected infeasible for {p:?}",
            );
        }
    }

    #[test]
    fn pinned_just_above_limit_is_feasible() {
        // A duration just slower than the budget allows must compile.
        let d = 10.0;
        let v = 5.0;
        // Constant-jerk budget-driven duration is 1.5·d/v; pin just above it.
        let feasible = 1.5 * d / v + 0.01;
        let p = Profile::constant_jerk_v(v).with_duration(feasible);
        let cm = p.trajectory(d).unwrap();
        assert!((cm.duration - feasible).abs() < 1e-5);
    }

    #[test]
    fn default_profile_move_uses_constant_jerk_k() {
        // Sequence::new(5.0) gives a constant-jerk default at v=5; a plain move
        // of distance d compiles to duration 1.5·d/5.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        let d = 10.0;
        seq.move_atom(a, Vec3::new(d, 0.0, 0.0));
        let tl = seq.compile(&scene).unwrap();
        let dur = motion(&tl, TrackId::Atom(a.into()))[0].duration;
        assert!((dur - f64::from(1.5 * d / 5.0)).abs() < 1e-3, "got {dur}");
    }

    #[test]
    fn budget_driven_cj_matches_from_max_velocity() {
        // Regression: a budget-driven constant-jerk move samples identically to
        // the old from_max_velocity path (same physical S-curve).
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        let d = 10.0;
        seq.move_atom_v(a, Vec3::new(d, 0.0, 0.0), 5.0);
        let tl = seq.compile(&scene).unwrap();
        let track = tl.track(TrackId::Atom(a.into())).unwrap();
        let seg = &track.channel(ChannelKind::Motion)[0];
        let expected = ConstantJerkParams::from_max_velocity(d, 5.0);
        for &frac in &[0.0f32, 0.25, 0.5, 0.75, 1.0] {
            let t = seg.start + f64::from(frac) * seg.duration;
            let got = track.motion_at(Vec3::ZERO, t).unwrap().x;
            assert!((got - expected.eval_frac(frac)).abs() < 1e-3, "frac {frac}: {got}");
        }
    }

    #[test]
    fn show_after_fade_hide_restores_opacity() {
        // Fading out then plainly showing must leave the atom actually visible:
        // the no-fade show asserts full opacity, so it isn't stuck at the 0 the
        // hide ramp held.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.hide_atom(a, Some(0.5));
        seq.show_atom(a, None);
        let tl = seq.compile(&scene).unwrap();
        scene.append_timeline(tl);
        scene.advance(10.0);
        let atom = scene.atom(a).unwrap();
        assert!(atom.visible, "atom should be visible after a no-fade show");
        assert!(
            atom.style.opacity.unwrap_or(1.0) > 0.5,
            "opacity should be restored, not held at 0 from the hide fade"
        );
    }

    #[test]
    fn animate_replaces_in_flight_tween() {
        // A channel is single-valued: a second tween at the same cursor replaces
        // the first rather than overlapping it.
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        scene.animate_atom_opacity(a, 0.0, crate::Transition::new(2.0, Easing::Linear));
        scene.animate_atom_opacity(a, 1.0, crate::Transition::new(2.0, Easing::Linear));
        let segs = scene
            .track(TrackId::Atom(AtomRef::Scene(a)))
            .unwrap()
            .channel(ChannelKind::Opacity);
        assert_eq!(segs.len(), 1, "second tween should replace the first");
        match &segs[0].kind {
            SegmentKind::Opacity { to, .. } => assert_eq!(*to, 1.0),
            _ => panic!("expected an Opacity segment"),
        }
    }

    #[test]
    fn aod_turn_on_sweep_off_through_playback() {
        let mut scene = Scene::new();
        let id = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 2, 1, 2.0, crate::TrapStyle::default()));
        scene.edit_aod(id, |a| a.enabled = false); // base off

        let mut seq = Sequence::new(5.0);
        seq.aod_turn_on(id, vec![0.0, 2.0], vec![0.0]);
        seq.aod_sweep_x(id, vec![1.0, -1.0], 2.0); // [0,2] → [1,1]
        seq.aod_turn_off(id);
        scene.append(&seq).unwrap();

        // At the turn-on (sweep frac 0): on with the given tones.
        scene.seek(0.0);
        assert!(scene.aod(id).unwrap().enabled);
        assert_eq!(scene.aod(id).unwrap().x_tones, vec![0.0, 2.0]);
        // Midway through the sweep (progress 0.5): tones halfway to their deltas.
        scene.seek(1.0);
        let xs = &scene.aod(id).unwrap().x_tones;
        assert!((xs[0] - 0.5).abs() < 1e-3 && (xs[1] - 1.5).abs() < 1e-3, "{xs:?}");
        // At the end: the turn-off has fired.
        scene.seek(scene.timeline_duration());
        assert!(!scene.aod(id).unwrap().enabled);
    }

    #[test]
    fn wait_all_barrier_includes_aod_frontier() {
        // A timed barrier must sync to the AOD lane too: an atom move after a
        // `wait_all` that follows a 2s AOD sweep starts no earlier than the
        // sweep's end (regression — `wait_all`/`barrier` ignored the AOD cursor).
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 2, 1, 2.0, crate::TrapStyle::default()));
        let atom = scene.add_atom(Atom::new(Vec3::new(5.0, 0.0, 0.0)));

        let mut seq = Sequence::new(5.0);
        seq.aod_turn_on(aod, vec![0.0, 2.0], vec![0.0]);
        seq.aod_sweep_x(aod, vec![1.0, -1.0], 2.0); // occupies [0, 2] on the AOD lane
        seq.wait_all(0.0); // barrier: everything (incl. AOD) syncs to the frontier
        seq.move_atom(atom, Vec3::new(1.0, 0.0, 0.0));

        let tl = seq.compile(&scene).unwrap();
        let m = motion(&tl, TrackId::Atom(atom.into()));
        assert!(!m.is_empty(), "atom move not compiled");
        assert!(m[0].start >= 2.0 - 1e-3, "atom move started at {}, before AOD sweep end", m[0].start);
    }

    #[test]
    fn carry_excludes_teleport_landing_exactly_on_drop() {
        // A repositioning teleport scheduled at the *same instant* as the drop must
        // not be inherited (release happens before the reposition) — the exact
        // boundary rule that replaced the old `end - 1e-4` epsilon. Here the move
        // and the drop both land at the move's end, and the teleport is at that
        // same instant: the atom keeps only the move, not the jump.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(2.0, 0.0, 0.0)); // +2 while held
        seq.unbind(atom);
        seq.teleport_tweezer(tw, Vec3::new(99.0, 0.0, 0.0)); // same instant as the drop
        scene.append(&seq).unwrap();

        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p.x - 2.0).abs() < 0.05, "atom should keep only +2, got {p:?}");
    }

    #[test]
    fn move_trap_carries_held_atom() {
        // `move_trap` and `move_tweezer` must compile the same way: a bound atom
        // rides the move, and its Drop lands after the move, not at bind time,
        // so the trap's move back after the unbind leaves the atom in place.
        let mut scene = Scene::new();
        let trap = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, trap);
        seq.move_trap(trap, Vec3::new(2.0, 0.0, 0.0));
        seq.unbind(atom);
        seq.move_trap(trap, Vec3::new(-2.0, 0.0, 0.0)); // released: the atom stays
        scene.append(&seq).unwrap();

        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p.x - 2.0).abs() < 0.05, "atom should ride the trap to x=2, got {p:?}");
    }

    #[test]
    fn move_trap_path_carries_held_atom() {
        let mut scene = Scene::new();
        let trap = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));

        let mut seq = Sequence::new(5.0);
        seq.bind(atom, trap);
        seq.move_trap_path(trap, vec![Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 0.0)]);
        seq.unbind(atom);
        seq.move_trap(trap, Vec3::new(-2.0, -3.0, 0.0)); // released: the atom stays
        scene.append(&seq).unwrap();

        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p - Vec3::new(2.0, 3.0, 0.0)).length() < 0.05, "atom should end at (2,3), got {p:?}");
    }

    #[test]
    fn carry_when_tweezer_turned_on_at_pickup() {
        // The tweezer is turned on (teleported to (5,5)) at the same instant as the
        // pickup. The grab point is the turned-on position, so the atom keeps its
        // offset from there — it must NOT inherit the turn-on teleport as a jump.
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO)); // offset (-5,-5) from the turned-on tweezer

        let mut seq = Sequence::new(5.0);
        seq.tweezer_on(tw, Vec3::new(5.0, 5.0, 0.0), 0.0); // placed at (5,5), t=0
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(1.0, 0.0, 0.0)); // tweezer → (6,5)
        seq.unbind(atom);
        scene.append(&seq).unwrap();

        scene.seek(scene.timeline_duration());
        // Grab at (5,5), tweezer moves +1x → atom inherits only +1x, ending at (1,0)
        // (keeping its -5,-5 offset) — not jumping to (6,5).
        let p = scene.atom(atom).unwrap().position;
        assert!((p - Vec3::new(1.0, 0.0, 0.0)).length() < 0.05, "atom should keep offset, got {p:?}");
    }

    #[test]
    fn aod_carry_when_tones_defined_at_pickup() {
        // The AOD is off with no tones at the base; `aod_turn_on` *defines* the
        // tone positions at the same instant as the pickup. The grab anchor must
        // sample the turned-on tones (at the pickup), not the pre-turn-on empty
        // state — otherwise the carrier point is wrong/None and the atom doesn't
        // follow the sweep.
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::new(Vec3::ZERO, vec![], vec![], crate::TrapStyle::default()));
        scene.edit_aod(aod, |a| a.enabled = false);
        let atom = scene.add_atom(Atom::new(Vec3::ZERO)); // grabbed on tone (0,0)

        let mut seq = Sequence::new(5.0);
        seq.aod_turn_on(aod, vec![0.0], vec![0.0]); // tones come into existence here
        seq.bind_tone(atom, aod, 0, 0);
        seq.aod_sweep_x(aod, vec![3.0], 1.0);
        seq.unbind(atom);
        scene.append(&seq).unwrap();

        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p.x - 3.0).abs() < 0.05 && p.y.abs() < 0.05, "atom should ride the swept tone to +3, got {p:?}");
    }

    #[test]
    fn aod_pickup_cycles_match_bind_and_seek_fast() {
        // K pickup/sweep/release cycles on a 10×10 grid. Smart pickup must carry
        // exactly like explicit per-tone binds, and a seek must stay cheap as K
        // grows (a slow smart-capture scan costs seconds here, not milliseconds).
        fn build(k: usize, smart: bool) -> (Scene, Vec<crate::AtomId>) {
            let n = 10;
            let mut scene = Scene::new();
            let atoms: Vec<_> = (0..n * n)
                .map(|i| scene.add_atom(Atom::new(Vec3::new(3.0 * (i / n) as f32, 3.0 * (i % n) as f32, 0.0))))
                .collect();
            let aod = scene.add_aod(crate::Aod::new(Vec3::ZERO, vec![], vec![], crate::TrapStyle::default()));
            scene.edit_aod(aod, |a| a.enabled = false);
            let mut seq = Sequence::new(5.0);
            let mut off = 0.0;
            for c in 0..k {
                let dx = if c % 2 == 0 { 1.5 } else { -1.5 };
                let xs = (0..n).map(|i| 3.0 * i as f32 + off).collect();
                seq.aod_turn_on(aod, xs, (0..n).map(|j| 3.0 * j as f32).collect()).barrier();
                if smart {
                    seq.aod_pickup(aod, 0.5);
                } else {
                    for (i, &a) in atoms.iter().enumerate() {
                        seq.bind_tone(a, aod, i / n, i % n);
                    }
                }
                seq.barrier().aod_sweep_x(aod, vec![dx; n], 0.2).barrier();
                seq.aod_release(aod).aod_turn_off(aod).barrier();
                off += dx;
            }
            scene.append(&seq).unwrap();
            (scene, atoms)
        }
        let (mut smart, atoms) = build(20, true);
        let (mut bound, _) = build(20, false);
        let end = smart.timeline_duration();
        let mut moved = false;
        for f in [0.1, 0.33, 0.52, 0.77, 1.0] {
            smart.seek(f * end);
            bound.seek(f * end);
            moved |= smart.atom(atoms[0]).unwrap().position.x.abs() > 0.1;
            for &a in &atoms {
                let (p, q) = (smart.atom(a).unwrap().position, bound.atom(a).unwrap().position);
                assert!((p - q).length() < 1e-4, "t={}: pickup {p:?} vs bind {q:?}", f * end);
            }
        }
        assert!(moved, "the atoms should have been carried at some sample");
        let t0 = std::time::Instant::now();
        smart.seek(0.9 * end);
        assert!(t0.elapsed().as_secs_f32() < 1.0, "seek took {:?}", t0.elapsed());
    }

    #[test]
    fn aod_carry_rides_a_sweep() {
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 2, 1, 2.0, crate::TrapStyle::default()));
        let atom = scene.add_atom(Atom::new(Vec3::new(0.0, 0.0, 0.0))); // sits on tone (0,0)
        let mut seq = Sequence::new(5.0);
        seq.bind_tone(atom, aod, 0, 0);
        seq.aod_sweep_x(aod, vec![3.0, 0.0], 1.0); // tone 0 moves +3, tone 1 still
        seq.unbind(atom);
        scene.append(&seq).unwrap();

        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p.x - 3.0).abs() < 0.05 && p.y.abs() < 0.05, "carried atom rides tone 0 by +3, got {p:?}");
    }

    #[test]
    fn aod_unbind_drops_before_reuse() {
        // Reusing an AOD for a second carry must not drag an atom dropped in the
        // first: the sweep has to advance the bound atom's cursor so its Unbind
        // lands *after* the sweep. Without that, the Drop collapses onto the
        // Pickup, the atom is never released, and the second turn-on/sweep yanks
        // it along (the GHZ demo's vanishing ancillas).
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 1, 1, 1.0, crate::TrapStyle::default()));
        scene.edit_aod(aod, |a| a.enabled = false);
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        // First carry: pick the atom up, sweep +2, drop it.
        seq.aod_turn_on(aod, vec![0.0], vec![0.0]);
        seq.bind_tone(atom, aod, 0, 0);
        seq.aod_sweep_x(aod, vec![2.0], 1.0);
        seq.unbind(atom);
        seq.aod_turn_off(aod);
        // Second carry on the same AOD, atom no longer bound: it must stay put.
        seq.aod_turn_on(aod, vec![5.0], vec![0.0]);
        seq.aod_sweep_x(aod, vec![3.0], 1.0);
        seq.aod_turn_off(aod);
        scene.append(&seq).unwrap();

        scene.seek(scene.timeline_duration());
        let p = scene.atom(atom).unwrap().position;
        assert!((p.x - 2.0).abs() < 0.05, "dropped atom stays at its first-carry end, got {p:?}");
    }

    #[test]
    fn tweezer_on_teleports_and_off_disables() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(crate::Trap::new(Vec3::ZERO, crate::TrapKind::Dynamic));
        let mut seq = Sequence::new(5.0);
        seq.tweezer_on(tw, Vec3::new(5.0, 0.0, 0.0), 1.0); // fade in over 1s, cursor → 1
        seq.tweezer_off(tw, 0.0); // off at t=1
        scene.append(&seq).unwrap();

        scene.seek(0.0);
        let t0 = scene.trap(tw).unwrap();
        assert!(t0.visible && (t0.position.x - 5.0).abs() < 1e-4, "on + teleported, got {:?}", t0.position);
        scene.seek(1.5);
        assert!(!scene.trap(tw).unwrap().visible, "off after turn-off");
    }

    #[test]
    fn aod_carry_stays_glued_mid_sweep() {
        // Not just the endpoints: a bound atom must track its tone *throughout*
        // the sweep, which only holds if both use the same progress curve.
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 1, 1, 1.0, crate::TrapStyle::default()));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.bind_tone(atom, aod, 0, 0);
        seq.aod_sweep_x(aod, vec![4.0], 2.0);
        scene.append(&seq).unwrap();

        for t in [0.3, 1.0, 1.6] {
            scene.seek(t);
            let atom_x = scene.atom(atom).unwrap().position.x;
            let tone_x = scene.aod_state_at(aod, t).unwrap().x_tones[0];
            assert!((atom_x - tone_x).abs() < 1e-3, "t={t}: atom {atom_x} vs tone {tone_x}");
        }
    }

    #[test]
    fn aod_sweep_honours_chosen_profile_and_carry_follows() {
        // A linear sweep is at exactly half-displacement at half-time (unlike the
        // S-curve), and the carried atom must match it there.
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 1, 1, 1.0, crate::TrapStyle::default()));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.bind_tone(atom, aod, 0, 0);
        seq.aod_sweep_x_with_profile(aod, vec![4.0], 2.0, Curve::Linear);
        scene.append(&seq).unwrap();

        scene.seek(1.0); // mid-sweep
        let tone_x = scene.aod_state_at(aod, 1.0).unwrap().x_tones[0];
        assert!((tone_x - 2.0).abs() < 1e-3, "linear → half displacement at half time, got {tone_x}");
        assert!((scene.atom(atom).unwrap().position.x - tone_x).abs() < 1e-3, "carry follows linear tone");
    }

    #[test]
    fn simultaneous_aod_pickups_match_bind() {
        // Two AODs capture at the same instant (the second reuses the first's
        // position sample) and then sweep apart; smart pickup must carry exactly
        // like explicit binds through several cycles.
        fn build(smart: bool) -> (Scene, Vec<crate::AtomId>) {
            let mut scene = Scene::new();
            let mut atoms = Vec::new();
            let mut aods = Vec::new();
            for a in 0..2 {
                let ox = 20.0 * a as f32;
                for i in 0..3 {
                    for j in 0..3 {
                        atoms.push(scene.add_atom(Atom::new(Vec3::new(ox + 3.0 * i as f32, 3.0 * j as f32, 0.0))));
                    }
                }
                let aod = scene.add_aod(crate::Aod::new(Vec3::new(ox, 0.0, 0.0), vec![], vec![], crate::TrapStyle::default()));
                scene.edit_aod(aod, |a| a.enabled = false);
                aods.push(aod);
            }
            let mut seq = Sequence::new(5.0);
            let mut off = 0.0;
            for c in 0..4 {
                let d = if c % 2 == 0 { 1.5 } else { -1.5 };
                // The second AOD sweeps diagonally, so its atoms sit `off` higher too.
                for (a, &aod) in aods.iter().enumerate() {
                    let yoff = if a == 1 { off } else { 0.0 };
                    seq.aod_turn_on(aod, (0..3).map(|i| 3.0 * i as f32 + off).collect(), (0..3).map(|j| 3.0 * j as f32 + yoff).collect());
                }
                seq.barrier();
                for (a, &aod) in aods.iter().enumerate() {
                    if smart {
                        seq.aod_pickup(aod, 0.5);
                    } else {
                        for k in 0..9 {
                            seq.bind_tone(atoms[9 * a + k], aod, k / 3, k % 3);
                        }
                    }
                }
                seq.barrier();
                seq.aod_sweep_x(aods[0], vec![d; 3], 0.2).aod_sweep(aods[1], vec![d; 3], vec![d; 3], 0.2);
                seq.barrier();
                for &aod in &aods {
                    seq.aod_release(aod).aod_turn_off(aod);
                }
                seq.barrier();
                off += d;
            }
            scene.append(&seq).unwrap();
            (scene, atoms)
        }
        let (mut smart, atoms) = build(true);
        let (mut bound, _) = build(false);
        let end = smart.timeline_duration();
        let mut moved = false;
        for f in [0.2, 0.4, 0.55, 0.8, 1.0] {
            smart.seek(f * end);
            bound.seek(f * end);
            moved |= smart.atom(atoms[9]).unwrap().position.y.abs() > 0.1;
            for &a in &atoms {
                let (p, q) = (smart.atom(a).unwrap().position, bound.atom(a).unwrap().position);
                assert!((p - q).length() < 1e-4, "t={}: pickup {p:?} vs bind {q:?}", f * end);
            }
        }
        assert!(moved, "the second AOD's atoms should have been carried diagonally");
    }

    #[test]
    fn aod_diagonal_sweep_is_one_straight_move() {
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::new(Vec3::ZERO, vec![], vec![], crate::TrapStyle::default()));
        scene.edit_aod(aod, |a| a.enabled = false);
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.aod_turn_on(aod, vec![0.0], vec![0.0]).aod_pickup(aod, 0.5);
        seq.aod_sweep_with_profile(aod, vec![4.0], vec![2.0], 1.0, Curve::min_jerk());
        seq.aod_release(aod);
        assert!((seq.duration(&scene).unwrap() - 1.0).abs() < 1e-6, "both axes share one duration");
        scene.append(&seq).unwrap();
        // The carried atom stays on the line y = x/2 throughout.
        for t in [0.25, 0.5, 0.75, 1.0] {
            scene.seek(t);
            let p = scene.atom(atom).unwrap().position;
            assert!((p.y - 0.5 * p.x).abs() < 1e-4, "t={t}: off the diagonal at {p:?}");
        }
        assert!((scene.atom(atom).unwrap().position - Vec3::new(4.0, 2.0, 0.0)).length() < 1e-4);
    }

    #[test]
    fn aod_sweep_with_wrong_count_fails_compile() {
        let mut scene = Scene::new();
        let id = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 3, 2, 1.0, crate::TrapStyle::default()));
        scene.edit_aod(id, |a| a.enabled = false);

        let mut seq = Sequence::new(5.0);
        seq.aod_turn_on(id, vec![0.0, 1.0, 2.0], vec![0.0, 1.0]);
        seq.aod_sweep_y(id, vec![0.1, 0.2, 0.3], 1.0); // 3 ≠ 2 y-tones
        assert!(matches!(seq.compile(&scene), Err(CompileError::Aod(_))));
    }

    #[test]
    fn sequence_animates_shape_color_and_opacity() {
        use crate::{Color, Shape, ShapeStyle, Stroke};
        let mut scene = Scene::new();
        let mut style = ShapeStyle::filled(Color::BLUE.with_alpha(0.3));
        style.stroke = Some(Stroke::new(Color::BLUE, 0.1));
        let zone = scene.add_shape(Shape::rect(Vec3::ZERO, Vec3::ONE, style));
        let mut seq = Sequence::new(1.0);
        seq.set_shape_color(zone, Color::RED, Some(2.0))
            .set_shape_opacity(zone, 0.0, Some(2.0));
        scene.append(&seq).unwrap();

        scene.seek(1.0);
        let mid = scene.shape(zone).unwrap().style.clone();
        assert!(mid.fill.unwrap().r > Color::BLUE.r && mid.fill.unwrap().r < Color::RED.r);
        // Each part keeps its own alpha.
        assert!((mid.fill.unwrap().a - 0.3).abs() < 1e-6);
        assert!((mid.stroke.unwrap().color.a - 1.0).abs() < 1e-6);
        // Colour runs first, then the opacity fade.
        assert_eq!(mid.opacity, 1.0);

        scene.seek(3.0);
        let late = scene.shape(zone).unwrap().style.clone();
        assert_eq!(late.fill.unwrap().with_alpha(1.0), Color::RED);
        assert!((late.opacity - 0.5).abs() < 1e-6);

        // Seeking back restores the authored colours.
        scene.seek(0.0);
        assert_eq!(scene.shape(zone).unwrap().style.fill, Some(Color::BLUE.with_alpha(0.3)));
    }

    #[test]
    fn shape_color_starts_each_part_from_its_own_colour() {
        use crate::{Color, Shape, ShapeStyle, Stroke};
        let mut scene = Scene::new();
        let mut style = ShapeStyle::filled(Color::BLUE);
        style.stroke = Some(Stroke::new(Color::WHITE, 0.1));
        let zone = scene.add_shape(Shape::rect(Vec3::ZERO, Vec3::ONE, style));
        let mut seq = Sequence::new(1.0);
        seq.set_shape_color(zone, Color::RED, Some(2.0));
        scene.append(&seq).unwrap();

        scene.seek(0.0);
        assert_eq!(scene.shape(zone).unwrap().style.stroke.unwrap().color, Color::WHITE);
        scene.seek(1.0);
        let mid = scene.shape(zone).unwrap().style.clone();
        assert_eq!(mid.fill.unwrap(), Color::BLUE.lerp(Color::RED, 0.5));
        assert_eq!(mid.stroke.unwrap().color, Color::WHITE.lerp(Color::RED, 0.5));
    }

    #[test]
    fn shape_edits_after_append_survive_a_seek() {
        use crate::{Color, Shape, ShapeStyle, Stroke};
        let mut scene = Scene::new();
        let mut style = ShapeStyle::filled(Color::BLUE);
        style.stroke = Some(Stroke::new(Color::WHITE, 0.1));
        let plain = scene.add_shape(Shape::rect(Vec3::ZERO, Vec3::ONE, style.clone()));
        let animated = scene.add_shape(Shape::rect(Vec3::ZERO, Vec3::ONE, style));
        let mut seq = Sequence::new(1.0);
        seq.set_shape_opacity(plain, 0.5, Some(1.0)).set_shape_color(animated, Color::RED, Some(1.0));
        scene.append(&seq).unwrap();

        for id in [plain, animated] {
            scene.set_shape_fill(id, Some(Color::GREEN));
            let mut stroke = scene.shape(id).unwrap().style.stroke.unwrap();
            stroke.dash = Some(crate::DashPattern::new(0.2, 0.1));
            scene.set_shape_stroke(id, Some(stroke));
        }
        scene.seek(0.25);
        let plain = scene.shape(plain).unwrap().style.clone();
        assert_eq!(plain.fill, Some(Color::GREEN));
        assert_eq!(plain.stroke.unwrap().dash, Some(crate::DashPattern::new(0.2, 0.1)));
        // The timeline owns an animated shape's colour, but not its dash.
        assert_eq!(scene.shape(animated).unwrap().style.stroke.unwrap().dash, Some(crate::DashPattern::new(0.2, 0.1)));
    }
}
