// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

struct Viewport {
    projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> viewport: Viewport;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) fill_color: vec4<f32>,
    @location(2) stroke_color: vec4<f32>,
    @location(3) stroke_width: f32,
    @location(4) glow_intensity: f32,
    @location(5) @interpolate(flat) shape: u32,
};

struct Instance {
    @location(0) center: vec2<f32>,
    @location(1) radius: f32,
    @location(2) fill_color: vec4<f32>,
    @location(3) stroke_color: vec4<f32>,
    @location(4) stroke_width: f32,
    @location(5) glow_intensity: f32,
    @location(6) glow_radius_scale: f32,
    @location(7) shape: u32,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    instance: Instance,
) -> VertexOutput {
    let x = f32(vi & 1u) * 2.0 - 1.0;
    let y = f32((vi >> 1u) & 1u) * 2.0 - 1.0;
    let uv = vec2<f32>(x, y);

    let expand = select(1.08, instance.glow_radius_scale, instance.glow_intensity > 0.0);
    let world_pos = instance.center + uv * instance.radius * expand;

    var out: VertexOutput;
    out.clip_position = viewport.projection * vec4<f32>(world_pos, 0.0, 1.0);
    out.uv = uv * expand;
    out.fill_color = instance.fill_color;
    out.stroke_color = instance.stroke_color;
    out.stroke_width = instance.stroke_width;
    out.glow_intensity = instance.glow_intensity;
    out.shape = instance.shape;
    return out;
}

// ── Marker SDFs ─────────────────────────────────────────────────
// Signed distance to each filled marker, evaluated in the quad's uv space
// (unit-circle-inscribed: |uv| ≤ ~1). Negative inside. Shapes are the matplotlib
// marker vocabulary; see `MarkerShape`.
const PI: f32 = 3.14159265359;

fn fmod_(a: f32, b: f32) -> f32 { return a - b * floor(a / b); }

fn rot2(p: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn ndot(a: vec2<f32>, b: vec2<f32>) -> f32 { return a.x * b.x - a.y * b.y; }

// iquilezles regular-polygon SDF; a vertex points toward +Y at rotation 0.
fn sd_ngon(p_in: vec2<f32>, n: f32) -> f32 {
    let an = PI / n;
    let acs = vec2<f32>(cos(an), sin(an));
    let bn = fmod_(atan2(p_in.x, p_in.y), 2.0 * an) - an;
    var p = length(p_in) * vec2<f32>(cos(bn), abs(sin(bn)));
    p = p - acs; // circumradius r = 1
    p.y = p.y + clamp(-p.y, 0.0, acs.y);
    return length(p) * sign(p.x);
}

fn sd_box(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2<f32>(0.0, 0.0))) + min(max(d.x, d.y), 0.0);
}

// Rhombus with half-diagonals `b` (vertices at (±b.x,0) and (0,±b.y)).
fn sd_rhombus(p_in: vec2<f32>, b: vec2<f32>) -> f32 {
    let p = abs(p_in);
    let h = clamp(ndot(b - 2.0 * p, b) / dot(b, b), -1.0, 1.0);
    let d = length(p - 0.5 * b * vec2<f32>(1.0 - h, 1.0 + h));
    return d * sign(p.x * b.y + p.y * b.x - b.x * b.y);
}

// A thick "+" as the union of two bars, half-thickness `t`.
fn sd_plus(p: vec2<f32>, t: f32) -> f32 {
    return min(sd_box(p, vec2<f32>(t, 1.0)), sd_box(p, vec2<f32>(1.0, t)));
}

// iquilezles 5-point star; a point toward +Y. `rf` is the inner-radius factor.
fn sd_star5(p_in: vec2<f32>, rf: f32) -> f32 {
    let k1 = vec2<f32>(0.809016994375, -0.587785252292);
    let k2 = vec2<f32>(-k1.x, k1.y);
    var p = p_in;
    p.x = abs(p.x);
    p = p - 2.0 * max(dot(k1, p), 0.0) * k1;
    p = p - 2.0 * max(dot(k2, p), 0.0) * k2;
    p.x = abs(p.x);
    p.y = p.y - 1.0;
    let ba = rf * vec2<f32>(-k1.y, k1.x) - vec2<f32>(0.0, 1.0);
    let h = clamp(dot(p, ba) / dot(ba, ba), 0.0, 1.0);
    return length(p - ba * h) * sign(p.y * ba.x - p.x * ba.y);
}

fn marker_sdf(uv: vec2<f32>, shape: u32) -> f32 {
    switch shape {
        case 1u: { return sd_box(uv, vec2<f32>(0.7, 0.7)); }              // Square
        case 2u: { return sd_rhombus(uv, vec2<f32>(1.0, 1.0)); }         // Diamond
        case 5u: { return sd_ngon(uv, 3.0); }                            // TriangleUp
        case 6u: { return sd_ngon(rot2(uv, PI), 3.0); }                  // TriangleDown
        case 7u: { return sd_ngon(rot2(uv, -PI * 0.5), 3.0); }           // TriangleLeft
        case 8u: { return sd_ngon(rot2(uv, PI * 0.5), 3.0); }            // TriangleRight
        case 9u: { return sd_rhombus(uv, vec2<f32>(0.58, 1.0)); }        // ThinDiamond
        case 10u: { return sd_ngon(uv, 5.0); }                           // Pentagon
        case 11u: { return sd_ngon(rot2(uv, PI / 6.0), 6.0); }           // Hexagon (pointy top)
        case 12u: { return sd_star5(uv, 0.42); }                         // Star
        case 13u: { return sd_plus(uv, 0.34); }                          // Plus
        case 14u: { return sd_plus(rot2(uv, PI * 0.25), 0.34); }         // X
        case 15u: { return sd_ngon(rot2(uv, PI / 8.0), 8.0); }           // Octagon (flat top)
        default: { return length(uv) - 1.0; }                            // circle fallback
    }
}

fn shade(in: VertexOutput) -> vec4<f32> {
    // Derivatives must be taken in uniform control flow: WebGPU rejects the
    // shader otherwise, though native backends let it pass. So take every one
    // here, before the per-shape branches and discards below use them.
    let dist = length(in.uv);
    let edge = fwidth(dist);
    let marker_d = marker_sdf(in.uv, in.shape);
    let marker_aa = fwidth(marker_d);

    // Crosshair marker (MarkerShape::Cross = 3) — the AOD-tweezer glyph: a faint
    // disc with an opaque "+" so it reads distinctly from an SLM trap's ring,
    // even in grayscale or as a CCD overlay.
    if in.shape == 3u {
        let d = dist;
        if d >= 1.0 { discard; }
        let bar = 0.16;
        let on_cross = abs(in.uv.x) < bar || abs(in.uv.y) < bar;
        let disc = 1.0 - smoothstep(1.0 - edge, 1.0, d);
        let a = select(in.fill_color.a * 0.30 * disc, in.fill_color.a, on_cross);
        if a < 0.005 { discard; }
        return vec4<f32>(in.fill_color.rgb, a);
    }

    // Gaussian glow mode (fluorescence look) — smooth falloff needs no AA fix.
    if in.glow_intensity > 0.0 {
        let uv = in.uv;
        let dist = length(uv);
        let sigma = in.glow_intensity;
        let gauss = exp(-(dist * dist) / (2.0 * sigma * sigma));

        let core = gauss * gauss;
        let warm = vec3<f32>(1.0, 0.95, 0.85);
        let core_shift = in.stroke_width;
        let color = mix(in.fill_color.rgb, warm, core * core_shift);
        let alpha = gauss * in.fill_color.a;

        if alpha < 0.003 { discard; }
        return vec4<f32>(color, alpha);
    }

    // Filled polygon markers — every shape except Circle (0) and Ring (4), which
    // keep the exact circle path below so their goldens don't move.
    if in.shape != 0u && in.shape != 4u {
        let d = marker_d;
        let aa = marker_aa;
        let fill = (1.0 - smoothstep(-aa, aa, d)) * in.fill_color.a;
        if in.stroke_width > 0.0 {
            // Stroke straddles the boundary (d = 0), width scaled to uv units.
            let stroke = (1.0 - smoothstep(in.stroke_width - aa, in.stroke_width + aa, abs(d)))
                       * in.stroke_color.a;
            let a = stroke + fill * (1.0 - stroke);
            if a < 0.005 { discard; }
            let rgb = (in.stroke_color.rgb * stroke + in.fill_color.rgb * fill * (1.0 - stroke)) / a;
            return vec4<f32>(rgb, a);
        }
        if fill < 0.005 { discard; }
        return vec4<f32>(in.fill_color.rgb, fill);
    }

    // `edge` (above) is the screen-pixel-aware AA band: ~1 pixel regardless of zoom.

    // Ring / stroke mode
    if in.stroke_width > 0.0 {
        let inner = 1.0 - in.stroke_width;

        let fill_alpha = (1.0 - smoothstep(inner - edge, inner, dist)) * in.fill_color.a;
        let stroke_alpha = smoothstep(inner - edge, inner, dist)
                         * (1.0 - smoothstep(1.0 - edge, 1.0, dist))
                         * in.stroke_color.a;

        let a = stroke_alpha + fill_alpha * (1.0 - stroke_alpha);
        if a < 0.005 { discard; }
        let rgb = (in.stroke_color.rgb * stroke_alpha
                 + in.fill_color.rgb * fill_alpha * (1.0 - stroke_alpha)) / a;
        return vec4<f32>(rgb, a);
    }

    // Solid filled circle
    let alpha = (1.0 - smoothstep(1.0 - edge, 1.0, dist)) * in.fill_color.a;
    if alpha < 0.005 { discard; }
    return vec4<f32>(in.fill_color.rgb, alpha);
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
