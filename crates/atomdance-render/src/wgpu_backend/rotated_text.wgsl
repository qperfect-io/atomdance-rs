// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

// Textured rotated quad for rotated text labels.
//
// Each instance is one text label pre-rasterized into the scratch atlas.
// The vertex shader places a unit quad around the label's screen-space
// center, scales it to the atlas rect size, rotates by `rotation`, and
// converts to NDC using the viewport size (passed as a uniform).

struct Uniforms {
    // Viewport size in pixels (x = width, y = height).
    viewport: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var atlas_tex: texture_2d<f32>;
@group(0) @binding(2) var atlas_samp: sampler;

struct Instance {
    // Screen-space center (origin) of the rotated label, in pixels.
    @location(0) center: vec2<f32>,
    // Half-extent of the label quad in local (unrotated) pixels.
    @location(1) half_size: vec2<f32>,
    // CCW rotation in radians.
    @location(2) rotation: f32,
    // Offset of the anchor inside the local quad, in normalized [-1,1].
    // (0,0) = centered; e.g. (-1,0) pivots around the left edge midpoint.
    @location(3) pivot: vec2<f32>,
    // UV rect of this label in the atlas texture.
    @location(4) uv_min: vec2<f32>,
    @location(5) uv_max: vec2<f32>,
    // Tint/opacity (multiplied with sampled alpha).
    @location(6) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    inst: Instance,
) -> VertexOutput {
    // Unit quad corner in [-1, 1].
    let sx = select(-1.0, 1.0, (vi & 1u) != 0u);
    let sy = select(-1.0, 1.0, ((vi >> 1u) & 1u) != 0u);
    // Local offset from anchor: shift by pivot so pivot=(0,0) means centered.
    let local = vec2<f32>(sx - inst.pivot.x, sy - inst.pivot.y) * inst.half_size;
    // Rotate CCW in math convention (Y up). Screen Y points down, so the
    // CPU side flips the sign of the angle to match user expectations.
    let c = cos(inst.rotation);
    let s = sin(inst.rotation);
    let rotated = vec2<f32>(c * local.x - s * local.y, s * local.x + c * local.y);
    let screen = inst.center + rotated;
    // Screen pixels → NDC (screen Y down, NDC Y up).
    let ndc = vec2<f32>(
        screen.x / u.viewport.x * 2.0 - 1.0,
        1.0 - screen.y / u.viewport.y * 2.0,
    );

    // UV: vi bit 0 → right, vi bit 1 → bottom (atlas Y is top-down).
    let ux = select(inst.uv_min.x, inst.uv_max.x, (vi & 1u) != 0u);
    let uy = select(inst.uv_min.y, inst.uv_max.y, ((vi >> 1u) & 1u) != 0u);

    var out: VertexOutput;
    out.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = vec2<f32>(ux, uy);
    out.color = inst.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let sample = textureSample(atlas_tex, atlas_samp, in.uv);
    // sample.rgb is premultiplied by sample.a (glyphon outputs premultiplied).
    // We tint by in.color.rgb and additionally scale alpha by in.color.a.
    let alpha = sample.a * in.color.a;
    if alpha < 0.005 { discard; }
    return vec4<f32>(sample.rgb * in.color.a, alpha);
}
