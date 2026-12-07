// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Interactive editing of the active timeline — the operations a Gantt editor
//! drives by dragging bars or adding actions.
//!
//! Each edit keeps the per-channel invariant (segments disjoint in time): an
//! edit that would overlap another segment in the same channel is rejected and
//! the timeline is left unchanged. Successful edits re-derive the displayed
//! frame, so the change is visible immediately.

use super::Scene;
use crate::timeline::{overlaps, ChannelKind, Segment, SegmentKind, Timeline, TrackId};

impl Scene {
    /// Mutable access to the active timeline. After editing its segments
    /// directly, call [`reapply_timeline`](Self::reapply_timeline) to refresh
    /// the displayed frame. Prefer the checked helpers below for single edits.
    pub fn timeline_mut(&mut self) -> Option<&mut Timeline> {
        self.playhead.as_mut().map(|pb| &mut pb.timeline)
    }

    /// Re-derive the displayed frame from the (possibly edited) timeline,
    /// keeping the cursor where it is.
    pub fn reapply_timeline(&mut self) {
        let t = self.cursor();
        self.seek(t);
    }

    /// Move the `index`-th segment of a channel to a new start time. Rejected
    /// (returns `false`) if it would overlap another segment in that channel.
    pub fn retime_segment(
        &mut self,
        owner: TrackId,
        channel: ChannelKind,
        index: usize,
        new_start: f32,
    ) -> bool {
        let new_start = f64::from(new_start.max(0.0));
        let Some(segs) = self.channel_mut(owner, channel) else { return false };
        if index >= segs.len() || overlaps(segs, new_start, new_start + segs[index].duration, Some(index))
        {
            return false;
        }
        segs[index].start = new_start;
        segs.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.finish_edit();
        true
    }

    /// Change the `index`-th segment's duration. Rejected if it would overlap a
    /// later segment in the channel. A move's profile is refit to the new
    /// duration so it stays a physical curve.
    pub fn resize_segment(
        &mut self,
        owner: TrackId,
        channel: ChannelKind,
        index: usize,
        new_duration: f32,
    ) -> bool {
        let new_duration = f64::from(new_duration.max(0.0));
        let Some(segs) = self.channel_mut(owner, channel) else { return false };
        if index >= segs.len() {
            return false;
        }
        let start = segs[index].start;
        if overlaps(segs, start, start + new_duration, Some(index)) {
            return false;
        }
        segs[index].duration = new_duration;
        if let SegmentKind::Move { delta, profile } = &mut segs[index].kind {
            // Refit, not stretch, so the curve stays physical.
            *profile = profile.curve().to_motion_profile(delta.length(), new_duration as f32);
        }
        self.finish_edit();
        true
    }

    /// Insert a segment into a channel, rejecting within-channel overlap. The
    /// authoring entry point an action palette calls.
    pub fn add_segment(&mut self, owner: TrackId, channel: ChannelKind, seg: Segment) -> bool {
        let Some(tl) = self.timeline_mut() else { return false };
        if tl.insert(owner, channel, seg).is_err() {
            return false;
        }
        self.reapply_timeline();
        true
    }

    /// Replace the `index`-th segment of a channel wholesale — the property
    /// editor's write-back after changing a segment's fields. Rejected if the
    /// new segment would overlap a different one in the channel.
    pub fn replace_segment(
        &mut self,
        owner: TrackId,
        channel: ChannelKind,
        index: usize,
        seg: Segment,
    ) -> bool {
        let Some(segs) = self.channel_mut(owner, channel) else { return false };
        if index >= segs.len() || overlaps(segs, seg.start, seg.end(), Some(index)) {
            return false;
        }
        segs[index] = seg;
        segs.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.finish_edit();
        true
    }

    /// Remove the `index`-th segment of a channel. No-op if out of range.
    pub fn remove_segment(&mut self, owner: TrackId, channel: ChannelKind, index: usize) -> bool {
        let Some(segs) = self.channel_mut(owner, channel) else { return false };
        if index >= segs.len() {
            return false;
        }
        segs.remove(index);
        self.finish_edit();
        true
    }

    fn channel_mut(&mut self, owner: TrackId, channel: ChannelKind) -> Option<&mut Vec<Segment>> {
        self.playhead.as_mut()?.timeline.tracks.get_mut(&owner)?.channels.get_mut(&channel)
    }

    // Recompute the total duration and re-derive the frame after an edit.
    fn finish_edit(&mut self) {
        if let Some(pb) = self.playhead.as_mut() {
            pb.timeline.recompute_duration();
        }
        self.reapply_timeline();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{ConstantJerkParams, MotionProfile};
    use crate::{Atom, AtomRef};
    use glam::Vec3;

    // `dx` is the relative displacement (the atom under test starts at origin,
    // so for the first segment the delta equals the absolute target).
    fn move_seg(start: f64, duration: f64, dx: f32) -> Segment {
        Segment {
            start,
            duration,
            kind: SegmentKind::Move {
                delta: Vec3::new(dx, 0.0, 0.0),
                profile: MotionProfile::ConstantJerk(ConstantJerkParams::from_duration(dx.abs(), duration as f32)),
            },
        }
    }

    // Absolute position of the motion channel at `t` (test atom starts at origin).
    fn pos_at(scene: &Scene, owner: TrackId, t: f64) -> Vec3 {
        scene.timeline().unwrap().track(owner).unwrap().motion_at(Vec3::ZERO, t).unwrap()
    }

    fn played_scene() -> (Scene, TrackId) {
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(Vec3::ZERO));
        let owner = TrackId::Atom(AtomRef::Scene(a));
        let mut tl = Timeline::new();
        tl.insert(owner, ChannelKind::Motion, move_seg(0.0, 1.0, 4.0)).unwrap();
        tl.insert(owner, ChannelKind::Motion, move_seg(2.0, 1.0, 8.0)).unwrap();
        scene.append_timeline(tl);
        (scene, owner)
    }

    #[test]
    fn retime_respects_overlap() {
        let (mut scene, owner) = played_scene();
        // Move the first segment into the gap — fine.
        assert!(scene.retime_segment(owner, ChannelKind::Motion, 0, 0.5));
        // Pushing it to [1.5, 2.5) would overlap the second at [2, 3) — rejected.
        assert!(!scene.retime_segment(owner, ChannelKind::Motion, 0, 1.5));
        // The rejected edit left the segment where it was.
        let segs = scene.timeline().unwrap().track(owner).unwrap().channel(ChannelKind::Motion);
        assert!((segs[0].start - 0.5).abs() < 1e-6);
    }

    #[test]
    fn resize_refits_profile_and_checks_overlap() {
        let (mut scene, owner) = played_scene();
        // Growing the first to duration 2.5 would reach into the second — rejected.
        assert!(!scene.resize_segment(owner, ChannelKind::Motion, 0, 2.5));
        // Shrinking to 0.5 is fine, and the move still reaches its endpoint.
        assert!(scene.resize_segment(owner, ChannelKind::Motion, 0, 0.5));
        let seg = scene.timeline().unwrap().track(owner).unwrap().channel(ChannelKind::Motion)[0].clone();
        assert!((seg.duration - 0.5).abs() < 1e-6);
        assert_eq!(pos_at(&scene, owner, 0.5), Vec3::new(4.0, 0.0, 0.0));
    }

    #[test]
    fn add_segment_rejects_overlap() {
        let (mut scene, owner) = played_scene();
        // Disjoint insert in the gap — ok.
        assert!(scene.add_segment(owner, ChannelKind::Color, color_seg(1.0, 0.5)));
        // Overlapping the first motion segment — rejected.
        assert!(!scene.add_segment(owner, ChannelKind::Motion, move_seg(0.5, 1.0, 2.0)));
    }

    fn color_seg(start: f64, duration: f64) -> Segment {
        use crate::{Color, Easing};
        Segment {
            start,
            duration,
            kind: SegmentKind::Color { from: Color::WHITE, to: Color::RED, easing: Easing::Linear },
        }
    }

    #[test]
    fn replace_and_remove_segment() {
        let (mut scene, owner) = played_scene();
        // Replace the first move with one reaching a new endpoint.
        assert!(scene.replace_segment(owner, ChannelKind::Motion, 0, move_seg(0.0, 1.0, 5.0)));
        assert_eq!(pos_at(&scene, owner, 1.0), Vec3::new(5.0, 0.0, 0.0));
        // A replacement that overlaps the second segment is rejected.
        assert!(!scene.replace_segment(owner, ChannelKind::Motion, 0, move_seg(0.0, 3.0, 5.0)));
        // Remove drops it; the other segment remains.
        assert!(scene.remove_segment(owner, ChannelKind::Motion, 0));
        assert_eq!(scene.timeline().unwrap().track(owner).unwrap().channel(ChannelKind::Motion).len(), 1);
    }
}
