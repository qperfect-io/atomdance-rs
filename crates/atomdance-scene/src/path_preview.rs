// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Move-path previews: a dashed line along the route an entity is travelling.
//!
//! The paths are read off the timeline, so there is nothing to author. A
//! *move* is a run of motion segments on one entity that follow each other with
//! no pause: a lift, a slide and a lower scheduled back to back make one
//! path. The path appears in full when the move starts and disappears when it
//! ends. A pause or a teleport starts a new path.
//!
//! An atom held by a tweezer, an AOD tone or a group travels with its carrier,
//! so its path follows the carrier's moves while it is held.
//!
//! The preview is configured on the [`Scene`] and saved with it. Renderers draw
//! [`Scene::path_overlays`] under the traps and atoms.

use crate::{Color, DashPattern, Scene, Shape, Stroke};

/// Which entities show their move paths, and how the paths look.
///
/// `PathPreview::default()` shows nothing and costs nothing.
///
/// ```
/// use atomdance_scene::{Atom, PathPreview, Scene, Sequence, Trap, TrapKind};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let tweezer = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
/// let atom = scene.add_atom(Atom::new(Vec3::ZERO));
///
/// // Lift, slide and lower: three moves with no pause between them.
/// let mut seq = Sequence::new(10.0);
/// seq.bind(atom, tweezer);
/// seq.move_tweezer(tweezer, Vec3::new(0.0, 2.0, 0.0));
/// seq.move_tweezer(tweezer, Vec3::new(5.0, 0.0, 0.0));
/// seq.move_tweezer(tweezer, Vec3::new(0.0, -2.0, 0.0));
/// seq.unbind(atom);
/// scene.append(&seq).unwrap();
///
/// // Show the paths of moving atoms, with the default dashed stroke.
/// scene.set_path_preview(PathPreview { atoms: true, ..Default::default() });
///
/// // Mid-move, the whole route is drawn: one polyline through the corners.
/// scene.seek(0.3);
/// assert_eq!(scene.path_overlays().len(), 1);
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PathPreview {
    /// Paths of atoms, including the moves they make while carried.
    pub atoms: bool,
    /// Paths of tweezers (dynamic traps).
    pub tweezers: bool,
    /// Paths of every spot of a sweeping AOD, loaded or not.
    pub aods: bool,
    /// Line style. `None` draws a thin dashed line that contrasts with the
    /// background.
    pub stroke: Option<Stroke>,
}

impl PathPreview {
    /// True when no entity kind is selected.
    pub fn is_empty(&self) -> bool {
        !self.atoms && !self.tweezers && !self.aods
    }

    /// The stroke to draw with on `background`.
    pub(crate) fn resolved_stroke(&self, background: Color) -> Stroke {
        self.stroke.unwrap_or_else(|| {
            Stroke::dashed(background.contrast_ink().with_alpha(0.5), 0.05, DashPattern::new(0.3, 0.2))
        })
    }
}

impl Scene {
    /// The move-path preview configuration.
    pub fn path_preview(&self) -> &PathPreview {
        &self.evaluated.path_preview
    }

    /// Replace the move-path preview configuration. `PathPreview::default()`
    /// turns it off.
    pub fn set_path_preview(&mut self, preview: PathPreview) {
        self.evaluated.path_preview = preview;
        self.rebuild_path_overlays();
    }

    /// Dashed move paths for the current cursor, rebuilt on every seek. Empty
    /// while the preview is off or no timeline is loaded. Background-layer
    /// shapes: renderers draw them under the traps and atoms. Not pickable or
    /// persisted.
    pub fn path_overlays(&self) -> &[Shape] {
        if self.playhead.is_none() { &[] } else { &self.path_overlays }
    }

    /// Every transient overlay for the current cursor: move paths, then gate
    /// outlines and labels. What a renderer draws on top of the scene's own
    /// shapes, each in its layer.
    pub fn overlays(&self) -> impl Iterator<Item = &Shape> {
        self.path_overlays().iter().chain(self.gate_overlays())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, Sequence, ShapeKind, Trap, TrapKind};
    use glam::Vec3;

    fn points(scene: &Scene) -> Vec<Vec<Vec3>> {
        scene
            .path_overlays()
            .iter()
            .map(|s| match &s.kind {
                ShapeKind::Line { points, closed: false } => points.clone(),
                other => panic!("unexpected overlay {other:?}"),
            })
            .collect()
    }

    fn assert_path(actual: &[Vec3], expected: &[Vec3]) {
        assert_eq!(actual.len(), expected.len(), "{actual:?}");
        for (a, e) in actual.iter().zip(expected) {
            assert!(a.distance(*e) < 1e-4, "{actual:?} != {expected:?}");
        }
    }

    // A tweezer carrying an atom: lift, slide, lower with no pause between.
    fn staple() -> Scene {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::new(0.5, 0.0, 0.0)));
        let mut seq = Sequence::new(10.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(0.0, 2.0, 0.0));
        seq.move_tweezer(tw, Vec3::new(5.0, 0.0, 0.0));
        seq.move_tweezer(tw, Vec3::new(0.0, -2.0, 0.0));
        seq.unbind(atom);
        scene.append(&seq).unwrap();
        scene
    }

    #[test]
    fn off_builds_nothing() {
        let mut scene = staple();
        scene.seek(0.5);
        assert!(scene.path_overlays().is_empty());
        assert_eq!(scene.overlays().count(), 0);
    }

    #[test]
    fn carried_atom_shows_the_whole_route() {
        let mut scene = staple();
        scene.set_path_preview(PathPreview { atoms: true, ..Default::default() });
        let route = [Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.5, 2.0, 0.0), Vec3::new(5.5, 2.0, 0.0), Vec3::new(5.5, 0.0, 0.0)];
        // From the first move's start to the last move's end, the same route.
        for t in [0.0, 0.5, 1.3] {
            scene.seek(t);
            let paths = points(&scene);
            assert_eq!(paths.len(), 1, "t = {t}");
            assert_path(&paths[0], &route);
        }
        // Gone once the move is over.
        scene.seek(scene.timeline_duration());
        assert!(scene.path_overlays().is_empty());
    }

    #[test]
    fn tweezer_path_and_kind_selection() {
        let mut scene = staple();
        scene.set_path_preview(PathPreview { tweezers: true, ..Default::default() });
        scene.seek(0.5);
        let paths = points(&scene);
        assert_eq!(paths.len(), 1);
        assert_path(&paths[0], &[Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0), Vec3::new(5.0, 2.0, 0.0), Vec3::new(5.0, 0.0, 0.0)]);

        scene.set_path_preview(PathPreview { atoms: true, tweezers: true, ..Default::default() });
        assert_eq!(scene.path_overlays().len(), 2);
        let s = &scene.path_overlays()[0].style;
        assert_eq!(s.layer, crate::Layer::Background);
        assert!(s.stroke.unwrap().dash.is_some());

        scene.set_path_preview(PathPreview::default());
        assert!(scene.path_overlays().is_empty());
    }

    #[test]
    fn a_pause_or_a_teleport_splits_the_move() {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let mut seq = Sequence::new(10.0);
        seq.move_tweezer(tw, Vec3::new(2.0, 0.0, 0.0)); // [0, 0.3)
        seq.wait(tw, 0.5);
        seq.move_tweezer(tw, Vec3::new(0.0, 2.0, 0.0)); // [0.8, 1.1)
        seq.teleport_tweezer(tw, Vec3::new(10.0, 0.0, 0.0));
        seq.move_tweezer(tw, Vec3::new(2.0, 0.0, 0.0)); // [1.1, 1.4)
        scene.append(&seq).unwrap();
        scene.set_path_preview(PathPreview { tweezers: true, ..Default::default() });

        scene.seek(0.1);
        assert_path(&points(&scene)[0], &[Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)]);
        scene.seek(0.5); // the pause
        assert!(scene.path_overlays().is_empty());
        scene.seek(0.9);
        assert_path(&points(&scene)[0], &[Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 0.0)]);
        scene.seek(1.2);
        assert_path(&points(&scene)[0], &[Vec3::new(10.0, 0.0, 0.0), Vec3::new(12.0, 0.0, 0.0)]);
    }

    #[test]
    fn aod_carried_atom_follows_the_sweeps() {
        let mut scene = Scene::new();
        let aod = scene.add_aod(crate::Aod::grid(Vec3::ZERO, 2, 1, 2.0, crate::TrapStyle::default()));
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut seq = Sequence::new(5.0);
        seq.bind_tone(atom, aod, 0, 0);
        seq.aod_sweep_y(aod, vec![1.0], 0.5);
        seq.aod_sweep_x(aod, vec![3.0, 3.0], 1.0);
        seq.unbind(atom);
        scene.append(&seq).unwrap();

        scene.set_path_preview(PathPreview { atoms: true, ..Default::default() });
        scene.seek(0.2);
        let paths = points(&scene);
        assert_eq!(paths.len(), 1, "the empty spot has no atom");
        assert_path(&paths[0], &[Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), Vec3::new(3.0, 1.0, 0.0)]);

        // Every spot of the AOD.
        scene.set_path_preview(PathPreview { aods: true, ..Default::default() });
        assert_eq!(scene.path_overlays().len(), 2);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn saved_with_the_document() {
        let mut scene = staple();
        let preview = PathPreview { atoms: true, stroke: Some(Stroke::new(Color::RED, 0.1)), ..Default::default() };
        scene.set_path_preview(preview.clone());
        let doc = scene.to_document();
        for back in [
            crate::Document::from_json(&doc.to_json().unwrap()).unwrap(),
            crate::Document::from_postcard(&doc.to_postcard().unwrap()).unwrap(),
        ] {
            assert_eq!(back.into_scene().path_preview(), &preview);
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn v6_documents_load_with_the_preview_off() {
        let doc = crate::Document::from_postcard(include_bytes!("../tests/fixtures/document_v6.adm")).unwrap();
        assert_eq!(doc.metadata.format_version, 6);
        let scene = doc.into_scene();
        assert!(scene.path_preview().is_empty());
        assert!(scene.timeline_duration() > 0.0);
    }
}
