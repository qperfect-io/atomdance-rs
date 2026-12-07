// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! On-disk document: a serialisable projection of a [`Scene`].
//!
//! A [`Document`] is what `.adm` / `.adm.json` files hold. It is the
//! serialisable subset of a [`Scene`] — the authored base [`Frame`] plus the
//! [`Timeline`](crate::Timeline) that animates it, with a block of metadata.
//! Runtime state (playback cursor, selection, transient overlays) is not
//! persisted; loading a document rebuilds a fresh [`Scene`] paused at t=0.
//!
//! [`Sequence`](crate::Sequence)s are authoring sugar: they compile to a
//! timeline before saving and are never stored on disk.
//!
//! Two formats share the same structure:
//!
//! - JSON — human-readable, diff-friendly, used for `.adm.json` files.
//! - postcard — compact, fast to load, used for `.adm` files. Rust-to-Rust;
//!   the wire format is stable since postcard 1.0.
//!
//! A `format_version` field is embedded in the metadata. Loaders reject files
//! whose version exceeds the compiled-in [`DOCUMENT_FORMAT_VERSION`], so newer
//! files fail cleanly instead of producing garbage.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{Frame, Scene, Timeline};

/// Current on-disk format version for documents.
///
/// Loaders accept any file with `format_version <= DOCUMENT_FORMAT_VERSION`.
/// Bump this whenever the on-disk shape changes in a breaking way.
///
/// v4 (Document model): the file is now a base [`Frame`] + single
/// [`Timeline`] (the serialisable projection of a [`Scene`]). The earlier
/// `Movie` shape — a snapshot plus a list of named sequences — is gone;
/// sequences compile to a timeline before saving. v3 files cannot be read.
/// v0.16 changed the postcard layout without a bump, so v4 postcard files
/// come in two layouts; both load. Postcard files saved before v0.12 (no
/// waypoints) do not.
///
/// v5: timeline segment `start`/`duration` are `f64`. JSON is unchanged; v4
/// postcard files, which stored them as `f32`, still load.
///
/// v6: the frame carries a [`Gantt`](crate::Gantt) chart and the HUD a Gantt
/// strip. JSON is unchanged; older postcard files load with neither.
///
/// v7: the frame carries a [`PathPreview`](crate::PathPreview). JSON is
/// unchanged; older postcard files load with the preview off.
///
/// v8: gate groups can name atoms ([`GateTarget`](crate::GateTarget)). JSON
/// trap members are unchanged; older postcard files load as trap groups.
///
/// v9: rect shapes carry a corner radius, text shapes a font and weight, and
/// AODs a tone-lines flag. JSON is unchanged; older postcard files load with
/// square corners, Inter regular and no tone lines.
pub const DOCUMENT_FORMAT_VERSION: u32 = 9;

/// Which postcard layout is being decoded. Postcard is positional, so an older
/// buffer simply lacks the bytes of later fields: while one is decoded they
/// take their default instead of reading. Fields name the version that added
/// them with `deserialize_with = "crate::document::decoding::since::<V, _, _>"`.
///
/// Fields added while the format was still v4 (v0.16: HUD, roles, gate
/// animation, heralding colours, the camera-model theme) are the exception: v4
/// postcard files come in two layouts with nothing in the header to tell them
/// apart. [`Document::from_postcard`] tries the later layout first and falls
/// back to the early one, where these fields (the `late_v4*` readers) take their
/// default.
#[cfg(feature = "serde")]
pub(crate) mod decoding {
    use serde::{Deserialize, Deserializer};
    use std::cell::Cell;

    use crate::Color;
    use crate::draw_mode::CcdBackground;

    thread_local! {
        // (format version, early v4 layout). Outside a document decode it reads
        // as the current format.
        static STATE: Cell<(u32, bool)> = const { Cell::new((u32::MAX, false)) };
    }

    /// Restores the previous state on drop, so a failed or panicking decode
    /// can't leave a later one reading an old layout.
    pub(crate) struct Guard((u32, bool));

    impl Drop for Guard {
        fn drop(&mut self) {
            STATE.set(self.0);
        }
    }

    /// Decode as format `version` (in the early v4 layout if `early_v4`) until
    /// the guard drops.
    pub(crate) fn set(version: u32, early_v4: bool) -> Guard {
        Guard(STATE.replace((version, early_v4)))
    }

    /// Whether the buffer being decoded predates format `version`.
    pub(crate) fn before(version: u32) -> bool {
        STATE.get().0 < version
    }

    fn early_v4() -> bool {
        STATE.get().1
    }

    /// A field added in format `V`: its default when decoding an older buffer.
    pub fn since<'de, const V: u32, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
        if before(V) { Ok(T::default()) } else { T::deserialize(d) }
    }

    /// Font weight, added in v9 with a non-zero default.
    pub fn weight_since_v9<'de, D: Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
        if before(9) { Ok(crate::DEFAULT_FONT_WEIGHT) } else { u16::deserialize(d) }
    }

    /// A field added late in v4: its default in the early layout.
    pub fn late_v4<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
        if early_v4() { Ok(T::default()) } else { T::deserialize(d) }
    }

    pub fn late_v4_gate_animation_amplitude<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
        if early_v4() { Ok(crate::theme::default_gate_animation_amplitude()) } else { f32::deserialize(d) }
    }

    pub fn late_v4_herald_success<'de, D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        if early_v4() { Ok(crate::theme::default_herald_success()) } else { Color::deserialize(d) }
    }

    pub fn late_v4_herald_failure<'de, D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        if early_v4() { Ok(crate::theme::default_herald_failure()) } else { Color::deserialize(d) }
    }

    /// The early layout has a since-removed imaging-mode enum just before this
    /// field; postcard writes a tuple as its fields back to back, so it is read
    /// and dropped together with the field.
    pub fn late_v4_ccd_background<'de, D: Deserializer<'de>>(d: D) -> Result<Option<CcdBackground>, D::Error> {
        if early_v4() {
            <(u32, Option<CcdBackground>)>::deserialize(d).map(|(_, b)| b)
        } else {
            Option::deserialize(d)
        }
    }
}

/// Metadata describing a document file.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct DocumentMetadata {
    /// On-disk format version (see [`DOCUMENT_FORMAT_VERSION`]).
    pub format_version: u32,
    /// Document title.
    pub title: Option<String>,
    /// Document author.
    pub author: Option<String>,
    /// Length-unit *label* for positions (e.g. `"µm"`). Display-only — the
    /// authoritative scale that actually maps scene units to physical length
    /// lives on the frame as `Frame::length_unit_um`. Setting this does not
    /// rescale anything.
    pub length_unit: Option<String>,
    /// RFC 3339 timestamp, caller-supplied. The library never populates this
    /// automatically to keep `atomdance-scene` free of a clock dependency.
    pub created_at: Option<String>,
    /// Free-form version string of the application that wrote the file.
    pub app_version: Option<String>,
}

impl Default for DocumentMetadata {
    fn default() -> Self {
        Self {
            format_version: DOCUMENT_FORMAT_VERSION,
            title: None,
            author: None,
            length_unit: None,
            created_at: None,
            app_version: None,
        }
    }
}

/// Errors produced while saving or loading a [`Document`].
#[derive(Debug)]
pub enum DocumentError {
    /// File's `format_version` is newer than this build supports.
    UnsupportedVersion {
        /// Version stored in the file.
        found: u32,
        /// Newest version this build reads ([`DOCUMENT_FORMAT_VERSION`]).
        supported: u32,
    },
    /// JSON encoding or decoding failed.
    #[cfg(feature = "serde")]
    Json(serde_json::Error),
    /// Postcard encoding or decoding failed.
    #[cfg(feature = "serde")]
    Postcard(postcard::Error),
}

impl std::fmt::Display for DocumentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedVersion { found, supported } => write!(
                f,
                "unsupported document format version {found} (this build supports up to {supported})"
            ),
            #[cfg(feature = "serde")]
            Self::Json(e) => write!(f, "document JSON error: {e}"),
            #[cfg(feature = "serde")]
            Self::Postcard(e) => write!(f, "document postcard error: {e}"),
        }
    }
}

impl std::error::Error for DocumentError {}

#[cfg(feature = "serde")]
impl From<serde_json::Error> for DocumentError {
    fn from(e: serde_json::Error) -> Self { Self::Json(e) }
}

#[cfg(feature = "serde")]
impl From<postcard::Error> for DocumentError {
    fn from(e: postcard::Error) -> Self { Self::Postcard(e) }
}

/// A saved scene: authored base [`Frame`] + animating [`Timeline`] + metadata.
///
/// Build one from a scene, save it, and load it back into a fresh scene:
///
/// ```ignore
/// use atomdance_scene::{Document, Scene, Sequence};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// let a = scene.add_atom(atomdance_scene::Atom::new(Vec3::ZERO));
/// let mut seq = Sequence::new(5.0);
/// seq.move_atom_in(a, Vec3::new(6.0, 0.0, 0.0), 2.0);
/// scene.append(&seq).unwrap(); // sequence -> timeline
///
/// let mut doc = scene.to_document();
/// doc.metadata_mut().title = Some("Quantum demo".into());
/// std::fs::write("demo.adm", doc.to_postcard().unwrap()).unwrap();
///
/// let bytes = std::fs::read("demo.adm").unwrap();
/// let scene = Scene::from_document(Document::from_postcard(&bytes).unwrap());
/// ```
#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Document {
    /// Title, author, units and version of the file.
    pub metadata: DocumentMetadata,
    /// The authored base — the figure the timeline animates.
    pub frame: Frame,
    /// The schedule to replay over `frame`. `None` for a static scene.
    pub timeline: Option<Timeline>,
}

impl Document {
    /// Wrap a base frame with no animation.
    pub fn new(frame: Frame) -> Self {
        Self { metadata: DocumentMetadata::default(), frame, timeline: None }
    }

    /// Capture a scene's serialisable state: its base frame and timeline.
    ///
    /// Equivalent to [`Scene::to_document`].
    pub fn from_scene(scene: &Scene) -> Self {
        Self {
            metadata: DocumentMetadata::default(),
            frame: scene.base_frame(),
            timeline: scene.timeline().cloned(),
        }
    }

    /// Rebuild a fresh scene from this document, paused at t=0.
    ///
    /// Equivalent to [`Scene::from_document`].
    pub fn into_scene(self) -> Scene {
        let mut scene = Scene::new();
        scene.load_document(self);
        scene
    }

    /// The authored base frame.
    pub fn frame(&self) -> &Frame { &self.frame }

    /// The document metadata.
    pub fn metadata(&self) -> &DocumentMetadata { &self.metadata }
    /// Mutable access to the document metadata (e.g. to set a title).
    pub fn metadata_mut(&mut self) -> &mut DocumentMetadata { &mut self.metadata }

    #[cfg(feature = "serde")]
    fn check_version(&self) -> Result<(), DocumentError> {
        if self.metadata.format_version > DOCUMENT_FORMAT_VERSION {
            return Err(DocumentError::UnsupportedVersion {
                found: self.metadata.format_version,
                supported: DOCUMENT_FORMAT_VERSION,
            });
        }
        Ok(())
    }
}

#[cfg(feature = "serde")]
impl Document {
    /// Serialise to a compact JSON string.
    pub fn to_json(&self) -> Result<String, DocumentError> {
        Ok(serde_json::to_string(self)?)
    }

    /// Pretty-printed variant of [`Document::to_json`].
    pub fn to_json_pretty(&self) -> Result<String, DocumentError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Deserialise from JSON and verify the format version.
    pub fn from_json(s: &str) -> Result<Self, DocumentError> {
        let d: Self = serde_json::from_str(s)?;
        d.check_version()?;
        Ok(d)
    }

    /// Serialise to a compact binary buffer (postcard wire format, stable
    /// since postcard 1.0).
    ///
    /// Suited to `.adm` on-disk files. Rust-to-Rust only — cross-language
    /// consumers should use JSON.
    pub fn to_postcard(&self) -> Result<Vec<u8>, DocumentError> {
        Ok(postcard::to_stdvec(self)?)
    }

    /// Deserialise from a postcard buffer and verify the format version.
    pub fn from_postcard(bytes: &[u8]) -> Result<Self, DocumentError> {
        // The metadata leads the buffer, so its version picks the layout
        // before the rest is decoded.
        let (meta, _) = postcard::take_from_bytes::<DocumentMetadata>(bytes)?;
        let version = meta.format_version;
        let mut d = Self::decode_postcard(bytes, version, false);
        // A v4 file in the wrong layout fails or leaves bytes over.
        if version == 4
            && !matches!(d, Ok((_, [])))
            && let early @ Ok((_, [])) = Self::decode_postcard(bytes, version, true)
        {
            d = early;
        }
        let (d, _) = d?;
        d.check_version()?;
        Ok(d)
    }

    fn decode_postcard(bytes: &[u8], version: u32, early_v4: bool) -> postcard::Result<(Self, &[u8])> {
        let _decoding = decoding::set(version, early_v4);
        postcard::take_from_bytes::<Self>(bytes)
    }

    /// Deserialise a saved file in either format, picked from its content:
    /// JSON when the first non-whitespace byte is `{`, postcard otherwise. A
    /// UTF-8 byte-order mark before the JSON is ignored.
    ///
    /// Use it to open a file without trusting its extension (`SCENE.JSON`, a
    /// JSON file named `.adm`).
    ///
    /// ```
    /// use atomdance_scene::{Document, Scene};
    ///
    /// let doc = Scene::new().to_document();
    /// let json = doc.to_json().unwrap();
    /// let bin = doc.to_postcard().unwrap();
    /// // Both encodings load through the same call.
    /// assert!(Document::from_bytes(json.as_bytes()).is_ok());
    /// assert!(Document::from_bytes(&bin).is_ok());
    /// ```
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DocumentError> {
        // A postcard document starts with the format version and then an
        // `Option` tag (0 or 1), so it can't pass for `{` after whitespace
        // even when the version byte is itself whitespace (9 = tab). A UTF-8
        // byte-order mark before JSON is skipped; postcard never starts with it.
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        match bytes.iter().find(|b| !b.is_ascii_whitespace()) {
            Some(b'{') => {
                let d: Self = serde_json::from_slice(bytes)?;
                d.check_version()?;
                Ok(d)
            }
            _ => Self::from_postcard(bytes),
        }
    }
}

impl Scene {
    /// Capture this scene's serialisable state — its base frame and timeline —
    /// as a [`Document`] ready to save.
    pub fn to_document(&self) -> Document {
        Document::from_scene(self)
    }

    /// Restore a document into this scene in place, with the cursor at t=0.
    ///
    /// Replaces all entities with the document's base frame and loads its
    /// timeline (if any). Any in-flight schedule is dropped.
    pub fn load_document(&mut self, doc: Document) {
        self.restore(&doc.frame);
        if let Some(timeline) = doc.timeline {
            self.append_timeline(timeline);
        }
    }

    /// Build a fresh scene from a document, paused at t=0.
    pub fn from_document(doc: Document) -> Scene {
        doc.into_scene()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, Sequence, Trap, TrapKind};
    use glam::Vec3;

    // A scene playing a compiled timeline — the shape a real save captures.
    fn make_scene() -> (Scene, crate::AtomId, crate::TrapId) {
        let mut scene = Scene::new();
        let tw = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let atom = scene.add_atom(Atom::new(Vec3::new(1.0, 0.0, 0.0)));
        let mut seq = Sequence::new(10.0);
        seq.bind(atom, tw);
        seq.move_tweezer(tw, Vec3::new(6.0, 0.0, 0.0));
        seq.set_color(atom, crate::Color::RED, Some(1.0));
        seq.unbind(atom);
        scene.append(&seq).unwrap();
        (scene, atom, tw)
    }

    #[test]
    fn new_document_has_current_format_version() {
        let scene = Scene::new();
        let doc = scene.to_document();
        assert_eq!(doc.metadata.format_version, DOCUMENT_FORMAT_VERSION);
    }

    #[test]
    fn static_scene_has_no_timeline() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::ZERO));
        assert!(scene.to_document().timeline.is_none());
    }

    #[test]
    fn from_document_restores_ids_and_duration() {
        let (scene, atom, tw) = make_scene();
        let before = scene.timeline_duration();
        let restored = Scene::from_document(scene.to_document());
        assert!(restored.atom(atom).is_some());
        assert!(restored.trap(tw).is_some());
        assert!((restored.timeline_duration() - before).abs() < 1e-4);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn json_roundtrip_preserves_scene_and_metadata() {
        let (scene, atom, tw) = make_scene();
        let before = scene.timeline_duration();
        let mut doc = scene.to_document();
        doc.metadata.title = Some("demo".into());
        doc.metadata.author = Some("tester".into());
        doc.metadata.length_unit = Some("µm".into());
        let json = doc.to_json().unwrap();
        let doc = Document::from_json(&json).unwrap();
        let tl = doc.timeline.as_ref().expect("timeline survives JSON");
        assert!((tl.total_duration - before).abs() < 1e-4);
        assert!(tl.tracks.values().any(|t| !t.channel(crate::ChannelKind::Motion).is_empty()));
        assert!(tl.tracks.values().any(|t| !t.channel(crate::ChannelKind::Color).is_empty()));
        // Metadata survives the round-trip.
        assert_eq!(doc.metadata.title.as_deref(), Some("demo"));
        assert_eq!(doc.metadata.author.as_deref(), Some("tester"));
        assert_eq!(doc.metadata.length_unit.as_deref(), Some("µm"));

        let scene = Scene::from_document(doc);
        assert!(scene.atom(atom).is_some());
        assert!(scene.trap(tw).is_some());
    }

    // Saving captures the authored base, not wherever playback has advanced to:
    // a scene ticked mid-timeline still saves (and reloads at) its t=0 figure.
    #[test]
    fn save_captures_base_not_live_state() {
        let (mut scene, atom, _tw) = make_scene();
        let base = scene.atom(atom).unwrap().position;
        scene.advance(0.5); // advance playback so the live atom has moved
        assert!((scene.atom(atom).unwrap().position - base).length() > 1e-3);

        let restored = Scene::from_document(scene.to_document());
        assert!((restored.atom(atom).unwrap().position - base).length() < 1e-4);
    }

    // A simulator-imported trajectory lowers into the timeline as sampled motion
    // + measurement events; both must survive the postcard round-trip (whose
    // layout is positional, so this guards SegmentKind/EventSegment ordering).
    #[cfg(feature = "serde")]
    #[test]
    fn trajectory_import_survives_document_roundtrip() {
        use crate::trajectory::{DocEvent, EntityId, EventCategory, Trajectory, TrajectoryTrack};
        let mut scene = Scene::new();
        let atom = scene.add_atom(Atom::new(Vec3::ZERO));
        let mut traj = Trajectory::new();
        traj.tracks.push(TrajectoryTrack {
            target: EntityId::atom(scene.atom_key(atom)),
            times: vec![0.0, 2.0],
            positions: vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)],
        });
        traj.measurements.push(DocEvent {
            time: 1.0,
            label: "readout".into(),
            target: None,
            category: EventCategory::Measurement,
        });
        scene.play_trajectory(&traj).unwrap();

        let bytes = scene.to_document().to_postcard().unwrap();
        let mut scene = Scene::from_document(Document::from_postcard(&bytes).unwrap());

        // Sampled motion replays: half-way along at t=1.0.
        scene.seek(1.0);
        assert!((scene.atom(atom).unwrap().position - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-4);

        // The measurement event survived in the timeline.
        let tl = scene.timeline().expect("timeline survives");
        assert!(tl.events.iter().any(|e| e.label == "readout"
            && e.category == EventCategory::Measurement));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn from_bytes_detects_the_format() {
        let (scene, _, _) = make_scene();
        let doc = scene.to_document();
        let json = format!("\n  {}", doc.to_json().unwrap());
        // Some editors on Windows save JSON with a UTF-8 byte-order mark.
        let bom_json = format!("\u{feff}{json}");
        let bin = doc.to_postcard().unwrap();
        assert_eq!(bin[0], DOCUMENT_FORMAT_VERSION as u8);
        for bytes in [json.as_bytes(), bom_json.as_bytes(), &bin[..]] {
            let back = Document::from_bytes(bytes).unwrap();
            assert_eq!(back.frame().atoms.len(), 1);
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn postcard_roundtrip_preserves_scene() {
        let (scene, atom, tw) = make_scene();
        let bytes = scene.to_document().to_postcard().unwrap();
        let scene = Scene::from_document(Document::from_postcard(&bytes).unwrap());
        assert!(scene.atom(atom).is_some());
        assert!(scene.trap(tw).is_some());
        assert!(scene.timeline().is_some());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn gate_groups_survive_json_and_postcard() {
        use crate::{Atom, Gate, GateTarget, SegmentKind, Sequence, TrackId, Trap, TrapKind};
        let mut scene = Scene::new();
        let t = scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Static));
        let a = scene.add_atom(Atom::new(Vec3::X));
        let cz = scene.add_gate(Gate::new("CZ"));
        let mut seq = Sequence::new(1.0);
        let groups = vec![vec![GateTarget::Trap(t), GateTarget::Atom(a)]];
        seq.gate(cz, groups.clone(), 1.0);
        scene.append(&seq).unwrap();

        let doc = scene.to_document();
        let json = Document::from_json(&doc.to_json().unwrap()).unwrap();
        let postcard = Document::from_postcard(&doc.to_postcard().unwrap()).unwrap();
        for doc in [json, postcard] {
            let scene = Scene::from_document(doc);
            let seg = &scene.timeline().unwrap().tracks[&TrackId::Gate(cz)].channel(crate::ChannelKind::Gate)[0];
            assert!(matches!(&seg.kind, SegmentKind::GateFire { groups: g, .. } if *g == groups));
        }
    }

    // A spawned-then-despawned entity is part of the saved schedule: its spawn
    // template, time, and despawn bound must survive serialization and still
    // re-materialize on reload.
    #[cfg(feature = "serde")]
    #[test]
    fn spawn_despawn_survives_document_roundtrip() {
        use crate::Timeline;
        let mut tl = Timeline::new();
        let sa = tl.spawn_atom(Atom::new(Vec3::new(2.0, 0.0, 0.0)), 1.0, None);
        tl.despawn_atom(sa, 2.0, None);
        let mut scene = Scene::new();
        scene.append_timeline(tl);

        let json = scene.to_document().to_json().unwrap();
        let mut restored = Scene::from_document(Document::from_json(&json).unwrap());

        restored.seek(0.5);
        assert_eq!(restored.atom_count(), 0, "before spawn after reload");
        restored.seek(1.5);
        assert_eq!(restored.atom_count(), 1, "spawned after reload");
        restored.seek(2.0);
        assert_eq!(restored.atom_count(), 0, "despawned after reload");
    }

    #[cfg(feature = "serde")]
    #[test]
    fn postcard_smaller_than_json() {
        let mut scene = Scene::new();
        for i in 0..64 {
            scene.add_atom(Atom::new(Vec3::new(i as f32, i as f32, 0.0)));
        }
        let doc = scene.to_document();
        let j = doc.to_json().unwrap().len();
        let b = doc.to_postcard().unwrap().len();
        assert!(b < j, "postcard ({b}) should be smaller than JSON ({j})");
    }

    #[cfg(feature = "serde")]
    #[test]
    fn failed_old_decode_leaves_current_layout() {
        let mut doc = Scene::new().to_document();
        doc.metadata.format_version = 4;
        let mut bytes = doc.to_postcard().unwrap();
        bytes.truncate(bytes.len() / 2);
        assert!(Document::from_postcard(&bytes).is_err());
        // The next decode on this thread reads the current layout.
        assert!(!decoding::before(DOCUMENT_FORMAT_VERSION + 1));
        let frame = Scene::new().snapshot();
        assert!(Frame::from_postcard(&frame.to_postcard().unwrap()).is_ok());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn load_rejects_future_format_version() {
        let mut doc = Scene::new().to_document();
        doc.metadata.format_version = DOCUMENT_FORMAT_VERSION + 1;
        let json = doc.to_json().unwrap();
        let err = Document::from_json(&json).err().expect("expected error");
        assert!(matches!(
            err,
            DocumentError::UnsupportedVersion { found, supported }
                if found == DOCUMENT_FORMAT_VERSION + 1 && supported == DOCUMENT_FORMAT_VERSION
        ));

        let bytes = doc.to_postcard().unwrap();
        let err = Document::from_postcard(&bytes).err().expect("expected error");
        assert!(matches!(err, DocumentError::UnsupportedVersion { .. }));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn gantt_survives_both_formats() {
        use crate::{Gantt, GanttLane, GanttOp, Hud, HudGantt};
        let mut scene = Scene::new();
        scene.set_gantt(Gantt::new().lane(GanttLane::new("SLM").op(GanttOp::new(0.0, 1.0, "load")))).unwrap();
        scene.set_hud(Hud { gantt: Some(HudGantt { window: Some(5.0), ..Default::default() }), ..Default::default() });
        let doc = scene.to_document();
        for back in [Document::from_json(&doc.to_json().unwrap()).unwrap(), Document::from_postcard(&doc.to_postcard().unwrap()).unwrap()] {
            let restored = back.into_scene();
            assert_eq!(restored.gantt(), scene.gantt());
            assert_eq!(restored.hud(), scene.hud());
        }
    }

    // Every segment as `(channel, start, duration)` in f32, sorted, for comparing
    // a v4 file (f32 times) against the same scene compiled today.
    #[cfg(feature = "serde")]
    fn segment_times(scene: &Scene) -> Vec<(String, f32, f32)> {
        let mut v: Vec<_> = scene.timeline().unwrap().tracks.values()
            .flat_map(|t| t.channels.iter())
            .flat_map(|(k, segs)| segs.iter().map(move |s| (format!("{k:?}"), s.start as f32, s.duration as f32)))
            .collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v
    }

    #[cfg(feature = "serde")]
    #[test]
    fn v4_documents_still_load() {
        // Both files were saved by the v4 format (f32 segment times) from `make_scene`.
        let (fresh, ..) = make_scene();
        let bin = Document::from_postcard(include_bytes!("../tests/fixtures/document_v4.adm")).unwrap();
        let json = Document::from_json(include_str!("../tests/fixtures/document_v4.adm.json")).unwrap();
        for doc in [bin, json] {
            assert_eq!(doc.metadata.format_version, 4);
            assert!(doc.frame.gantt.is_empty());
            let scene = doc.into_scene();
            // JSON stores decimal times, which widen past their f32 values; the
            // loaded end rounds up to cover them, one f32 step above the fresh one.
            assert!((scene.timeline_duration() - fresh.timeline_duration()).abs() <= 2e-7);
            assert_eq!(segment_times(&scene), segment_times(&fresh));
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn early_v4_documents_still_load() {
        // Saved by v0.15 (before the HUD, roles, gate animation and the
        // camera-model theme fields) as postcard and JSON from the same scene.
        let bin = Document::from_postcard(include_bytes!("../tests/fixtures/document_v4_early.adm")).unwrap();
        let json = Document::from_json(include_str!("../tests/fixtures/document_v4_early.adm.json")).unwrap();
        assert_eq!(bin.metadata.format_version, 4);
        let frame_json = |d: &Document| serde_json::to_string(&d.frame).unwrap();
        assert_eq!(frame_json(&bin), frame_json(&json));
        assert_eq!(segment_times(&bin.into_scene()), segment_times(&json.into_scene()));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn theme_json_without_ccd_background_override_loads() {
        let mut v = serde_json::to_value(crate::Theme::dark()).unwrap();
        v.as_object_mut().unwrap().remove("ccd_background_override");
        let theme: crate::Theme = serde_json::from_value(v).unwrap();
        assert_eq!(theme.ccd_background_override, None);
    }

    #[test]
    fn v8_documents_load_with_square_corners_default_font_and_no_tone_lines() {
        use crate::ShapeKind;
        let doc = Document::from_postcard(include_bytes!("../tests/fixtures/document_v8.adm")).unwrap();
        assert_eq!(doc.metadata.format_version, 8);
        let scene = doc.into_scene();
        let kinds: Vec<_> = scene.shapes().map(|(_, s)| s.kind.clone()).collect();
        assert!(kinds.iter().any(|k| matches!(k, ShapeKind::Rect { corner_radius, .. } if *corner_radius == 0.0)));
        assert!(kinds.iter().any(|k| matches!(k, ShapeKind::Text { font: None, weight: 400, .. })));
        assert!(scene.aods().all(|(_, a)| !a.tone_lines));
        assert!(scene.timeline_duration() > 0.0);
    }

    #[test]
    fn v9_fields_round_trip() {
        use crate::{Anchor, Aod, Color, Shape, ShapeKind, ShapeStyle, TrapStyle};
        let mut scene = Scene::new();
        scene.add_shape(Shape {
            kind: ShapeKind::Rect { min: Vec3::ZERO, max: Vec3::ONE, corner_radius: 0.25 },
            style: ShapeStyle::filled(Color::BLUE),
            visible: true,
        });
        scene.add_shape(Shape {
            kind: ShapeKind::Text {
                position: Vec3::ZERO, text: "Entangling".into(), anchor: Anchor::Center, rotation: 0.0,
                scale: 0.4, font: Some("Rajdhani".into()), weight: 600,
            },
            style: ShapeStyle::filled(Color::WHITE),
            visible: true,
        });
        let mut aod = Aod::grid(Vec3::ZERO, 2, 2, 1.0, TrapStyle::default());
        aod.tone_lines = true;
        scene.add_aod(aod);
        let doc = scene.to_document();
        for back in [
            Document::from_json(&doc.to_json().unwrap()).unwrap(),
            Document::from_postcard(&doc.to_postcard().unwrap()).unwrap(),
        ] {
            let back = back.into_scene();
            let kinds: Vec<_> = back.shapes().map(|(_, s)| s.kind.clone()).collect();
            assert!(kinds.iter().any(|k| matches!(k, ShapeKind::Rect { corner_radius, .. } if *corner_radius == 0.25)));
            assert!(kinds.iter().any(|k| matches!(k, ShapeKind::Text { font: Some(f), weight: 600, .. } if f == "Rajdhani")));
            assert_eq!(back.aod_count(), 1);
            assert!(back.aods().all(|(_, a)| a.tone_lines));
        }
    }
}
