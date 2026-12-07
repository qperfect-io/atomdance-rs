# Contributing to atomdance-rs

This is the Rust workspace at the heart of atomdance: the pure-Rust scene
graph, the wgpu rendering backend, the C-ABI FFI used by the Python and
Julia wrappers, the standalone viewer, and a small egui embedding helper.

The workspace is built around one opinionated principle: **atomdance is
a renderer, not a simulator.** The library draws what the controller
tells it to draw. It does not validate physics, track atom-trap
associations, schedule gates, or parse experiment files. Every design
choice downstream of that principle — flat entity storage, no
hierarchy, controller-owned styling, smooth-by-default animation —
follows from it. If you find yourself wanting to add physics-awareness
or parsing logic to the library, you are probably working on the wrong
crate.

## Reporting issues and contributing

Bug reports, questions and pull requests are welcome.

- **Issues:** all AtomDance repositories share one tracker,
  <https://github.com/qperfect-io/atomdance/issues>. Include the AtomDance
  version, your OS and GPU, and a minimal script that reproduces the problem.
- **Pull requests:** open them against `main` of the repository you change.
  Development happens in a private repository, so a maintainer applies your
  change there and it ships in the next release. Your authorship is kept in
  the commit.
- **Sign-off:** every commit needs a `Signed-off-by` line (`git commit -s`). It
  certifies that you wrote the change or have the right to submit it, under the
  [Developer Certificate of Origin](https://developercertificate.org).
- **Licence:** contributions are licensed under Apache-2.0, the same as the
  project.
- **Commits:** Conventional Commits, short: `fix: handle empty schedule`.
- **Security:** report vulnerabilities privately, as described in
  [SECURITY.md](SECURITY.md).

### Maintainers: pushing to the public mirror

The public repository receives only `main` and the release tags on it. Set this
up once per clone, with the mirror as the `public` remote:

```sh
git config core.hooksPath .githooks
git config remote.public.push refs/heads/main:refs/heads/main
```

Then publish a release with `git push public main vX.Y.Z`. The `pre-push` hook
refuses any other branch, and any tag that is not on `main`.

---

## Recommended dev layout

Clone every atomdance repo you plan to touch under a single parent
folder called `atomdance-project/`:

```
atomdance-project/
├── atomdance-rs/       ← this repo
├── atomdance-python/   ← sibling Python wrapper
├── atomdance-julia/    ← sibling Julia wrapper
└── atomdance-web/      ← sibling WASM wrapper
```

A standalone clone of just this repo works for core library
development, but the cross-repo tooling — the enum generator in
`xtask/`, the wrappers' path dependencies, CI's sibling-clone
step — assumes the sibling repos exist next to this one.

## Workspace layout

```
atomdance-rs/
├── Cargo.toml                  workspace manifest (Rust 2024 edition)
├── enums.toml                  source of truth for cross-language enums
├── .cargo/config.toml          defines the `cargo xtask` alias
├── crates/
│   ├── atomdance/              top-level crate re-exporting the others by feature
│   ├── atomdance-scene/        pure-Rust scene graph + animation + sequences
│   ├── atomdance-render/       wgpu backend + WGSL shaders + SVG + text atlas
│   ├── atomdance-viewer/       standalone winit window driving a Scene
│   ├── atomdance-ffi/          C-ABI (cdylib + staticlib) for Python/Julia; not published
│   ├── atomdance-schedule/     flat, absolute schedule interchange format
│   └── atomdance-app/          egui/eframe embedding helper
├── xtask/                      developer tooling; run via `cargo xtask`
├── guide/                      mdBook user guide (built on release tags)
└── docs/                       landing-page redirect for GitLab Pages
```

The dependency graph is strictly one-way:

```
atomdance-scene   (no GPU, no I/O)
       │
atomdance-render  (wgpu, SVG, glyph atlas)
     ↙  ↘
atomdance-viewer   atomdance-ffi   atomdance-app
```

`atomdance-scene` stays rendering-free so it can run in WASM, in tests, and
in headless analysis pipelines. If you find yourself wanting to reach for
wgpu or winit from `atomdance-scene`, stop — it belongs in a downstream
crate.

---

## Prerequisites

- A stable Rust toolchain matching the `edition` field in the
  workspace `Cargo.toml`. `rustup` handles this automatically.
- A working GPU / Vulkan stack on Linux for the viewer and any test
  that touches wgpu. You will need `VK_LAYER_PATH` and
  `LD_LIBRARY_PATH` set to point at your vulkan-loader and
  fontconfig install.
- `mdbook` only if you want to build the user guide locally.

---

## Build, test, run

From the workspace root (`atomdance-rs/`):

```bash
# Run every test in every crate (this is what CI runs).
cargo test --workspace

# Run just one crate's tests — faster while iterating.
cargo test -p atomdance-scene
cargo test -p atomdance-render
cargo test -p atomdance-ffi

# Build the FFI shared library that Python and Julia load.
cargo build --release -p atomdance-ffi
# → target/release/libatomdance_ffi.{so,dylib,dll}

# Run the demo viewer (eframe app).
cargo run -p atomdance-app

# Build the user guide locally.
cd guide && mdbook serve
```

The FFI crate always enables the `serde` feature on `atomdance-scene`, so
the release build always ships snapshot JSON support. Do not gate the FFI
on `serde` conditionally — the wrappers assume the symbol is present.

---

## What CI runs

`.gitlab-ci.yml` has four stages; anything you break here blocks merging:

| Stage     | Command                                            | When             |
|-----------|----------------------------------------------------|------------------|
| `test`    | `cargo test --workspace`                           | every push       |
| `build`   | `cargo build --release -p atomdance-ffi`           | every push       |
| `release` | `cargo build --release -p atomdance-ffi`           | tags `v*.*.*`    |
| `docs`    | `cargo doc --no-deps --workspace` + `mdbook build` | tags `v*.*.*`    |

There is **no clippy / fmt gate in CI right now**, but you are still
expected to run both locally before you open a PR:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

A clippy gate will arrive in CI eventually; do not be the person who adds
300 warnings the day it turns on.

---

## Coding conventions

### Edition, lints, panics

- **Rust 2024 edition** across the workspace. Enjoy the new features; do
  not use nightly-only syntax.
- **No `unwrap()` in library code** except where an invariant is enforced
  by construction (and then `expect("invariant: …")`, not `unwrap()`).
  Do not add to existing hot spots; do remove from them when you pass
  nearby.
- **Panics in library code are bugs** unless documented with a `# Panics`
  section in the rustdoc. FFI layer in particular *must not* panic
  across the C-ABI boundary — a panic through `extern "C"` is undefined
  behaviour. Wrap with `std::panic::catch_unwind` if you must.
- **No `println!` / `dbg!`** in library code. Use `log` macros (`info!`,
  `debug!`, `warn!`).

### Naming

- Mutation methods are explicitly named: `set_*` for instant property
  writes, `animate_*` for tweened writes, `remove_*` for deletion,
  `add_*` for construction. Never use bare setters.
- Getters are plain: `position(&self)`, not `get_position`.
- Keep **`Scene` as the single entry point for entity mutation**.
  `Trap`, `Atom`, `Shape` do not carry `&mut Scene` themselves; they
  hand IDs back out for the caller to pass in.

### Comments

- Default: no comment.
- Keep an inline comment only when it explains **why**, covers a
  non-obvious invariant, or warns about a subtle ordering requirement.
- Remove comments that restate the code or label obvious calls.
- Section headers are fine (`// Traps`). Heavy ASCII dividers are not.
- Doc comments (`///`, `//!`) are a separate category — every `pub fn`,
  `pub struct`, `pub enum`, and `pub trait` needs one, with a
  **one-line summary** and (if it isn't blindingly obvious) a usage
  example in a ```` ```rust ```` block.

### Errors

There is **no structured error channel in the FFI yet** — it is planned
but unimplemented. Until that lands:

- Inside Rust: return `Result<T, E>` with a crate-local error enum.
- At the FFI boundary: return a sentinel (`false`, `0xFFFF`,
  `0xFFFFFFFF`) and document it in the wrappers.
- Never `panic!` across `extern "C"`.

### File headers

Every source file starts with:

```rust
// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0
```

New files included.

---

## FFI conventions — read before touching `atomdance-ffi`

The C-ABI is shared with Python (ctypes) and Julia (ccall). Any change
here ripples through both wrappers and usually requires a coordinated
commit.

- **Every entry point is `extern "C"`** and takes `SceneHandle = *mut
  SharedScene` as its first argument (except `atomdance_scene_new`).
- **Slotmap keys cross as `u64`** via `KeyData::as_ffi`. Invalid IDs
  return `false` / `0`, or sentinel values like `0xFFFF` / `0xFFFFFFFF`
  depending on the call.
- **Enums cross as `u32`** with a documented fallback arm (unknown
  easing → `CubicInOut`, unknown trap kind → `Static`, etc.). The
  generated `From<u32>` impl from `enums.toml` handles the fallback
  uniformly.
- **Style constructors pack long float tuples** — `ShapeStyle` is 11
  floats + 1 `u32`. **Changing their signature is an ABI break** and
  the Python + Julia wrappers must update in lockstep. If you are
  about to do that, consider instead landing a builder API
  (`atomdance_shape_style_new`, `..._set_fill`, `..._apply`) that
  replaces the packed tuple and survives future additions.
- **Every call locks the scene with `scene.lock().unwrap()`.** Do not
  hold the lock across callbacks that might re-enter the FFI from
  another thread (they will deadlock; a poisoned mutex panics across
  the C-ABI — see above).
- **Wrappers own destruction.** If you expose a handle, expose a
  matching `*_destroy` call and document the ownership contract in
  the rustdoc.

Checklist before merging an FFI change:

- [ ] Added or updated the `extern "C"` function in `atomdance-ffi`.
- [ ] Matching change in `atomdance-python/atomdance/_ffi.py`
      (ctypes `argtypes` / `restype`).
- [ ] Matching change in `atomdance-julia/AtomDance.jl/src/AtomDance.jl`
      (`ccall` signatures).
- [ ] Python and Julia unit tests cover the new surface.
- [ ] If any struct layout or tuple-pack signature changed, bump the
      **workspace** version (`[workspace.package].version` in the root
      `Cargo.toml`). Every crate in the workspace uses
      `version.workspace = true`, so bumping there bumps them all in
      lockstep — that's the only version signal downstream wrappers
      see.

---

## Cross-language enums: the generator workflow

atomdance has enums (`Easing`, `MarkerShape`, `Layer`, `Anchor`,
`TrapKind`) that appear in Rust, Python, and Julia **and** in the FFI
`u32` dispatch. To keep them from drifting, there is one source of
truth — **`enums.toml`** — and a small code generator that writes
language-specific files.

### Layout

```
atomdance-rs/enums.toml                                     ← source of truth
atomdance-rs/xtask/                                         ← generator
atomdance-rs/crates/atomdance-scene/src/generated_enums.rs   ← generated, committed
atomdance-python/atomdance/_generated_enums.py               ← generated, committed
atomdance-julia/AtomDance.jl/src/_generated_enums.jl         ← generated, committed
```

Generated files start with a `DO NOT EDIT` banner and are committed
alongside the manifest, so a minimal checkout compiles without having
to run any code generation.

### After editing `enums.toml`

```bash
cargo xtask gen-enums
```

The generator writes into each of the three sibling repos. It prints
the path of every file it touches and skips writes for files that are
already byte-identical, so it is safe to run repeatedly. **Commit the
updated `enums.toml` and all three generated files together.**

If a sibling repo is missing, the generator prints a warning and
writes what it can. That is fine for a Rust-only checkout — just run
the generator again from a full checkout before you commit.

### CI check

CI runs (or will run):

```bash
cargo xtask gen-enums --check
```

which regenerates in memory and diffs against the committed files.
Non-zero exit means something drifted. Fix it with
`cargo xtask gen-enums` and commit the delta.

### Checklist: adding a variant to an existing enum

1. [ ] Append the variant to the `variants` array in `enums.toml`.
       **Strictly ascending `value`** — the validator enforces this so
       the derived `PartialOrd`/`Ord` stay meaningful.
2. [ ] Run `cargo xtask gen-enums`.
3. [ ] If the variant needs a hand-written method (e.g. new match arm
       in `Easing::apply`), add it in the module that `pub use`-s
       the generated type (`atomdance-scene/src/animation.rs` in that
       case). Multiple `impl` blocks on the same type are fine.
4. [ ] `cargo test --workspace` + the Python and Julia test suites.
5. [ ] Commit `enums.toml`, the three generated files, and any
       hand-written follow-up edits **in the same commit**.

### Checklist: adding a whole new enum

1. [ ] Add an `[[enum]]` block to `enums.toml` (name, repr, doc,
       default, variants).
2. [ ] Run `cargo xtask gen-enums`.
3. [ ] Re-export the Rust type from wherever it logically lives —
       typically a `pub use crate::generated_enums::<Name>;` in a
       domain module under `atomdance-scene/src/`.
4. [ ] Add it to the Python import block in
       `atomdance-python/atomdance/scene.py`.
5. [ ] Add it to the Julia `export` list in
       `atomdance-julia/AtomDance.jl/src/AtomDance.jl` (the
       `include("_generated_enums.jl")` picks up the definition
       automatically).
6. [ ] Wire it into the FFI if it crosses the boundary (`u32` arg
       with a fallback arm — the generated `From<u32>` handles the
       actual conversion).
7. [ ] Tests in all three languages.

### Language-specific name overrides

Rust variant names are PascalCase. The generator converts them to
`SCREAMING_SNAKE_CASE` for Python and `snake_case` for Julia. If the
natural conversion collides with a reserved word (e.g. `static` or
`default` in Julia), set a variant-level override:

```toml
[[enum]]
name = "TrapKind"
variants = [
    { name = "Static",  value = 0, julia_name = "static_" },
    { name = "Dynamic", value = 1 },
]
```

Set `python_name` / `julia_name` at the enum level to override the
class/type name itself (e.g. Python exposes `LayerEnum` instead of
`Layer` to avoid colliding with common imports).

### What the generator deliberately doesn't cover

- **Sum types that carry data.** `MotionProfileSpec::StaPolynomial {
  coeffs }` can't be an `IntEnum`, so it stays hand-written. Only
  C-style enums live in the manifest.
- **Methods.** `Easing::apply` is a hand-written `impl` block in
  `animation.rs`. The generator emits only the type, derives, and
  `From<repr>`.
- **Wrapper-only types.** Things like Python's `AtomDanceError` are
  not enums and do not belong in `enums.toml`.

---

## Examples — please write them

The workspace currently has **no `examples/` directories**, which is a
gap we want to close. If you add or meaningfully change a public API,
**ship a runnable example with it**. Examples are the fastest way for
users (and future you) to understand what the API is for.

Until a proper `examples/` directory lands at the workspace level, add
demonstrations by:

1. **Preferred** — contributing to `atomdance-games/` or to the
   Python/Julia examples (they run against the same library). A new
   Rust feature should land with a Python example in
   `atomdance-python/examples/` and a Julia example in
   `atomdance-julia/examples/` showing how to drive it from a
   wrapper.
2. **Rust-native demos** — put them under a crate's `examples/`
   directory (`crates/atomdance-scene/examples/` for pure scene
   demos, `crates/atomdance-app/examples/` for GUI demos). Run with
   `cargo run --example <name>`.

### Example conventions (follow these in any new example, Rust or wrapper)

- **Start with a header comment** that numbers the example (if it is
  part of a tutorial series), names it, states in one sentence what
  it builds, and lists the concepts it introduces:

  ```rust
  // 03 — Register overlay
  //
  // Show a 6×6 register with occupied/empty styling driven by a
  // bitmask, then animate a reload pattern.
  //
  // Concepts introduced:
  //   - AodArray bulk tone ops
  //   - Zone::with_grid
  //   - Scene::snapshot / restore
  ```

- **Keep it runnable end to end** — no hidden dependencies, no TODOs,
  no commented-out code. An example that does not run is worse than
  no example.
- **Prefer `apply_theme(scene, "dark")` + `fit_to_content(padding)`**
  at the end so screenshots are consistent across examples.
- **Accept a `--theme` argument** if the example produces visual
  output, so it can be re-run for each theme (see Python / Julia
  examples for the idiom).
- **Demonstrate one thing well.** If you are tempted to add a
  second concept, make it a second example.
- **Inline comments explain choices**, not mechanics. Not "create the
  scene"; but "same spacing as Zone 1 so tweezers can route between
  zones without diagonal travel."

---

## Versioning

The workspace follows [**Semantic Versioning 2.0.0**](https://semver.org/spec/v2.0.0.html):
`MAJOR.MINOR.PATCH`, bumped on:

- **MAJOR** — incompatible API or ABI change. Any `extern "C"`
  signature change, any style-tuple-pack layout change, any public
  Rust item renamed or removed.
- **MINOR** — backwards-compatible addition. New `extern "C"` entry
  point, new public item, new enum variant (remember: variants go at
  the end of `enums.toml`'s list, never reordered).
- **PATCH** — backwards-compatible fix. Bug fix, doc change,
  non-observable refactor.

Pre-1.0, we interpret the spec strictly: `0.MINOR.PATCH` where MINOR
may still break things, but we try to signal breakage via a MINOR
bump all the same.

Every crate in the workspace has `version.workspace = true`, so there
is **one version for the whole workspace**. Bump it once in
`Cargo.toml`'s `[workspace.package]` block; all five crates move
together. Downstream wrappers see a single version number.

## Commit hygiene

- **Conventional Commits:** `feat(scope)`, `fix(scope)`,
  `refactor(scope)`, `chore(scope)`, `docs(scope)`, `test(scope)`.
  Scope is usually a crate name (`feat(scene):`, `fix(ffi):`).
- **Co-author trailer** for AI-assisted work:
  `Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>`.
- **One concern per commit.** Enum regen + new variant + downstream
  match arms can go together because they must. Drive-by refactors
  are their own commit.
- **Cross-repo changes** (e.g. enum codegen) commit each repo
  separately with its own conventional-commit message. Reference the
  `atomdance-rs` commit SHA in the wrapper commits' bodies when it
  helps future archaeology.

---

## Pull request checklist

Before you open a PR:

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] If the change touches a cross-language enum:
      `cargo xtask gen-enums` and all generated files committed.
- [ ] If the change is an FFI break: Python and Julia wrappers
      updated in coordinated commits, their test suites run.
- [ ] New public APIs have rustdoc with a usage example.
- [ ] New behaviour has an example (Rust `examples/`, or Python/Julia
      example directories).
- [ ] Copyright header on any new file.

---

## Troubleshooting

**`cargo xtask gen-enums` says `atomdance-python sibling not found`.**
You are running from a checkout that is missing the sibling repos.
Clone `atomdance-python/` and `atomdance-julia/` next to
`atomdance-rs/` and regenerate.

**`cargo xtask gen-enums --check` fails but no one touched
`enums.toml`.** Someone edited a generated file by hand, or your
working tree has a partial regeneration from an interrupted run. Run
`cargo xtask gen-enums` and commit the delta.

**Viewer opens a black window / crashes on launch.** Almost always a
graphics stack issue. Check `VK_LAYER_PATH` and `LD_LIBRARY_PATH`
point at your vulkan-loader and fontconfig install.

**Python / Julia test suite fails with `symbol not found` after
pulling.** Rebuild the FFI:
`cargo build --release -p atomdance-ffi`.

---

## Where to read next

- `guide/src/` — the mdBook user guide (what external users see).
- `crates/atomdance-scene/src/lib.rs` — top-level module doc
  comment; the best entry point for reading the code.
- `enums.toml` — the cross-language enum manifest, for what crosses
  the FFI boundary.
