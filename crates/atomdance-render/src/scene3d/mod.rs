// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! 3D rendering of a scene from any camera (feature `3d`).
//!
//! The 2D [`SceneRenderer`](crate::SceneRenderer) flattens everything onto the
//! `z = 0` plane. This renderer keeps each entity at its real position and
//! draws it from a caller-supplied view and projection, so the same scene can
//! be orbited on a desktop or viewed per eye in a headset:
//!
//! - atoms are lit spheres (markers and glowing atoms keep their 2D look, on a
//!   quad that always faces the camera);
//! - traps, tweezers and AOD spots lie in the scene's `xy` plane at their own
//!   height ("Saturn rings"). Ring traps become hollow cylinders and filled
//!   discs solid ones, so they keep some thickness seen edge-on;
//!   glowing traps and non-circular markers stay flat, shaded exactly like
//!   the 2D trap circles;
//! - a depth buffer makes atoms hide the far side of their rings.
//!
//! Shapes, text, trails and the HUD are not drawn yet.
//!
//! ```no_run
//! use atomdance_render::scene3d::{Camera3d, RenderData3d, Renderer3d};
//! use atomdance_scene::{Atom, Scene};
//! use glam::camera::rh::{proj::directx::perspective, view::look_at_mat4};
//! use glam::Vec3;
//!
//! let mut scene = Scene::new();
//! scene.add_atom(Atom::new(Vec3::new(0.0, 0.0, 1.0)));
//!
//! let (device, queue) = atomdance_render::create_headless_device();
//! let mut renderer = Renderer3d::new(&device, atomdance_render::OFFSCREEN_FORMAT, 4);
//!
//! // Look at the origin from above and to the side, with a 45° field of view.
//! let camera = Camera3d {
//!     view: look_at_mat4(Vec3::new(0.0, -8.0, 6.0), Vec3::ZERO, Vec3::Z),
//!     proj: perspective(45f32.to_radians(), 1.0, 0.1, 100.0),
//! };
//! let data = RenderData3d::extract(&scene);
//! let rgba = renderer.render_to_rgba(&device, &queue, &data, &camera, 256, 256);
//! assert_eq!(rgba.len(), 256 * 256 * 4);
//! ```

use std::mem;

use atomdance_scene::helpers::marker_polygon;
use atomdance_scene::{Color, MarkerShape, Scene, Shape, ShapeKind};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};

use crate::wgpu_backend::text_pipeline::{place_text_items, GlyphonTextRenderer};
use crate::wgpu_backend::{
    atom_to_circle, drawn_shapes, extract_shape, read_rgba, readback_buffer, scene_labels, shader_source, target_clear,
    trap_to_circle, CircleInstance, GrowBuffer,
};
use crate::TextItem;

/// The depth buffer's format, for [`Renderer3d::render_with`] environments.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// One atom or trap as the GPU draws it: the 2D [`CircleInstance`] with a
/// full 3D centre.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub struct Instance3d {
    /// Centre in world units.
    pub center: [f32; 3],
    /// Radius in world units.
    pub radius: f32,
    /// Fill colour, RGBA.
    pub fill_color: [f32; 4],
    /// Border colour, RGBA.
    pub stroke_color: [f32; 4],
    /// Stroke width as a fraction of the radius (glow core shift when glowing).
    pub stroke_width: f32,
    /// Glow strength (0 = no glow).
    pub glow_intensity: f32,
    /// Glow extent as a multiple of the radius.
    pub glow_radius_scale: f32,
    /// `MarkerShape as u32`.
    pub shape: u32,
}

impl Instance3d {
    fn from_circle(c: CircleInstance, center: Vec3) -> Self {
        Self {
            center: center.to_array(),
            radius: c.radius,
            fill_color: c.fill_color,
            stroke_color: c.stroke_color,
            stroke_width: c.stroke_width,
            glow_intensity: c.glow_intensity,
            glow_radius_scale: c.glow_radius_scale,
            shape: c.shape,
        }
    }
}

/// The solid body of a trap: its marker outline raised into a short upright
/// prism on the scene's `xy` plane. A circle gives a cylinder; a square,
/// star, … give prisms of that outline. Hollow (`inner_radius > 0`) for
/// outlined markers such as ring traps, solid (`inner_radius = 0`) for filled
/// ones such as tweezer discs.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub struct Cylinder3d {
    /// Centre of the body, halfway up its height.
    pub center: [f32; 3],
    /// Size of the outline: the marker's radius, as in 2D.
    pub outer_radius: f32,
    /// Size of the hole, on the same outline scaled down.
    pub inner_radius: f32,
    /// Half the body height, in world units.
    pub half_height: f32,
    /// Body colour, RGBA.
    pub color: [f32; 4],
    /// The outline, as `MarkerShape as u32`. `Cross` is the bars of the AOD
    /// glyph; its faint disc is a separate circle body.
    pub shape: u32,
}

/// A coloured vertex: one end of a line segment ([`RenderData3d::lines`],
/// in pairs) or one corner of a flat triangle ([`RenderData3d::shapes`],
/// in threes).
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub struct Vertex3d {
    /// Position in world units.
    pub position: [f32; 3],
    /// Vertex colour, RGBA.
    pub color: [f32; 4],
}

impl Vertex3d {
    /// A vertex at `position` with `color`.
    pub fn new(position: Vec3, color: [f32; 4]) -> Self {
        Self { position: position.to_array(), color }
    }
}

/// Longest atom trail drawn, in segments; longer ones are downsampled.
const MAX_TRAIL_SEGMENTS: usize = 512;

/// Lift a 2D shape to its height: its 2D geometry (the 2D renderer's own
/// tessellation, so strokes, dashes and arrowheads match) as triangles at the
/// shape's `z`.
fn push_flat_shape(out: &mut Vec<Vertex3d>, shape: &Shape) {
    let z = match &shape.kind {
        ShapeKind::Rect { min, .. } => min.z,
        ShapeKind::Circle { center, .. } => center.z,
        ShapeKind::Polygon { vertices } => vertices.first().map_or(0.0, |v| v.z),
        ShapeKind::Line { points, .. } => points.first().map_or(0.0, |v| v.z),
        ShapeKind::Arrow { from, .. } => from.z,
        ShapeKind::Text { .. } => return,
    };
    let (mut quads, mut tris) = (Vec::new(), Vec::new());
    extract_shape(shape, &mut quads, &mut tris);
    let at = |x: f32, y: f32, color: [f32; 4]| Vertex3d::new(Vec3::new(x, y, z), color);
    for q in quads {
        let ([x0, y0], [x1, y1]) = (q.min_pos, q.max_pos);
        out.extend([at(x0, y0, q.color), at(x1, y0, q.color), at(x1, y1, q.color)]);
        out.extend([at(x0, y0, q.color), at(x1, y1, q.color), at(x0, y1, q.color)]);
    }
    out.extend(tris.iter().map(|t| at(t.pos[0], t.pos[1], t.color)));
}

/// How far AOD tone lines reach from the anchor in 3D, in world units.
const TONE_LINE_REACH: f32 = 200.0;

/// Half-height of a trap body, as a fraction of its radius.
const CYLINDER_HALF_HEIGHT: f32 = 0.08;

/// Segments around a round trap body.
const CYLINDER_SEGMENTS: u32 = 48;

/// Number of `MarkerShape` values, one body mesh each.
const MARKER_SHAPES: usize = 16;

/// What the 3D renderer draws for one frame, in world coordinates.
///
/// Extract it after `seek`/`advance` so it reflects the cursor. One extraction
/// serves any number of views (both eyes of a headset, for instance).
#[derive(Clone, Debug, Default)]
pub struct RenderData3d {
    /// Visible atoms.
    pub atoms: Vec<Instance3d>,
    /// Flat parts of visible traps, tweezers and AOD spots: the faces of
    /// discs, the interior fill of rings, glows and non-circular markers.
    pub traps: Vec<Instance3d>,
    /// Solid bodies of traps (all but glowing ones).
    pub cylinders: Vec<Cylinder3d>,
    /// Flat scene shapes, overlays (move paths, gate outlines) and zones on
    /// the background and default layers, as triangles lying at each shape's
    /// height. Drawn before the traps' translucent parts.
    pub shapes: Vec<Vertex3d>,
    /// As [`shapes`](Self::shapes), for the foreground and overlay layers,
    /// drawn after everything else.
    pub overlays: Vec<Vertex3d>,
    /// One-pixel line segments, as pairs of ends: atom trails, plus guides a
    /// host adds, such as a floor grid or a camera outline.
    pub lines: Vec<Vertex3d>,
    /// Text anchored in the scene (text shapes, gate names, atom and trap
    /// labels), each with the height it sits at. Drawn facing the viewer, at
    /// its world size, over the scene.
    pub labels: Vec<(TextItem, f32)>,
    /// The scene's background colour (sRGB, RGBA).
    pub background: [f32; 4],
}

impl RenderData3d {
    /// Collect the visible atoms, traps and AOD spots of `scene`, with styles
    /// resolved against its theme.
    pub fn extract(scene: &Scene) -> Self {
        let mut data = Self { background: scene.background().to_array(), ..Self::default() };
        for (_, trap) in scene.traps() {
            if trap.visible {
                let style = scene.resolve_trap_style(trap);
                data.push_trap(Instance3d::from_circle(trap_to_circle(trap, &style), trap.position));
            }
        }
        // AOD spots draw like tweezers styled by their AOD, as in 2D.
        for (_, aod) in scene.aods() {
            if !aod.enabled || !aod.visible {
                continue;
            }
            for trap in crate::wgpu_backend::aod_spot_traps(aod) {
                let style = scene.resolve_trap_style(&trap);
                data.push_trap(Instance3d::from_circle(trap_to_circle(&trap, &style), trap.position));
            }
            if aod.tone_lines {
                // No single view extent in 3D: reach well past the array.
                let reach = Vec2::splat(TONE_LINE_REACH);
                let a = aod.anchor.truncate();
                for line in crate::wgpu_backend::tone_lines(scene, aod, a - reach, a + reach, 0.0) {
                    push_flat_shape(&mut data.shapes, &line);
                }
            }
        }

        for (_, atom) in scene.atoms() {
            if atom.visible {
                let style = scene.resolve_atom_style(atom);
                data.atoms.push(Instance3d::from_circle(atom_to_circle(atom, &style), atom.position));
            }
        }

        data.labels = scene_labels(scene);

        // Shapes, then the transient overlays (move paths, gate outlines),
        // each flat at its own height. Their text is in `labels`.
        for shape in drawn_shapes(scene) {
            let out = if shape.style.layer.draws_under_entities() { &mut data.shapes } else { &mut data.overlays };
            push_flat_shape(out, shape);
        }

        // Atom trails, fading in from their oldest point, as in 2D.
        for (id, trail) in scene.trajectories() {
            let color = scene.atom(*id).map_or(Color::WHITE, |a| scene.resolve_atom_style(a).color);
            let stride = trail.len().div_ceil(MAX_TRAIL_SEGMENTS).max(1);
            let points: Vec<Vec3> = trail.iter().step_by(stride).chain(trail.last()).copied().collect();
            let n = points.len().saturating_sub(1).max(1) as f32;
            for (i, pair) in points.windows(2).enumerate() {
                let alpha = |k: usize| color.with_alpha(k as f32 / n * 0.5).to_array();
                data.lines.push(Vertex3d::new(pair[0], alpha(i)));
                data.lines.push(Vertex3d::new(pair[1], alpha(i + 1)));
            }
        }
        data
    }

    /// Give a trap its thickness: an outlined marker (a ring trap) becomes a
    /// hollow body, the stroke band raised; a filled one (a tweezer disc) a
    /// solid body. The AOD cross is a faint solid disc with raised bars. Glows
    /// have no edge to raise and stay flat.
    fn push_trap(&mut self, flat: Instance3d) {
        if flat.glow_intensity > 0.0 {
            self.traps.push(flat);
            return;
        }
        let r = flat.radius;
        let half_height = r * CYLINDER_HALF_HEIGHT;
        let body = |shape: MarkerShape, inner_radius: f32, half_height: f32, color: [f32; 4]| Cylinder3d {
            center: flat.center,
            outer_radius: r,
            inner_radius,
            half_height,
            color,
            shape: shape as u32,
        };
        match MarkerShape::from(flat.shape) {
            MarkerShape::Cross => {
                // As the 2D glyph: the disc at 30 % of the colour's alpha, the
                // bars opaque and a little taller so their tops stay visible.
                let [cr, cg, cb, ca] = flat.fill_color;
                self.cylinders.push(body(MarkerShape::Circle, 0.0, half_height, [cr, cg, cb, ca * 0.3]));
                self.cylinders.push(body(MarkerShape::Cross, 0.0, half_height * 1.3, flat.fill_color));
            }
            shape if flat.stroke_width > 0.0 => {
                self.cylinders.push(body(shape, r * (1.0 - flat.stroke_width), half_height, flat.stroke_color));
                if flat.fill_color[3] > 0.0 {
                    // The interior only; the body replaces the stroke band.
                    self.traps.push(Instance3d { stroke_color: [0.0; 4], ..flat });
                }
            }
            shape => self.cylinders.push(body(shape, 0.0, half_height, flat.fill_color)),
        }
    }

    /// Axis-aligned box `(min, max)` enclosing every atom and trap including
    /// its radius, or `None` when there is nothing to draw. Use it to frame the
    /// scene with a camera.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let circles = self.atoms.iter().chain(&self.traps).map(|i| (i.center, i.radius));
        let cylinders = self.cylinders.iter().map(|c| (c.center, c.outer_radius));
        circles.chain(cylinders).fold(None, |acc, (c, r)| {
            let c = Vec3::from_array(c);
            let (lo, hi) = (c - Vec3::splat(r), c + Vec3::splat(r));
            Some(match acc {
                None => (lo, hi),
                Some((min, max)) => (min.min(lo), max.max(hi)),
            })
        })
    }
}

/// A view onto the scene: world → view and view → clip matrices.
///
/// Use right-handed matrices with a `0..1` depth range, e.g. `glam`'s
/// `camera::rh::view::look_at_mat4` and `camera::rh::proj::directx::perspective`.
/// For a headset, build one per eye from its pose and field of view.
///
/// The view may scale the scene (a headset showing micrometres as
/// millimetres, say); sizes on screen follow it.
#[derive(Clone, Copy, Debug)]
pub struct Camera3d {
    /// World-to-view transform.
    pub view: Mat4,
    /// View-to-clip projection.
    pub proj: Mat4,
}

impl Camera3d {
    /// The camera's right and up directions in the scene, unit length.
    fn right_up(&self) -> (Vec3, Vec3) {
        // The view matrix's first two rows are those axes, scaled by any scale
        // the view applies.
        let v = self.view;
        let right = Vec3::new(v.x_axis.x, v.y_axis.x, v.z_axis.x);
        let up = Vec3::new(v.x_axis.y, v.y_axis.y, v.z_axis.y);
        (right.normalize_or(Vec3::X), up.normalize_or(Vec3::Y))
    }

    /// How much the view scales the scene: view-space units per scene unit.
    fn scale(&self) -> f32 {
        let v = self.view;
        Vec3::new(v.x_axis.y, v.y_axis.y, v.z_axis.y).length()
    }
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct ViewUniform {
    view_proj: [[f32; 4]; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
}

impl ViewUniform {
    fn new(camera: &Camera3d) -> Self {
        let (right, up) = camera.right_up();
        Self {
            view_proj: (camera.proj * camera.view).to_cols_array_2d(),
            cam_right: right.extend(0.0).to_array(),
            cam_up: up.extend(0.0).to_array(),
        }
    }
}

/// How a pipeline uses the depth buffer.
#[derive(Clone, Copy)]
enum Depth {
    /// Test and write: solid surfaces.
    Write,
    /// Test only: translucent parts blending over what is already drawn.
    Test,
    /// Write depth, no colour: the first pass of a translucent cylinder.
    Only,
    /// Draw only where depth equals the stored value: the nearest surface
    /// laid down by [`Depth::Only`].
    Front,
}

/// Lazily-sized depth and multisampled colour targets.
struct Targets {
    width: u32,
    height: u32,
    depth: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
}

/// GPU resources for drawing [`RenderData3d`] from a [`Camera3d`].
pub struct Renderer3d {
    format: wgpu::TextureFormat,
    sample_count: u32,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    atom_core: wgpu::RenderPipeline,
    atom_soft: wgpu::RenderPipeline,
    rings: wgpu::RenderPipeline,
    cylinders_opaque: wgpu::RenderPipeline,
    cylinders_depth: wgpu::RenderPipeline,
    cylinders_translucent: wgpu::RenderPipeline,
    cylinder_vertices: wgpu::Buffer,
    /// Vertex range of each marker shape's body mesh in `cylinder_vertices`.
    body_meshes: [std::ops::Range<u32>; MARKER_SHAPES],
    quad_instances: GrowBuffer,
    cylinder_instances: GrowBuffer,
    line_pipeline: wgpu::RenderPipeline,
    flat_pipeline: wgpu::RenderPipeline,
    /// Lines, then flat shapes, then overlays.
    flat_vertices: GrowBuffer,
    /// Created on the first frame with labels.
    text: Option<GlyphonTextRenderer>,
    /// Cylinders reordered opaque-first, reused across frames.
    cylinder_order: Vec<Cylinder3d>,
    targets: Option<Targets>,
}

/// One vertex of the unit cylinder mesh, scaled per instance by the shader.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct CylinderVertex {
    /// `(cos u, sin u, w, s)`: angle `u` around the axis, `w` 0 on the inner
    /// wall and 1 on the outer, `s` −1 at the bottom and +1 at the top.
    at: [f32; 4],
    /// Outward normal.
    normal: [f32; 3],
}

/// A trap body's outline at unit size, counter-clockwise, and whether its
/// walls shade smoothly (round) or per face (polygons).
fn body_outline(shape: MarkerShape) -> (Vec<Vec2>, bool) {
    use std::f32::consts::TAU;
    let polygon = match shape {
        MarkerShape::Circle | MarkerShape::Ring => None,
        // The bars of the AOD glyph: a "+" of half-thickness 0.16, matching
        // the 2D shader.
        MarkerShape::Cross => {
            let (l, t) = (1.0, 0.16);
            Some(
                [(t, t), (t, l), (-t, l), (-t, t), (-l, t), (-l, -t), (-t, -t), (-t, -l), (t, -l), (t, -t), (l, -t), (l, t)]
                    .map(|(x, y)| Vec2::new(x, y))
                    .to_vec(),
            )
        }
        other => marker_polygon(other, Vec3::ZERO, 1.0).map(|vs| vs.iter().map(|v| v.truncate()).collect()),
    };
    match polygon {
        Some(outline) => (outline, false),
        None => {
            let n = CYLINDER_SEGMENTS;
            ((0..n).map(|i| Vec2::from_angle(i as f32 / n as f32 * TAU)).collect(), true)
        }
    }
}

/// Triangle list for a hollow prism on `outline` (outer and inner walls, top
/// and bottom bands), wound counter-clockwise seen from outside so back faces
/// cull. With `inner_radius = 0` the inner wall collapses and the bands become
/// solid caps, giving a solid body from the same mesh; that needs an outline
/// every point of which sees the centre, which all marker outlines do.
fn body_mesh(outline: &[Vec2], smooth: bool) -> Vec<CylinderVertex> {
    // Sample sizes for checking the winding; any hollow shape works.
    let place = |at: [f32; 4]| {
        let r = 0.5 + 0.5 * at[2];
        Vec3::new(r * at[0], r * at[1], 0.5 * at[3])
    };
    let mut out = Vec::with_capacity(outline.len() * 4 * 6);
    // `radial` is +1 for the outer wall, -1 for the inner one and 0 for the
    // flat caps. Round walls get per-vertex radial normals so they shade
    // smoothly; polygon walls keep their face normal.
    let mut quad = |a: [f32; 4], b: [f32; 4], c: [f32; 4], d: [f32; 4], face: Vec3, radial: f32| {
        let normal = |at: [f32; 4]| {
            if radial != 0.0 && smooth { radial * Vec3::new(at[0], at[1], 0.0) } else { face }
        };
        for [p, q, r] in [[a, b, c], [a, c, d]] {
            let facing = (place(q) - place(p)).cross(place(r) - place(p)).dot(face);
            let tri = if facing >= 0.0 { [p, q, r] } else { [p, r, q] };
            out.extend(tri.map(|at| CylinderVertex { at, normal: normal(at).to_array() }));
        }
    };
    let n = outline.len();
    for i in 0..n {
        let (p0, p1) = (outline[i], outline[(i + 1) % n]);
        let edge = p1 - p0;
        let wall = Vec3::new(edge.y, -edge.x, 0.0).normalize_or_zero();
        let v = |p: Vec2, w: f32, z: f32| [p.x, p.y, w, z];
        // Outer wall, inner wall (facing the axis), top, bottom.
        quad(v(p0, 1.0, -1.0), v(p1, 1.0, -1.0), v(p1, 1.0, 1.0), v(p0, 1.0, 1.0), wall, 1.0);
        quad(v(p0, 0.0, -1.0), v(p1, 0.0, -1.0), v(p1, 0.0, 1.0), v(p0, 0.0, 1.0), -wall, -1.0);
        quad(v(p0, 0.0, 1.0), v(p1, 0.0, 1.0), v(p1, 1.0, 1.0), v(p0, 1.0, 1.0), Vec3::Z, 0.0);
        quad(v(p0, 0.0, -1.0), v(p1, 0.0, -1.0), v(p1, 1.0, -1.0), v(p0, 1.0, -1.0), -Vec3::Z, 0.0);
    }
    out
}

impl Renderer3d {
    /// Create a renderer drawing into `format` targets with `sample_count`
    /// MSAA samples. 1 and 4 are supported everywhere; other counts must be
    /// supported by the device (see [`usable_msaa_mask`](crate::usable_msaa_mask)).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, sample_count: u32) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("atomdance_3d_view"),
            size: mem::size_of::<ViewUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atomdance_3d_view_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atomdance_3d_view_bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("atomdance_3d_layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let circle = include_str!("../wgpu_backend/circle.wgsl");
        let fragment = circle
            .find("// ── Marker SDFs")
            .map(|at| &circle[at..])
            .expect("circle.wgsl keeps its `// ── Marker SDFs` section marker");
        let source = include_str!("scene3d.wgsl").replace("//__CIRCLE_FRAGMENT__", fragment);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atomdance_3d"),
            source: wgpu::ShaderSource::Wgsl(shader_source(&source, format).into()),
        });

        let pipeline = |label: &str,
                        vs: &str,
                        fs: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout>],
                        primitive: wgpu::PrimitiveState,
                        depth: Depth| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive,
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(matches!(depth, Depth::Write | Depth::Only)),
                    depth_compare: Some(match depth {
                        Depth::Front => wgpu::CompareFunction::LessEqual,
                        _ => wgpu::CompareFunction::Less,
                    }),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: sample_count, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: match depth {
                            Depth::Only => wgpu::ColorWrites::empty(),
                            _ => wgpu::ColorWrites::ALL,
                        },
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let quads = [Some(wgpu::VertexBufferLayout {
            array_stride: mem::size_of::<Instance3d>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3, 1 => Float32, 2 => Float32x4, 3 => Float32x4,
                4 => Float32, 5 => Float32, 6 => Float32, 7 => Uint32,
            ],
        })];
        let strip = wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() };
        let atom_core = pipeline("atomdance_3d_atom_core", "vs_billboard", "fs_atom_core", &quads, strip, Depth::Write);
        let atom_soft = pipeline("atomdance_3d_atom_soft", "vs_billboard", "fs_atom_soft", &quads, strip, Depth::Test);
        let rings = pipeline("atomdance_3d_rings", "vs_flat", "fs_main", &quads, strip, Depth::Test);

        let cylinder_layout = [
            Some(wgpu::VertexBufferLayout {
                array_stride: mem::size_of::<CylinderVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x3],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: mem::size_of::<Cylinder3d>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    2 => Float32x3, 3 => Float32, 4 => Float32, 5 => Float32, 6 => Float32x4,
                ],
            }),
        ];
        // Back faces are culled so a translucent cylinder does not blend with
        // its own far side.
        let solid = wgpu::PrimitiveState { cull_mode: Some(wgpu::Face::Back), ..Default::default() };
        let cylinders_opaque =
            pipeline("atomdance_3d_cylinders_opaque", "vs_cylinder", "fs_cylinder", &cylinder_layout, solid, Depth::Write);
        let cylinders_depth =
            pipeline("atomdance_3d_cylinders_depth", "vs_cylinder", "fs_cylinder", &cylinder_layout, solid, Depth::Only);
        let cylinders_translucent =
            pipeline("atomdance_3d_cylinders_translucent", "vs_cylinder", "fs_cylinder", &cylinder_layout, solid, Depth::Front);

        let line_layout = [Some(wgpu::VertexBufferLayout {
            array_stride: mem::size_of::<Vertex3d>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
        })];
        let lines = wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::LineList, ..Default::default() };
        let line_pipeline = pipeline("atomdance_3d_lines", "vs_line", "fs_line", &line_layout, lines, Depth::Test);
        // Flat shapes are seen from both sides: no culling.
        let triangles = wgpu::PrimitiveState::default();
        let flat_pipeline = pipeline("atomdance_3d_flat", "vs_line", "fs_line", &line_layout, triangles, Depth::Test);

        let mut mesh = Vec::new();
        let body_meshes = std::array::from_fn(|shape| {
            let start = mesh.len() as u32;
            let (outline, smooth) = body_outline(MarkerShape::from(shape as u32));
            mesh.extend(body_mesh(&outline, smooth));
            start..mesh.len() as u32
        });
        Self {
            format,
            sample_count,
            uniform,
            bind_group,
            atom_core,
            atom_soft,
            rings,
            cylinders_opaque,
            cylinders_depth,
            cylinders_translucent,
            cylinder_vertices: wgpu::util::DeviceExt::create_buffer_init(device, &wgpu::util::BufferInitDescriptor {
                label: Some("atomdance_3d_cylinder_vertices"),
                contents: bytemuck::cast_slice(&mesh),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            body_meshes,
            quad_instances: GrowBuffer::new(device, "atomdance_3d_instances", 1024),
            cylinder_instances: GrowBuffer::new(device, "atomdance_3d_instances", 1024),
            line_pipeline,
            flat_pipeline,
            flat_vertices: GrowBuffer::new(device, "atomdance_3d_instances", 1024),
            cylinder_order: Vec::new(),
            text: None,
            targets: None,
        }
    }

    /// Draw `data.labels` over the finished image, in a pass of their own on
    /// the resolved target (glyphs are already anti-aliased). Each label sits
    /// at its world size for its depth, so it shrinks with distance like the
    /// scene around it.
    // shortcut: labels draw on top of the scene, not hidden behind nearer
    // geometry, and always horizontal; test them against depth and rotate
    // them if that shows.
    #[allow(clippy::too_many_arguments)]
    fn draw_labels(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        data: &RenderData3d,
        camera: &Camera3d,
        target: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        if data.labels.is_empty() {
            return;
        }
        let view_proj = camera.proj * camera.view;
        let (w, h) = (width as f32, height as f32);
        let items = place_text_items(
            data.labels.iter().map(|(item, _)| item),
            w,
            h,
            device.limits().max_texture_dimension_2d,
            |i, item| {
                let z = data.labels[i].1;
                let clip = view_proj * glam::Vec4::new(item.x, item.y, z, 1.0);
                // Behind the eye.
                if clip.w <= 1e-6 {
                    return None;
                }
                let x = (clip.x / clip.w + 1.0) * 0.5 * w;
                let y = (1.0 - clip.y / clip.w) * 0.5 * h;
                Some((x, y, h * camera.proj.y_axis.y.abs() * 0.5 / clip.w * camera.scale()))
            },
        );
        let items: Vec<_> = items.into_iter().map(|mut it| { it.rotation = 0.0; it }).collect();
        let format = self.format;
        let text = self.text.get_or_insert_with(|| GlyphonTextRenderer::new(device, queue, format));
        text.prepare(device, queue, width, height, &items);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("atomdance_3d_labels"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        text.render(&mut pass);
    }

    /// MSAA samples per pixel, which [`render_with`](Self::render_with)
    /// environments must match.
    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    /// Vertex range of the body mesh for `shape` (a circle if unknown).
    fn body_mesh(&self, shape: u32) -> std::ops::Range<u32> {
        self.body_meshes.get(shape as usize).unwrap_or(&self.body_meshes[0]).clone()
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self.targets.as_ref().is_some_and(|t| t.width == width && t.height == height) {
            return;
        }
        let texture = |label: &str, format: wgpu::TextureFormat| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: self.sample_count,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        self.targets = Some(Targets {
            width,
            height,
            depth: texture("atomdance_3d_depth", DEPTH_FORMAT),
            msaa: (self.sample_count > 1).then(|| texture("atomdance_3d_msaa", self.format)),
        });
    }

    /// Draw `data` from `camera` into `target` (a `width` × `height` view in
    /// this renderer's format), clearing it to the scene background first.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData3d,
        camera: &Camera3d,
        target: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        self.render_with(device, queue, data, camera, target, width, height, |_| {});
    }

    /// [`render`](Self::render), with `environment` drawing first in the
    /// same render pass: surroundings with their own pipelines, such as the
    /// textured room a headset shows the scene in. They share the scene's
    /// colour and depth (so each hides the other where it should) and its
    /// anti-aliasing. Their pipelines must use the target's format,
    /// [`DEPTH_FORMAT`] and [`sample_count`](Self::sample_count) samples; the
    /// pass starts cleared to the scene background.
    #[allow(clippy::too_many_arguments)]
    pub fn render_with(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData3d,
        camera: &Camera3d,
        target: &wgpu::TextureView,
        width: u32,
        height: u32,
        environment: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) {
        let (width, height) = (width.max(1), height.max(1));
        self.ensure_targets(device, width, height);
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&ViewUniform::new(camera)));

        // Atoms first, then flat trap parts, in one buffer.
        let atoms = 0..data.atoms.len() as u32;
        let traps = atoms.end..atoms.end + data.traps.len() as u32;
        self.quad_instances.write(
            device,
            queue,
            &[bytemuck::cast_slice(&data.atoms), bytemuck::cast_slice(&data.traps)],
        );
        // Opaque cylinders write depth, translucent ones only blend.
        self.cylinder_order.clear();
        self.cylinder_order.extend(data.cylinders.iter().filter(|c| c.color[3] >= 1.0));
        // Grouped by outline, so each mesh draws its opaque bodies at once.
        self.cylinder_order.sort_by_key(|c| c.shape);
        let opaque = 0..self.cylinder_order.len() as u32;
        // Translucent ones go back to front, so each blends over the ones
        // behind it.
        let eye = camera.view.inverse().w_axis.truncate();
        let distance = |c: &Cylinder3d| eye.distance_squared(Vec3::from_array(c.center));
        self.cylinder_order.extend(data.cylinders.iter().filter(|c| c.color[3] < 1.0));
        self.cylinder_order[opaque.end as usize..]
            .sort_by(|a, b| distance(b).total_cmp(&distance(a)));
        let translucent = opaque.end..self.cylinder_order.len() as u32;
        self.cylinder_instances.write(device, queue, &[bytemuck::cast_slice(&self.cylinder_order)]);
        self.flat_vertices.write(
            device,
            queue,
            &[
                bytemuck::cast_slice(&data.lines),
                bytemuck::cast_slice(&data.shapes),
                bytemuck::cast_slice(&data.overlays),
            ],
        );
        // Whole segments and triangles only.
        let lines = 0..data.lines.len() as u32 / 2 * 2;
        let shapes = data.lines.len() as u32..(data.lines.len() + data.shapes.len() / 3 * 3) as u32;
        let overlays_start = (data.lines.len() + data.shapes.len()) as u32;
        let overlays = overlays_start..overlays_start + data.overlays.len() as u32 / 3 * 3;

        let [r, g, b, a] = data.background.map(f64::from);
        let clear = target_clear(self.format, wgpu::Color { r, g, b, a });
        let targets = self.targets.as_ref().expect("ensure_targets populates it");
        let (view, resolve_target) = match &targets.msaa {
            Some(msaa) => (msaa, Some(target)),
            None => (target, None),
        };

        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("atomdance_3d") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("atomdance_3d"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            environment(&mut pass);
            pass.set_bind_group(0, &self.bind_group, &[]);
            // Solid atom cores and opaque cylinders write depth first, so whatever
            // is behind them is hidden; translucent parts blend on top.
            // shortcut: flat translucent parts (ring fills, glows, atom edges)
            // are not depth-sorted, so overlapping ones can blend in the wrong
            // order; sort them back to front if that shows.
            pass.set_vertex_buffer(0, self.quad_instances.slice(0));
            pass.set_pipeline(&self.atom_core);
            pass.draw(0..4, atoms.clone());
            {
                pass.set_vertex_buffer(0, self.cylinder_vertices.slice(..));
                pass.set_vertex_buffer(1, self.cylinder_instances.slice(0));
                pass.set_pipeline(&self.cylinders_opaque);
                let mut start = opaque.start;
                for end in opaque.clone() {
                    let shape = self.cylinder_order[end as usize].shape;
                    let last = end + 1 == opaque.end || self.cylinder_order[end as usize + 1].shape != shape;
                    if last {
                        pass.draw(self.body_mesh(shape), start..end + 1);
                        start = end + 1;
                    }
                }
                // Lines and background shapes go after everything solid and
                // before anything translucent, so translucent parts tint what
                // is behind them.
                pass.set_vertex_buffer(0, self.flat_vertices.slice(0));
                pass.set_pipeline(&self.line_pipeline);
                pass.draw(lines, 0..1);
                pass.set_pipeline(&self.flat_pipeline);
                pass.draw(shapes, 0..1);
                pass.set_vertex_buffer(0, self.cylinder_vertices.slice(..));
                // Each translucent cylinder lays down its depth first, then
                // colours only its nearest surface: its walls never blend over
                // each other, and it hides what is drawn later behind it.
                // shortcut: two draws per translucent cylinder; batch them if
                // scenes with thousands of tweezers get slow.
                for i in translucent {
                    let mesh = self.body_mesh(self.cylinder_order[i as usize].shape);
                    pass.set_pipeline(&self.cylinders_depth);
                    pass.draw(mesh.clone(), i..i + 1);
                    pass.set_pipeline(&self.cylinders_translucent);
                    pass.draw(mesh, i..i + 1);
                }
            }
            pass.set_vertex_buffer(0, self.quad_instances.slice(0));
            pass.set_pipeline(&self.rings);
            pass.draw(0..4, traps);
            pass.set_pipeline(&self.atom_soft);
            pass.draw(0..4, atoms);
            if !overlays.is_empty() {
                pass.set_vertex_buffer(0, self.flat_vertices.slice(0));
                pass.set_pipeline(&self.flat_pipeline);
                pass.draw(overlays, 0..1);
            }
        }
        self.draw_labels(device, queue, &mut encoder, data, camera, target, width, height);
        queue.submit([encoder.finish()]);
    }

    /// Render into a fresh `width` × `height` texture and read it back as
    /// tightly packed RGBA8 rows, top row first. For tests and thumbnails; the
    /// renderer must have been created with [`OFFSCREEN_FORMAT`](crate::OFFSCREEN_FORMAT).
    pub fn render_to_rgba(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &RenderData3d,
        camera: &Camera3d,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atomdance_3d_offscreen"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        self.render(device, queue, data, camera, &texture.create_view(&Default::default()), width, height);

        let readback = readback_buffer(device, "atomdance_3d_readback", width, height);
        read_rgba(device, queue, &texture, &readback, width, height)
    }
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::*;
    use atomdance_scene::{Atom, Layer, Theme, Trap, TrapKind};
    use glam::camera::rh::{proj::directx::perspective, view::look_at_mat4};

    const SIZE: u32 = 96;

    fn camera(eye: Vec3) -> Camera3d {
        Camera3d {
            view: look_at_mat4(eye, Vec3::ZERO, Vec3::Z),
            proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
        }
    }

    fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * SIZE + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    fn brightness(p: [u8; 4]) -> u32 {
        u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])
    }

    #[test]
    fn extracts_full_3d_positions() {
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(Vec3::new(1.0, 2.0, 3.0)));
        scene.add_trap(Trap::new(Vec3::new(-1.0, 0.0, 3.0), TrapKind::Static));
        let mut hidden = Atom::new(Vec3::ZERO);
        hidden.visible = false;
        scene.add_atom(hidden);

        let data = RenderData3d::extract(&scene);
        assert_eq!(data.atoms.len(), 1, "hidden atoms are skipped");
        assert_eq!(data.atoms[0].center, [1.0, 2.0, 3.0]);
        // A ring trap becomes a hollow cylinder of the same size.
        assert!(data.traps.is_empty(), "the default ring trap has no interior fill");
        assert_eq!(data.cylinders[0].center, [-1.0, 0.0, 3.0]);
        assert!(data.cylinders[0].inner_radius > 0.0, "a ring trap is hollow");

        let (min, max) = data.bounds().expect("non-empty scene has bounds");
        assert!(min.x < -1.0 && max.x > 1.0 && min.z < 3.0 && max.z > 3.0, "{min} {max}");
        assert!(RenderData3d::default().bounds().is_none());
    }

    // An atom straight ahead lands in the middle of the frame, from any side;
    // the corners stay background.
    #[test]
    fn renders_atom_at_image_centre_from_any_side() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D render test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 4);
        let mut scene = Scene::new();
        scene.set_theme(Theme::dark());
        scene.add_atom(Atom::new(Vec3::ZERO));
        scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let data = RenderData3d::extract(&scene);

        for eye in [Vec3::new(0.0, -6.0, 0.5), Vec3::new(5.0, 0.0, 3.0), Vec3::new(-3.0, 3.0, -4.0)] {
            let rgba = renderer.render_to_rgba(&device, &queue, &data, &camera(eye), SIZE, SIZE);
            let centre = pixel(&rgba, SIZE / 2, SIZE / 2);
            let corner = pixel(&rgba, 0, 0);
            assert!(
                brightness(centre) > brightness(corner) + 60,
                "eye {eye}: centre {centre:?} not brighter than corner {corner:?}",
            );
        }
    }

    // A nearer atom hides the trap ring behind it: the centre pixel takes the
    // atom's colour, not the ring's.
    #[test]
    fn nearer_atom_hides_trap_behind_it() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D depth test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let red = atomdance_scene::Color::rgb(1.0, 0.0, 0.0);
        let mut atom = Atom::new(Vec3::new(0.0, 0.0, 2.0));
        atom.style.color = Some(red);
        atom.style.radius = Some(0.5);
        atom.style.glow = Some(0.0);
        let mut trap = Trap::new(Vec3::ZERO, TrapKind::Static);
        trap.style.color = Some(atomdance_scene::Color::rgb(0.0, 1.0, 0.0));
        trap.style.stroke_width = Some(1.0);
        trap.style.radius = Some(2.0);

        let mut scene = Scene::new();
        scene.add_atom(atom);
        scene.add_trap(trap);
        // From straight above: the atom (z = 2) sits between camera and trap.
        let top = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y),
            proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
        };
        let rgba = renderer.render_to_rgba(&device, &queue, &RenderData3d::extract(&scene), &top, SIZE, SIZE);
        let [r, g, _, _] = pixel(&rgba, SIZE / 2, SIZE / 2);
        assert!(r > 100 && g < 60, "centre should be the red atom, got r={r} g={g}");
    }

    // Seen exactly edge-on, traps of any marker shape keep a visible
    // thickness instead of vanishing into a line of zero width.
    #[test]
    fn traps_keep_thickness_edge_on() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D thickness test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let shapes = [MarkerShape::Circle, MarkerShape::Square, MarkerShape::Star, MarkerShape::Cross];
        for (kind, shape) in [TrapKind::Static, TrapKind::Dynamic].into_iter().flat_map(|k| shapes.map(|s| (k, s))) {
            // The cross glyph is drawn in the fill colour, which a static
            // (ring) trap leaves transparent: invisible in 2D as well.
            if (kind, shape) == (TrapKind::Static, MarkerShape::Cross) {
                continue;
            }
            let mut scene = Scene::new();
            scene.set_theme(Theme::dark());
            let mut trap = Trap::new(Vec3::ZERO, kind);
            trap.style.radius = Some(1.0);
            trap.style.shape = Some(shape);
            scene.add_trap(trap);
            let side = Camera3d {
                view: look_at_mat4(Vec3::new(0.0, -6.0, 0.0), Vec3::ZERO, Vec3::Z),
                proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
            };
            let data = RenderData3d::extract(&scene);
            let rgba = renderer.render_to_rgba(&device, &queue, &data, &side, SIZE, SIZE);
            let background = pixel(&rgba, 0, 0);
            let lit_rows = (0..SIZE)
                .filter(|&y| (0..SIZE).any(|x| pixel(&rgba, x, y) != background))
                .count();
            assert!(lit_rows >= 2, "{kind:?} {shape:?}: edge-on trap covers {lit_rows} pixel rows");
        }
    }

    // Seen from straight above, a trap takes the same colour as in the 2D
    // renderer: only the walls are lit.
    #[test]
    fn trap_from_above_matches_2d() {
        use glam::camera::rh::proj::directx::orthographic;
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D top-down test");
            return;
        };
        let mut flat = crate::SceneRenderer::new(&device, crate::OFFSCREEN_FORMAT);
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let mut scene = Scene::new();
        scene.set_theme(Theme::dark());
        scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        scene.set_camera(atomdance_scene::CameraMode::Orthographic {
            center: glam::Vec2::ZERO,
            zoom: 2.0,
            rotation: 0.0,
        });

        let [r, g, b, a] = scene.background().to_array().map(f64::from);
        let data_2d = crate::RenderData::extract(&scene, SIZE as f32, SIZE as f32);
        let rgba_2d = flat.render_to_rgba(
            &device, &queue, &data_2d, scene.draw_mode(), SIZE, SIZE, wgpu::Color { r, g, b, a },
        );
        let above = Camera3d {
            view: Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0)),
            proj: orthographic(-1.0, 1.0, -1.0, 1.0, 0.1, 100.0),
        };
        let rgba_3d = renderer.render_to_rgba(&device, &queue, &RenderData3d::extract(&scene), &above, SIZE, SIZE);

        let (p2, p3) = (pixel(&rgba_2d, SIZE / 2, SIZE / 2), pixel(&rgba_3d, SIZE / 2, SIZE / 2));
        let diff = p2.iter().zip(&p3).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(diff <= 3, "2D {p2:?} vs 3D {p3:?}");
    }

    // Translucent traps blend back to front: a red disc in front of a blue
    // one shows both colours, rather than the nearer one hiding the other.
    #[test]
    fn translucent_traps_show_each_other() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D translucency test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let disc = |y: f32, color: atomdance_scene::Color| {
            let mut trap = Trap::new(Vec3::new(0.0, y, 0.0), TrapKind::Dynamic);
            trap.style.color = Some(color);
            trap.style.radius = Some(1.0);
            trap.style.stroke_width = Some(0.0);
            trap.style.glow = Some(0.0);
            trap
        };
        let mut scene = Scene::new();
        scene.set_background(atomdance_scene::Color::rgb(0.0, 0.0, 0.0));
        // The near one is added first, so drawing in insertion order would
        // hide the far one behind it.
        scene.add_trap(disc(-1.0, atomdance_scene::Color::rgba(1.0, 0.0, 0.0, 0.5)));
        scene.add_trap(disc(1.0, atomdance_scene::Color::rgba(0.0, 0.0, 1.0, 0.5)));
        let low = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, -8.0, 1.0), Vec3::ZERO, Vec3::Z),
            proj: perspective(30f32.to_radians(), 1.0, 0.1, 100.0),
        };
        let rgba = renderer.render_to_rgba(&device, &queue, &RenderData3d::extract(&scene), &low, SIZE, SIZE);
        let [r, _, b, _] = pixel(&rgba, SIZE / 2, SIZE / 2);
        assert!(r > 60 && b > 30, "expected red over blue, got r={r} b={b}");
    }

    // An atom sitting in a tweezer disc sticks out above it: from straight
    // above its top is untinted by the disc. With the quad's flat depth the
    // disc would cover the whole atom.
    #[test]
    fn atom_pokes_through_tweezer_disc() {
        use glam::camera::rh::proj::directx::orthographic;
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D atom depth test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let mut scene = Scene::new();
        scene.set_theme(Theme::dark());
        scene.add_atom(Atom::new(Vec3::ZERO));
        scene.add_trap(Trap::new(Vec3::ZERO, TrapKind::Dynamic));
        let above = Camera3d {
            view: Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0)),
            proj: orthographic(-0.5, 0.5, -0.5, 0.5, 0.1, 100.0),
        };
        let rgba = renderer.render_to_rgba(&device, &queue, &RenderData3d::extract(&scene), &above, SIZE, SIZE);
        let [r, g, _, _] = pixel(&rgba, SIZE / 2, SIZE / 2);
        assert!(g > 150 && r < 120, "atom top should be untinted green, got r={r} g={g}");
    }

    // Guide lines draw with the scene: a red line across the view shows up,
    // and a nearer atom hides it.
    #[test]
    fn draws_lines_behind_atoms() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D line test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let mut scene = Scene::new();
        scene.set_background(atomdance_scene::Color::rgb(0.0, 0.0, 0.0));
        let mut atom = Atom::new(Vec3::new(0.0, 0.0, 1.0));
        atom.style.color = Some(atomdance_scene::Color::rgb(0.0, 1.0, 0.0));
        atom.style.radius = Some(0.3);
        scene.add_atom(atom);
        let mut data = RenderData3d::extract(&scene);
        let red = [1.0, 0.0, 0.0, 1.0];
        data.lines = vec![Vertex3d::new(Vec3::new(-5.0, 0.0, 0.0), red), Vertex3d::new(Vec3::new(5.0, 0.0, 0.0), red)];
        let top = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y),
            proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
        };
        let rgba = renderer.render_to_rgba(&device, &queue, &data, &top, SIZE, SIZE);
        let row = SIZE / 2;
        let edge = (0..SIZE).map(|y| pixel(&rgba, 5, y)[0]).max().unwrap_or(0);
        assert!(edge > 200, "line missing at the edge of the view");
        let [r, g, _, _] = pixel(&rgba, SIZE / 2, row);
        assert!(g > r, "atom should hide the line, got r={r} g={g}");
    }

    // Shapes lie at their own height, on the layer list they belong to, and
    // draw; recorded trails become line segments.
    #[test]
    fn extracts_and_draws_flat_shapes_and_trails() {
        use atomdance_scene::{Shape, ShapeStyle};
        let rect = |z: f32, layer: Layer| Shape {
            kind: ShapeKind::Rect { min: Vec3::new(-1.0, -1.0, z), max: Vec3::new(1.0, 1.0, z), corner_radius: 0.0 },
            style: ShapeStyle {
                fill: Some(atomdance_scene::Color::rgb(1.0, 0.0, 0.0)),
                stroke: None,
                layer,
                ..ShapeStyle::default()
            },
            visible: true,
        };
        let mut scene = Scene::new();
        scene.set_background(atomdance_scene::Color::rgb(0.0, 0.0, 0.0));
        scene.add_shape(rect(2.0, Layer::Background));
        scene.add_shape(rect(-1.0, Layer::Overlay));
        let data = RenderData3d::extract(&scene);
        assert_eq!(data.shapes.len(), 6, "a filled rect is two triangles");
        assert!(data.shapes.iter().all(|v| v.position[2] == 2.0));
        assert!(data.overlays.iter().all(|v| v.position[2] == -1.0) && data.overlays.len() == 6);

        let mut trail = Scene::new();
        trail.set_record_trajectories(true);
        let atom = trail.add_atom(Atom::new(Vec3::ZERO));
        trail.move_atom_in(atom, Vec3::new(4.0, 0.0, 1.0), 1.0);
        // Trails are sampled by playback, not by seeking.
        for _ in 0..10 {
            trail.advance(0.1);
        }
        assert!(!RenderData3d::extract(&trail).lines.is_empty(), "trail should give line segments");

        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D shape render check");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let top = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y),
            proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
        };
        let rgba = renderer.render_to_rgba(&device, &queue, &data, &top, SIZE, SIZE);
        assert!(pixel(&rgba, SIZE / 2, SIZE / 2)[0] > 200, "the rect should cover the centre");
    }

    // Text shapes draw in 3D at their world size; one behind the eye is
    // skipped rather than mirrored onto the screen.
    #[test]
    fn draws_labels_in_front_only() {
        use atomdance_scene::{Anchor, Shape, ShapeStyle};
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping 3D label test");
            return;
        };
        let text = |z: f32| Shape {
            kind: ShapeKind::Text { position: Vec3::new(0.0, 0.0, z), text: "Rb 87".into(), anchor: Anchor::Center, rotation: 0.0, scale: 1.5, font: None, weight: atomdance_scene::DEFAULT_FONT_WEIGHT },
            style: ShapeStyle { fill: Some(atomdance_scene::Color::WHITE), stroke: None, ..ShapeStyle::default() },
            visible: true,
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let top = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y),
            proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
        };
        let mut brightest = |z: f32| {
            let mut scene = Scene::new();
            scene.set_background(atomdance_scene::Color::rgb(0.0, 0.0, 0.0));
            scene.add_shape(text(z));
            let rgba = renderer.render_to_rgba(&device, &queue, &RenderData3d::extract(&scene), &top, SIZE, SIZE);
            rgba.chunks(4).map(|p| p[0]).max().unwrap_or(0)
        };
        assert!(brightest(0.0) > 100, "label in front of the camera should draw");
        assert!(brightest(20.0) < 10, "label behind the camera should not draw");
    }

    // A view that scales the scene (as a headset showing micrometres as
    // millimetres does) draws the same picture as an unscaled one framing the
    // same region: atoms keep their size relative to the rest.
    #[test]
    fn scaled_view_draws_the_same_picture() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping scaled view test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 1);
        let mut scene = Scene::new();
        scene.set_theme(Theme::dark());
        let mut atom = Atom::new(Vec3::ZERO);
        atom.style.radius = Some(1.0);
        scene.add_atom(atom);
        scene.add_trap(Trap::new(Vec3::new(1.5, 0.0, 0.0), TrapKind::Dynamic));
        let data = RenderData3d::extract(&scene);
        let proj = perspective(40f32.to_radians(), 1.0, 0.001, 100.0);
        let plain = Camera3d { view: look_at_mat4(Vec3::new(0.0, -6.0, 3.0), Vec3::ZERO, Vec3::Z), proj };
        // The same view, with the scene shrunk to a hundredth and the eye
        // moved in to match.
        let shrunk = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, -0.06, 0.03), Vec3::ZERO, Vec3::Z) * Mat4::from_scale(Vec3::splat(0.01)),
            proj,
        };
        let a = renderer.render_to_rgba(&device, &queue, &data, &plain, SIZE, SIZE);
        let b = renderer.render_to_rgba(&device, &queue, &data, &shrunk, SIZE, SIZE);
        let differing = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
        assert!(differing < (SIZE * SIZE / 100) as usize, "{differing} pixels differ");
    }

    // An environment drawn through `render_with` shares the pass: a red
    // far-away backdrop fills the frame, and the scene's atom draws over it.
    #[test]
    fn environment_draws_in_the_same_pass() {
        let Ok((device, queue)) = crate::try_create_headless_device() else {
            eprintln!("no GPU adapter — skipping environment test");
            return;
        };
        let mut renderer = Renderer3d::new(&device, crate::OFFSCREEN_FORMAT, 4);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                     let p = vec2<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0);
                     return vec4<f32>(p, 0.999, 1.0);
                 }
                 @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0, 0.0, 0.0, 1.0); }"
                    .into(),
            ),
        });
        let backdrop = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: renderer.sample_count(), ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(crate::OFFSCREEN_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });

        let mut scene = Scene::new();
        let mut atom = Atom::new(Vec3::ZERO);
        atom.style.color = Some(atomdance_scene::Color::rgb(0.0, 1.0, 0.0));
        atom.style.radius = Some(1.0);
        scene.add_atom(atom);
        let data = RenderData3d::extract(&scene);
        let camera = Camera3d {
            view: look_at_mat4(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y),
            proj: perspective(40f32.to_radians(), 1.0, 0.1, 100.0),
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        renderer.render_with(&device, &queue, &data, &camera, &view, SIZE, SIZE, |pass| {
            pass.set_pipeline(&backdrop);
            pass.draw(0..3, 0..1);
        });

        let bytes = read_rgba(&device, &queue, &texture, &readback_buffer(&device, "test", SIZE, SIZE), SIZE, SIZE);
        let px = |x: u32, y: u32| {
            let i = ((y * SIZE + x) * 4) as usize;
            [bytes[i], bytes[i + 1], bytes[i + 2]]
        };
        assert_eq!(px(2, 2), [255, 0, 0], "the environment fills the frame");
        let centre = px(SIZE / 2, SIZE / 2);
        assert!(centre[1] > 100 && centre[0] < 80, "the atom draws over it, got {centre:?}");
    }
}
