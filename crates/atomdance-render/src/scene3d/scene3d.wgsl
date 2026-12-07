// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

// Vertex stages for the 3D renderer. The fragment side (`shade`, marker SDFs,
// `to_target`, `fs_main`) is appended from `circle.wgsl` at build time, so
// traps and markers shade exactly as in 2D.

struct View3d {
    view_proj: mat4x4<f32>,
    // World-space camera axes, for billboards.
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
};

@group(0) @binding(0) var<uniform> view3d: View3d;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) fill_color: vec4<f32>,
    @location(2) stroke_color: vec4<f32>,
    @location(3) stroke_width: f32,
    @location(4) glow_intensity: f32,
    @location(5) @interpolate(flat) shape: u32,
    // World position on the quad and the instance radius, for atom depth.
    @location(6) world: vec3<f32>,
    @location(7) @interpolate(flat) radius: f32,
};

struct Instance {
    @location(0) center: vec3<f32>,
    @location(1) radius: f32,
    @location(2) fill_color: vec4<f32>,
    @location(3) stroke_color: vec4<f32>,
    @location(4) stroke_width: f32,
    @location(5) glow_intensity: f32,
    @location(6) glow_radius_scale: f32,
    @location(7) shape: u32,
};

fn corner(vi: u32) -> vec2<f32> {
    return vec2<f32>(f32(vi & 1u) * 2.0 - 1.0, f32((vi >> 1u) & 1u) * 2.0 - 1.0);
}

fn expand_of(i: Instance) -> f32 {
    return select(1.08, i.glow_radius_scale, i.glow_intensity > 0.0);
}

fn vertex_out(i: Instance, world: vec3<f32>, uv: vec2<f32>) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = view3d.view_proj * vec4<f32>(world, 1.0);
    out.uv = uv;
    out.fill_color = i.fill_color;
    out.stroke_color = i.stroke_color;
    out.stroke_width = i.stroke_width;
    out.glow_intensity = i.glow_intensity;
    out.shape = i.shape;
    out.world = world;
    out.radius = i.radius;
    return out;
}

// Atoms: a quad that always faces the camera.
@vertex
fn vs_billboard(@builtin(vertex_index) vi: u32, i: Instance) -> VertexOutput {
    let uv = corner(vi);
    let e = expand_of(i);
    let offset = (view3d.cam_right.xyz * uv.x + view3d.cam_up.xyz * uv.y) * i.radius * e;
    return vertex_out(i, i.center + offset, uv * e);
}

// Traps: a quad lying in the scene's xy plane at the trap's z ("Saturn ring").
@vertex
fn vs_flat(@builtin(vertex_index) vi: u32, i: Instance) -> VertexOutput {
    let uv = corner(vi);
    let e = expand_of(i);
    return vertex_out(i, i.center + vec3<f32>(uv * i.radius * e, 0.0), uv * e);
}

// Trap bodies: a unit cylinder mesh scaled per instance, standing on the xy
// plane. A zero inner radius makes it solid.
struct CylinderInstance {
    @location(2) center: vec3<f32>,
    @location(3) outer_radius: f32,
    @location(4) inner_radius: f32,
    @location(5) half_height: f32,
    @location(6) color: vec4<f32>,
};

struct CylinderOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
};

// `at` = (cos u, sin u, w, s): w picks the inner (0) or outer (1) wall, s the
// bottom (-1) or top (+1).
@vertex
fn vs_cylinder(@location(0) at: vec4<f32>, @location(1) normal: vec3<f32>, i: CylinderInstance) -> CylinderOutput {
    let r = mix(i.inner_radius, i.outer_radius, at.z);
    let world = i.center + vec3<f32>(r * at.x, r * at.y, i.half_height * at.w);
    var out: CylinderOutput;
    out.clip_position = view3d.view_proj * vec4<f32>(world, 1.0);
    out.normal = normal;
    out.color = i.color;
    return out;
}

// Guide lines (floor grid, camera outlines): flat colour, no lighting.
struct LineOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> LineOutput {
    var out: LineOutput;
    out.clip_position = view3d.view_proj * vec4<f32>(position, 1.0);
    out.color = color;
    return out;
}

// Diffuse + specular shading for a normal in view space (x right, y up,
// z towards the viewer). Shared by atom spheres and trap cylinders.
fn lit(color: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let l = normalize(vec3<f32>(-0.4, 0.6, 0.7));
    let h = normalize(l + vec3<f32>(0.0, 0.0, 1.0));
    let diffuse = max(dot(n, l), 0.0);
    let spec = pow(max(dot(n, h), 0.0), 32.0);
    return color * (0.35 + 0.65 * diffuse) + vec3<f32>(0.35 * spec);
}

//__CIRCLE_FRAGMENT__

@fragment
fn fs_line(in: LineOutput) -> @location(0) vec4<f32> {
    return to_target(in.color);
}

@fragment
fn fs_cylinder(in: CylinderOutput) -> @location(0) vec4<f32> {
    // Flat caps keep the exact theme colour, so from above a trap looks as it
    // does in 2D; only the walls are lit, to show the height.
    if abs(in.normal.z) > 0.5 {
        return to_target(in.color);
    }
    let right = view3d.cam_right.xyz;
    let up = view3d.cam_up.xyz;
    let n = normalize(in.normal);
    let n_view = vec3<f32>(dot(n, right), dot(n, up), dot(n, cross(right, up)));
    return to_target(vec4<f32>(lit(in.color.rgb, n_view), in.color.a));
}

// Plain circular atoms without glow become lit spheres; markers and glowing
// atoms keep their 2D look on the billboard.
fn shade_atom(in: VertexOutput) -> vec4<f32> {
    // Derivatives before `shade`, which may discard.
    let dist = length(in.uv);
    let edge = fwidth(dist);
    let base = shade(in);
    if in.shape != 0u || in.glow_intensity > 0.0 {
        return base;
    }
    let n = vec3<f32>(in.uv, sqrt(max(1.0 - dist * dist, 0.0)));
    var rgb = lit(in.fill_color.rgb, n);
    if in.stroke_width > 0.0 {
        let inner = 1.0 - in.stroke_width;
        let s = smoothstep(inner - edge, inner, dist) * in.stroke_color.a;
        rgb = mix(rgb, in.stroke_color.rgb, s);
    }
    return vec4<f32>(rgb, base.a);
}

struct AtomOutput {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// Depth of the sphere's surface under this pixel rather than of the flat
// quad, so a disc or ring cutting through an atom meets it along a curve.
// Markers and glows stay at the quad's depth.
fn atom_output(in: VertexOutput, c: vec4<f32>) -> AtomOutput {
    var bulge = 0.0;
    if in.shape == 0u && in.glow_intensity <= 0.0 {
        bulge = in.radius * sqrt(max(1.0 - dot(in.uv, in.uv), 0.0));
    }
    // Towards the viewer: right × up.
    let back = cross(view3d.cam_right.xyz, view3d.cam_up.xyz);
    let clip = view3d.view_proj * vec4<f32>(in.world + back * bulge, 1.0);
    var out: AtomOutput;
    out.color = to_target(c);
    out.depth = clamp(clip.z / clip.w, 0.0, 1.0);
    return out;
}

// The solid part writes depth so rings behind an atom are hidden; the soft
// part (edges, glow, faded atoms) blends on top without writing depth.
@fragment
fn fs_atom_core(in: VertexOutput) -> AtomOutput {
    let c = shade_atom(in);
    if c.a < 0.5 { discard; }
    return atom_output(in, c);
}

@fragment
fn fs_atom_soft(in: VertexOutput) -> AtomOutput {
    let c = shade_atom(in);
    if c.a >= 0.5 { discard; }
    return atom_output(in, c);
}
