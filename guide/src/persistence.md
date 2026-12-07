# Saving and loading

`atomdance-scene` can serialise everything needed to replay a scene at
a later date. Three types are serialisable; all ship with both a JSON
path (portable, diff-friendly) and a postcard path (compact, fast,
Rust-to-Rust):

| Type | What it captures | Use case |
|------|-----------------|----------|
| [`Frame`] | One static moment: entity state + camera + theme + background. No timeline. | A still figure, a session's base, or a rewind point. |
| [`Sequence`] | The declarative program (unresolved). Entity IDs refer back to a scene. | Share a choreography without shipping the scene. |
| [`Document`] | A `Frame` (the base) **plus** an optional `Timeline` **plus** metadata. | Self-contained replayable files (`.adm`). |

A `Document` is the serialisable projection of a `Scene`: its base
frame, its compiled timeline, and a metadata header. It holds exactly
one timeline, so one file is one animation.

Serialisation is gated behind the `serde` feature on
`atomdance-scene`. `atomdance-ffi` enables it unconditionally, so every
language wrapper ships save/load without a separate build.

```toml
[dependencies]
atomdance-scene = { version = "0.10", features = ["serde"] }
```

## Frames

```rust
use atomdance_scene::Frame;

// `snapshot()` captures the current derived frame.
let snap = scene.snapshot();

// JSON round-trip.  Entity IDs (TrapId, AtomId, ShapeId) are preserved,
// so handles saved alongside the JSON keep resolving after load.
let json = snap.to_json_pretty()?;          // or to_json() for compact
let snap2 = Frame::from_json(&json)?;

// Binary round-trip — ~15× smaller than JSON on typical scenes.
let bytes = snap.to_postcard()?;
let snap3 = Frame::from_postcard(&bytes)?;

// Restore into any scene.
let mut fresh = atomdance_scene::Scene::new();
fresh.restore(&snap3);
```

## Sequences

A `Sequence` references entities by ID, so the IDs in the sequence must
resolve against whichever scene you replay into. A sequence on its own
is authoring sugar — it is not the thing you ship. To persist an
animation you compile the sequence into a scene's timeline (via
`scene.play`), then save the whole scene as a [`Document`].

```rust
let json = seq.to_json_pretty()?;
let seq2 = atomdance_scene::Sequence::from_json(&json)?;

let bytes = seq.to_postcard()?;
let seq3 = atomdance_scene::Sequence::from_postcard(&bytes)?;
```

## Documents

A `Document` bundles the scene's base frame, its compiled timeline (if
any), and a metadata header (title, author, length unit, created-at,
app version, format version). It's the format the
[`atomdance-player`][player] CLI reads from `.adm` files.

The workflow is: build a scene, script it with a `Sequence`, let
`scene.play` compile that sequence into the scene's timeline, then
project the scene to a `Document` and save it. Sequences are transient
— only the compiled timeline is persisted.

```rust
use atomdance_scene::{Document, Sequence};

// Build and script the scene; play() compiles the sequence into the
// scene's timeline, which is what gets saved.
scene.play(&seq, 1.0, false)?;

// Project the scene to its serialisable form.
let mut doc = scene.to_document();          // or Document::from_scene(&scene)

// Metadata is optional; populate the fields that matter to you.
doc.metadata_mut().title = Some("Quantum demo".into());
doc.metadata_mut().author = Some("QPerfect".into());

// Save — both formats share the same data model.
let bytes = doc.to_postcard()?;
std::fs::write("demo.adm", &bytes)?;

let pretty = doc.to_json_pretty()?;
std::fs::write("demo.adm.json", pretty)?;
```

The public fields — `metadata`, `frame`, and `timeline: Option<Timeline>`
— are also reachable through `doc.frame()` and `doc.metadata()`. A
document without an animation (just a base figure) is built with
`Document::new(frame)`.

Loading automatically rejects files whose `format_version` is newer
than the compiled-in [`DOCUMENT_FORMAT_VERSION`][version] (currently 4),
surfacing a [`DocumentError`]. This is a soft guarantee that tomorrow's
writer won't silently produce garbage when read by today's loader.

```rust
let bytes = std::fs::read("demo.adm")?;
let loaded = Document::from_postcard(&bytes)?;   // errors on future versions

// Load into a fresh scene, or in place (paused at t=0).
let scene = atomdance_scene::Scene::from_document(loaded);
// scene.load_document(loaded);   // loads into an existing scene
```

## When to pick JSON vs postcard

- **JSON** is best for archival, version control, and any
  cross-language scenario. It's easy to inspect and patch by hand.
  Use the `.adm.json` (or plain `.json`) extension.
- **postcard** is best for `.adm` on-disk files and fast caches. It's
  ~15× smaller and parses faster; the wire format has been stable since
  postcard 1.0.

For long-term storage where you don't need the compactness, save JSON.
When shipping a finished animation for playback, save `.adm` (postcard).
Saving both is also fine; they share the same data model.

[`Frame`]: https://docs.rs/atomdance-scene/latest/atomdance_scene/struct.Frame.html
[`Sequence`]: https://docs.rs/atomdance-scene/latest/atomdance_scene/struct.Sequence.html
[`Document`]: https://docs.rs/atomdance-scene/latest/atomdance_scene/struct.Document.html
[`DocumentError`]: https://docs.rs/atomdance-scene/latest/atomdance_scene/enum.DocumentError.html
[version]: https://docs.rs/atomdance-scene/latest/atomdance_scene/constant.DOCUMENT_FORMAT_VERSION.html
[player]: https://gitlab.com/qperfect/atomdance-utils
