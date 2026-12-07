// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

// Filled polygon triangles — fan-triangulated on CPU, drawn as a triangle list.

struct Viewport {
    projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> viewport: Viewport;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(i: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = viewport.projection * vec4<f32>(i.pos, 0.0, 1.0);
    out.color = i.color;
    return out;
}

fn shade(i: VsOut) -> vec4<f32> {
    if i.color.a < 0.005 { discard; }
    return i.color;
}

// True when the target is an sRGB texture, whose hardware encode expects
// linear values (set by `shader_source`). Scene colours are sRGB, so decode
// them here and the target stores the authored value.
const SRGB_TARGET: bool = false;

fn to_target(c: vec4<f32>) -> vec4<f32> {
    if !SRGB_TARGET { return c; }
    let rgb = max(c.rgb, vec3<f32>(0.0));
    let lo = rgb / 12.92;
    let hi = pow((rgb + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(hi, lo, rgb <= vec3<f32>(0.04045)), c.a);
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    return to_target(shade(i));
}
