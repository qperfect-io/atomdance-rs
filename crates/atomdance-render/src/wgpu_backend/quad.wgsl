// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

struct Viewport {
    projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> viewport: Viewport;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

struct Instance {
    @location(0) min_pos: vec2<f32>,
    @location(1) max_pos: vec2<f32>,
    @location(2) color: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    instance: Instance,
) -> VertexOutput {
    let x = select(instance.min_pos.x, instance.max_pos.x, (vi & 1u) != 0u);
    let y = select(instance.min_pos.y, instance.max_pos.y, ((vi >> 1u) & 1u) != 0u);

    var out: VertexOutput;
    out.clip_position = viewport.projection * vec4<f32>(x, y, 0.0, 1.0);
    out.color = instance.color;
    return out;
}

fn shade(in: VertexOutput) -> vec4<f32> {
    if in.color.a < 0.005 { discard; }
    return in.color;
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
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return to_target(shade(in));
}
