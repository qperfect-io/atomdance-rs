// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

// Camera image: a texture of display-ready sensor pixels stretched over its
// world rectangle, so it pans, zooms and rotates with the view.

struct Viewport {
    projection: mat4x4<f32>,
};

struct Rect {
    bounds: vec4<f32>, // min.x, min.y, max.x, max.y
    z: vec4<f32>,
};

@group(0) @binding(0) var<uniform> viewport: Viewport;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;
@group(1) @binding(2) var<uniform> rect: Rect;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let f = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));
    let world = mix(rect.bounds.xy, rect.bounds.zw, f);
    var out: VsOut;
    out.pos = viewport.projection * vec4<f32>(world, rect.z.x, 1.0);
    // Image rows run top (max y) first.
    out.uv = vec2<f32>(f.x, 1.0 - f.y);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, in.uv);
}
