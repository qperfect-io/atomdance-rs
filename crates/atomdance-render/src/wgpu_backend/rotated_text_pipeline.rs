// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Rotated text rendering.
//!
//! glyphon itself doesn't support per-label rotation. We work around that
//! by rendering each rotated label horizontally into a scratch atlas, then
//! drawing a textured quad for each label in the main pass with the desired
//! rotation. All rotated labels in a frame share one scratch texture, packed
//! vertically (one row per label). The scratch grows on demand.

use bytemuck::{Pod, Zeroable};
use glyphon::{
    Buffer, Cache, FontSystem, Resolution,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport,
};

use atomdance_scene::Anchor;

use super::text_pipeline::{create_font_system, glyph_color, shape_label, sync_fonts, text_atlas, ScreenTextItem};

/// Horizontal padding (pixels) around each rasterized label in the scratch
/// atlas — lets long glyph tails (italic, descenders) avoid clipping.
const ATLAS_PADDING: f32 = 4.0;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct RotatedTextInstance {
    center: [f32; 2],
    half_size: [f32; 2],
    rotation: f32,
    _pad_rotation: f32,
    pivot: [f32; 2],
    uv_min: [f32; 2],
    uv_max: [f32; 2],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
    _pad: [f32; 2],
}

pub struct RotatedTextPipeline {
    // Secondary glyphon state, renders horizontal layouts into the scratch atlas.
    font_system: FontSystem,
    fonts_loaded: usize,
    swash_cache: SwashCache,
    #[allow(dead_code)]
    cache: Cache,
    atlas: TextAtlas,
    viewport: Viewport,
    renderer: TextRenderer,

    // Scratch texture sampled by the main-pass pipeline.
    scratch: wgpu::Texture,
    scratch_view: wgpu::TextureView,
    scratch_w: u32,
    scratch_h: u32,

    // Main-pass resources.
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    uniform_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    instance_count: u32,
}

impl RotatedTextPipeline {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let font_system = create_font_system();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        // The scratch matches the target's sRGB-ness, so sampling it and
        // writing the target round-trips the glyph pixels unchanged.
        let scratch_format = if target_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let mut atlas = text_atlas(device, queue, &cache, scratch_format);
        let renderer = TextRenderer::new(
            &mut atlas,
            device,
            wgpu::MultisampleState::default(),
            None,
        );

        let (scratch, scratch_view, scratch_w, scratch_h) = create_scratch(device, 512, 256, scratch_format);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atomdance_rotated_text_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("atomdance_rotated_text_uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atomdance_rotated_text_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = make_bind_group(device, &bgl, &uniform_buffer, &scratch_view, &sampler);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atomdance_rotated_text_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("rotated_text.wgsl").into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("atomdance_rotated_text_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let instance_attrs = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 8, shader_location: 1 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 16, shader_location: 2 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 24, shader_location: 3 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 32, shader_location: 4 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 40, shader_location: 5 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 48, shader_location: 6 },
        ];

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("atomdance_rotated_text_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RotatedTextInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &instance_attrs,
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    // Premultiplied alpha src-over — matches glyphon's blend.
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let instance_capacity = 16;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("atomdance_rotated_text_instances"),
            size: (instance_capacity * std::mem::size_of::<RotatedTextInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            font_system,
            fonts_loaded: 0,
            swash_cache,
            cache,
            atlas,
            viewport,
            renderer,
            scratch,
            scratch_view,
            scratch_w,
            scratch_h,
            pipeline,
            bgl,
            bind_group,
            uniform_buffer,
            sampler,
            instance_buffer,
            instance_capacity,
            instance_count: 0,
        }
    }

    /// Prepare draw state for this frame's rotated labels. Must be called
    /// before `render()` and BEFORE the main render pass begins (it encodes a
    /// render pass into the scratch atlas via `encoder`).
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        viewport_w: f32,
        viewport_h: f32,
        items: &[ScreenTextItem],
    ) {
        if items.is_empty() {
            self.instance_count = 0;
            return;
        }

        // Shape each label and measure its extents. We keep the Buffers owned
        // here so they live long enough for `renderer.prepare`.
        struct Laid {
            buffer: Buffer,
            // Pixel extents after applying `scale` (this is the on-screen size).
            pixel_w: f32,
            pixel_h: f32,
        }
        let mut laid: Vec<Laid> = Vec::with_capacity(items.len());
        self.fonts_loaded = sync_fonts(&mut self.font_system, self.fonts_loaded);
        for item in items {
            let (buffer, w, h) = shape_label(&mut self.font_system, &item.text, item.font.as_deref(), item.weight);
            let pixel_w = w * item.scale + 2.0 * ATLAS_PADDING;
            let pixel_h = h * item.scale + 2.0 * ATLAS_PADDING;
            laid.push(Laid { buffer, pixel_w, pixel_h });
        }

        // Vertical stack packing.
        let max_dim = device.limits().max_texture_dimension_2d.max(1);
        let needed_w = laid.iter().map(|l| l.pixel_w.ceil() as u32).max().unwrap_or(1).max(1);
        let needed_h: u32 = laid.iter().map(|l| l.pixel_h.ceil() as u32).sum::<u32>().max(1);

        if needed_w > self.scratch_w || needed_h > self.scratch_h {
            // `next_power_of_two()` panics for inputs above 2^31 and would
            // request a texture above the GPU's `max_texture_dimension_2d`
            // limit anyway. Cap the request, so labels that overflow the
            // remaining scratch get skipped rather than crashing the frame.
            let req_w = needed_w.max(self.scratch_w).min(max_dim);
            let req_h = needed_h.max(self.scratch_h).min(max_dim);
            let new_w = req_w.checked_next_power_of_two().unwrap_or(max_dim).min(max_dim);
            let new_h = req_h.checked_next_power_of_two().unwrap_or(max_dim).min(max_dim);
            let (tex, view, w, h) = create_scratch(device, new_w, new_h, self.scratch.format());
            self.scratch = tex;
            self.scratch_view = view;
            self.scratch_w = w;
            self.scratch_h = h;
            self.bind_group = make_bind_group(
                device,
                &self.bgl,
                &self.uniform_buffer,
                &self.scratch_view,
                &self.sampler,
            );
        }

        // Build text areas and per-item atlas rects (top-left origin in scratch pixels).
        let mut text_areas: Vec<TextArea<'_>> = Vec::with_capacity(items.len());
        let mut atlas_rects: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(items.len());
        let mut y_cursor = 0.0_f32;
        for (item, l) in items.iter().zip(laid.iter()) {
            let x0 = ATLAS_PADDING;
            let y0 = y_cursor + ATLAS_PADDING;
            atlas_rects.push((x0 - ATLAS_PADDING, y_cursor, l.pixel_w, l.pixel_h));

            text_areas.push(TextArea {
                buffer: &l.buffer,
                left: x0,
                top: y0,
                scale: item.scale,
                bounds: TextBounds {
                    left: 0,
                    top: 0,
                    right: self.scratch_w as i32,
                    bottom: self.scratch_h as i32,
                },
                default_color: glyph_color(item.color),
                custom_glyphs: &[],
            });

            y_cursor += l.pixel_h;
        }

        self.viewport.update(
            queue,
            Resolution { width: self.scratch_w, height: self.scratch_h },
        );
        if let Err(err) = self.renderer.prepare(
            device,
            queue,
            &mut self.font_system,
            &mut self.atlas,
            &self.viewport,
            text_areas,
            &mut self.swash_cache,
        ) {
            // Same atlas exhaustion as the horizontal path: drop this frame's
            // rotated labels rather than crash.
            log::error!("rotated-text glyphon prepare failed, skipping labels this frame: {err:?}");
            self.instance_count = 0;
            self.atlas.trim();
            return;
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("atomdance_rotated_text_scratch"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.scratch_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .expect("rotated-text glyphon render failed");
        }
        self.atlas.trim();

        // Build main-pass instances. Center = item's screen position; half_size
        // in scratch pixels. The anchor pivot is (left-center) by default so
        // the anchor aligns with the text's leading edge — matches the
        // horizontal glyphon path (which positions text using a left anchor).
        // For 90°-ish rotations the caller will typically center-anchor via
        // ShapeKind::Text::anchor = Center (tracked elsewhere).
        queue.write_buffer(
            &self.uniform_buffer,
            0,
            bytemuck::bytes_of(&Uniforms {
                viewport: [viewport_w, viewport_h],
                _pad: [0.0; 2],
            }),
        );

        let mut instances: Vec<RotatedTextInstance> = Vec::with_capacity(items.len());
        for (item, (rx, ry, rw, rh)) in items.iter().zip(atlas_rects.iter()) {
            let sw = self.scratch_w as f32;
            let sh = self.scratch_h as f32;
            let uv_min = [*rx / sw, *ry / sh];
            let uv_max = [(*rx + *rw) / sw, (*ry + *rh) / sh];
            let half_size = [rw * 0.5, rh * 0.5];
            // `pivot` is the anchor's offset within the quad in normalized
            // [-1, 1] coordinates: (0, 0) centers, (-1, -1) pins the top-left,
            // etc. (see the rotated_text.wgsl vertex shader).
            let pivot = match item.anchor {
                Anchor::Center => [0.0, 0.0],
                Anchor::TopLeft => [-1.0, -1.0],
                Anchor::TopRight => [1.0, -1.0],
                Anchor::BottomLeft => [-1.0, 1.0],
                Anchor::BottomRight => [1.0, 1.0],
            };
            // Scene rotation is CCW in math (Y up); the shader works in
            // screen space (Y down). Negate so positive scene angles turn
            // CCW on-screen.
            let screen_rotation = -item.rotation;

            instances.push(RotatedTextInstance {
                center: [item.screen_x, item.screen_y],
                half_size,
                rotation: screen_rotation,
                _pad_rotation: 0.0,
                pivot,
                uv_min,
                uv_max,
                color: [1.0, 1.0, 1.0, 1.0],
            });
        }

        if instances.len() > self.instance_capacity {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("atomdance_rotated_text_instances"),
                size: (self.instance_capacity * std::mem::size_of::<RotatedTextInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        queue.write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(&instances));
        self.instance_count = instances.len() as u32;
    }

    pub fn render<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        if self.instance_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
        pass.draw(0..4, 0..self.instance_count);
    }
}

fn create_scratch(
    device: &wgpu::Device,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView, u32, u32) {
    let w = w.max(1);
    let h = h.max(1);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("atomdance_rotated_text_scratch"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view, w, h)
}

fn make_bind_group(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("atomdance_rotated_text_bg"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}
