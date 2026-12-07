<p align="center"><img src="logo.svg" alt="AtomDance logo" width="120"></p>

# Introduction

**atomdance** is a rendering library for neutral-atom quantum computing.  It
draws traps, atoms, and shapes on a canvas — it is not a simulator.  Your code
builds a `Scene`; atomdance renders it.

The library is written in Rust and exposed to Python and Julia through a C-ABI
FFI layer.  This guide covers the **Rust crates** directly.

## What it does

- Draws static traps (SLM sites) and dynamic tweezers (AOD traps).
- Renders atoms with configurable colour, glow, labels, and markers.
- Animates entity properties with smooth transitions (position, colour,
  opacity, zoom).
- Compiles declarative **Sequences** of pickup/move/drop operations into
  seekable timelines.
- Opens an interactive viewer window (winit + wgpu) or renders off-screen to
  RGBA buffers, PNG, SVG, or MP4 video.

## What it does not do

- No quantum simulation or gate scheduling.
- No physics validation — it draws what it's told.
- No input handling beyond built-in camera controls and hit testing.

## Crate overview

| Crate | Purpose |
|-------|---------|
| `atomdance-scene` | Pure Rust scene graph: entities, animation, timeline, camera. No rendering, no I/O. |
| `atomdance-render` | wgpu GPU backend: instanced SDF primitives, offscreen RGBA, SVG export. |
| `atomdance-viewer` | Interactive winit+wgpu window on a background thread. |
| `atomdance-ffi` | C-ABI wrapper for Python/Julia bindings. |
| `atomdance-app` | Demo viewer application (egui). |

Most users only need `atomdance-scene` and either `atomdance-viewer` (for
interactive use) or `atomdance-render` (for off-screen rendering).
