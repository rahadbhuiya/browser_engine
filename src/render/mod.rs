use std::collections::HashMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;
use wgpu_glyph::{
    FontId, GlyphBrush, GlyphBrushBuilder, Layout, Section, Text, VerticalAlign,
};
use winit::window::Window;

pub mod image_decoder;
pub mod svg;
pub mod text;
pub use image_decoder::{DecodedImage, ImageCache};

use crate::paint::{Color, PaintCommand};

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct InstanceRaw {
    pub position: [f32; 2],
    pub size: [f32; 2],
    pub color: [f32; 4],
    pub corner_radius: f32,
    /// Shape selector (0 = fill, 1 = outline, 2 = shadow, 10+ = icons).
    pub kind: f32,
    /// Shape parameter: stroke width / blur radius in pixels.
    pub param: f32,
    pub _padding: f32,
}

impl InstanceRaw {
    fn fill(position: [f32; 2], size: [f32; 2], color: [f32; 4], corner_radius: f32) -> Self {
        InstanceRaw {
            position,
            size,
            color,
            corner_radius,
            kind: 0.0,
            param: 0.0,
            _padding: 0.0,
        }
    }
}

/// Font slots registered with the glyph brush.
/// Colour the surface is cleared to behind the page (the page background token).
pub const PAGE_CLEAR: [f64; 3] = [0.063, 0.075, 0.098];

const FONT_PAGE: usize = 0;
const FONT_UI: usize = 1;
const FONT_UI_BOLD: usize = 2;

/// Shadow quads are inflated by this multiple of the blur radius (keep in
/// sync with `SHADOW_PAD` in shader.wgsl).
const SHADOW_PAD: f32 = 1.5;

struct TextItem {
    text: String,
    pos: [f32; 2],
    color: Color,
    size: f32,
    font: usize,
    centered_vertically: bool,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ImageVertex {
    pub position: [f32; 2],
    pub uv: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ImageInstanceRaw {
    pub position: [f32; 2],
    pub size: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ViewportUniform {
    pub size: [f32; 2],
}

const VERTICES: &[Vertex] = &[
    Vertex {
        position: [0.0, 0.0],
    },
    Vertex {
        position: [1.0, 0.0],
    },
    Vertex {
        position: [0.0, 1.0],
    },
    Vertex {
        position: [1.0, 1.0],
    },
];

const IMAGE_VERTICES: &[ImageVertex] = &[
    ImageVertex {
        position: [0.0, 0.0],
        uv: [0.0, 0.0],
    },
    ImageVertex {
        position: [1.0, 0.0],
        uv: [1.0, 0.0],
    },
    ImageVertex {
        position: [0.0, 1.0],
        uv: [0.0, 1.0],
    },
    ImageVertex {
        position: [1.0, 1.0],
        uv: [1.0, 1.0],
    },
];

pub struct RenderState {
    pub surface: wgpu::Surface<'static>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub size: winit::dpi::PhysicalSize<u32>,
    pub window: Arc<Window>,

    // Pipeline & Buffers for Rectangles
    pub render_pipeline: wgpu::RenderPipeline,
    pub vertex_buffer: wgpu::Buffer,
    pub viewport_buffer: wgpu::Buffer,
    pub viewport_bind_group: wgpu::BindGroup,

    // Image Rendering Pipeline & GPU Texture Cache
    pub image_pipeline: wgpu::RenderPipeline,
    pub image_vertex_buffer: wgpu::Buffer,
    pub image_bind_group_layout: wgpu::BindGroupLayout,
    pub image_sampler: wgpu::Sampler,
    pub gpu_image_cache: HashMap<String, (wgpu::Texture, wgpu::BindGroup)>,
    pub image_cache: ImageCache,

    // Text Rendering
    pub glyph_brush: GlyphBrush<()>,
    pub staging_belt: wgpu::util::StagingBelt,

    /// Height (physical px) of the browser chrome; page content is clipped above it.
    pub content_top: f32,
}

impl RenderState {
    pub async fn new(window: Arc<Window>) -> Self {
        let size = window.inner_size();

        // 1. Initialize WGPU Instance and Surface
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });

        // The surface needs to live as long as the window. Since we store Window in Arc,
        // we can safely create a surface from it.
        let surface = instance.create_surface(window.clone()).unwrap();

        // 2. Request Adapter & Device
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .expect("Failed to find an appropriate adapter");

        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: None,
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::default(),
                    memory_hints: wgpu::MemoryHints::default(),
                },
                None,
            )
            .await
            .expect("Failed to create device");

        // 3. Configure Surface
        let surface_caps = surface.get_capabilities(&adapter);
        // All colours in the engine (CSS, chrome palette, glyph colours) are
        // authored as sRGB values. Rendering them to an *sRGB* surface would
        // gamma-encode them a second time and wash everything out, so we pick a
        // linear (non-sRGB) surface format and write the values straight through,
        // exactly like a browser compositor does.
        let surface_format = surface_caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(surface_caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        // 4. Create Viewport Uniform Buffer and Bind Group
        let viewport_uniform = ViewportUniform {
            size: [size.width as f32, size.height as f32],
        };
        let viewport_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Viewport Uniform Buffer"),
            contents: bytemuck::cast_slice(&[viewport_uniform]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let viewport_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
                label: Some("viewport_bind_group_layout"),
            });

        let viewport_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &viewport_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: viewport_buffer.as_entire_binding(),
            }],
            label: Some("viewport_bind_group"),
        });

        // 5. Setup Shader & Pipeline for Rectangles
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let render_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Render Pipeline Layout"),
                bind_group_layouts: &[&viewport_bind_group_layout],
                push_constant_ranges: &[],
            });

        let render_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Render Pipeline"),
            layout: Some(&render_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    // Vertex buffer (Unit quad vertices)
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[wgpu::VertexAttribute {
                            offset: 0,
                            shader_location: 0,
                            format: wgpu::VertexFormat::Float32x2,
                        }],
                    },
                    // Instance buffer (Quad positions, sizes, colors)
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<InstanceRaw>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &[
                            wgpu::VertexAttribute {
                                offset: 0,
                                shader_location: 1,
                                format: wgpu::VertexFormat::Float32x2,
                            },
                            wgpu::VertexAttribute {
                                offset: 8,
                                shader_location: 2,
                                format: wgpu::VertexFormat::Float32x2,
                            },
                            wgpu::VertexAttribute {
                                offset: 16,
                                shader_location: 3,
                                format: wgpu::VertexFormat::Float32x4,
                            },
                            wgpu::VertexAttribute {
                                offset: 32,
                                shader_location: 4,
                                format: wgpu::VertexFormat::Float32,
                            },
                            wgpu::VertexAttribute {
                                offset: 36,
                                shader_location: 5,
                                format: wgpu::VertexFormat::Float32x2,
                            },
                        ],
                    },
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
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
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview: None,
            cache: None,
        });

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Vertex Buffer"),
            contents: bytemuck::cast_slice(VERTICES),
            usage: wgpu::BufferUsages::VERTEX,
        });

        // 6. Setup Image Pipeline and Bind Group Layout
        let image_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
                label: Some("image_bind_group_layout"),
            });

        let image_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Image Pipeline Layout"),
                bind_group_layouts: &[&viewport_bind_group_layout, &image_bind_group_layout],
                push_constant_ranges: &[],
            });

        let image_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Image Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("image_shader.wgsl").into()),
        });

        let image_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Image Render Pipeline"),
            layout: Some(&image_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &image_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<ImageVertex>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                offset: 0,
                                shader_location: 0,
                                format: wgpu::VertexFormat::Float32x2,
                            },
                            wgpu::VertexAttribute {
                                offset: 8,
                                shader_location: 1,
                                format: wgpu::VertexFormat::Float32x2,
                            },
                        ],
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<ImageInstanceRaw>()
                            as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &[
                            wgpu::VertexAttribute {
                                offset: 0,
                                shader_location: 2,
                                format: wgpu::VertexFormat::Float32x2,
                            },
                            wgpu::VertexAttribute {
                                offset: 8,
                                shader_location: 3,
                                format: wgpu::VertexFormat::Float32x2,
                            },
                        ],
                    },
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &image_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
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
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview: None,
            cache: None,
        });

        let image_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Image Vertex Buffer"),
            contents: bytemuck::cast_slice(IMAGE_VERTICES),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // 7. Setup Text Rendering with wgpu_glyph
        // Slot 0 = web page face, slot 1 = UI face, slot 2 = UI semibold/bold.
        let (page_font, ui_font, ui_bold_font) = text::load_fonts();
        text::install(text::UiFonts {
            regular: ui_font.clone(),
            bold: ui_bold_font.clone(),
        });
        let glyph_brush = GlyphBrushBuilder::using_fonts(vec![page_font, ui_font, ui_bold_font])
            .build(&device, config.format);
        let staging_belt = wgpu::util::StagingBelt::new(1024);

        RenderState {
            surface,
            device,
            queue,
            config,
            size,
            window,
            render_pipeline,
            vertex_buffer,
            viewport_buffer,
            viewport_bind_group,
            image_pipeline,
            image_vertex_buffer,
            image_bind_group_layout,
            image_sampler,
            gpu_image_cache: HashMap::new(),
            image_cache: ImageCache::new(),
            glyph_brush,
            staging_belt,
            content_top: 100.0,
        }
    }

    pub fn resize(&mut self, new_size: winit::dpi::PhysicalSize<u32>) {
        if new_size.width > 0 && new_size.height > 0 {
            self.size = new_size;
            self.config.width = new_size.width;
            self.config.height = new_size.height;
            self.surface.configure(&self.device, &self.config);

            // Update viewport uniform
            let viewport_uniform = ViewportUniform {
                size: [new_size.width as f32, new_size.height as f32],
            };
            self.queue.write_buffer(
                &self.viewport_buffer,
                0,
                bytemuck::cast_slice(&[viewport_uniform]),
            );
        }
    }

    /// Ensures the decoded image is uploaded to a GPU texture with a sampled bind group.
    pub fn ensure_texture_uploaded(&mut self, url: &str, decoded: &DecodedImage) {
        if !self.gpu_image_cache.contains_key(url) {
            let width = decoded.width.max(1);
            let height = decoded.height.max(1);
            let texture_size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(url),
                size: texture_size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &decoded.rgba,
                wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * width),
                    rows_per_image: Some(height),
                },
                texture_size,
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &self.image_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.image_sampler),
                    },
                ],
                label: Some(url),
            });
            self.gpu_image_cache
                .insert(url.to_string(), (texture, bind_group));
        }
    }

    pub fn render(
        &mut self,
        paint_commands: &[PaintCommand],
        scroll_y: f32,
    ) -> Result<(), wgpu::SurfaceError> {
        self.render_with_cache(paint_commands, scroll_y, None)
    }

    pub fn render_with_cache(
        &mut self,
        paint_commands: &[PaintCommand],
        scroll_y: f32,
        external_cache: Option<&ImageCache>,
    ) -> Result<(), wgpu::SurfaceError> {
        let output = self.surface.get_current_texture()?;
        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Render Encoder"),
            });

        // Every `BeginOverlay` starts a new layer: its rectangles *and* text are drawn
        // above everything before it (page content, then chrome, then popups).
        let mut layers: Vec<&[PaintCommand]> = Vec::new();
        let mut start = 0;
        for (i, cmd) in paint_commands.iter().enumerate() {
            if matches!(cmd, PaintCommand::BeginOverlay) {
                layers.push(&paint_commands[start..i]);
                start = i + 1;
            }
        }
        layers.push(&paint_commands[start..]);

        for (idx, layer) in layers.iter().enumerate() {
            if idx == 0 || !layer.is_empty() {
                self.render_layer(&mut encoder, &view, layer, scroll_y, idx == 0, external_cache);
            }
        }

        self.staging_belt.finish();
        self.queue.submit(std::iter::once(encoder.finish()));
        output.present();
        self.staging_belt.recall();

        Ok(())
    }

    /// Draws one layer: rectangles/shapes, then images, then text on top.
    fn render_layer(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        paint_commands: &[PaintCommand],
        scroll_y: f32,
        clear: bool,
        external_cache: Option<&ImageCache>,
    ) {
        let mut instances: Vec<InstanceRaw> = Vec::new();
        let mut text_sections: Vec<TextItem> = Vec::new();
        let mut image_draws: Vec<([f32; 2], [f32; 2], String)> = Vec::new();

        let content_top = self.content_top;
        let ypos = |y: f32, is_fixed: bool| -> f32 {
            if is_fixed {
                y
            } else {
                content_top + y - scroll_y
            }
        };

        for cmd in paint_commands {
            match cmd {
                PaintCommand::BeginOverlay => {}
                PaintCommand::DrawRect {
                    rect,
                    color,
                    border_radius,
                    is_fixed,
                } => {
                    let y_pos = ypos(rect.y, *is_fixed);
                    if !*is_fixed {
                        if y_pos + rect.height <= content_top {
                            continue;
                        }
                        let actual_y = y_pos.max(content_top);
                        let diff = actual_y - y_pos;
                        let actual_h = (rect.height - diff).max(0.0);
                        if actual_h <= 0.0 {
                            continue;
                        }
                        instances.push(InstanceRaw::fill(
                            [rect.x, actual_y],
                            [rect.width, actual_h],
                            [color.r, color.g, color.b, color.a],
                            *border_radius,
                        ));
                    } else {
                        instances.push(InstanceRaw::fill(
                            [rect.x, y_pos],
                            [rect.width, rect.height],
                            [color.r, color.g, color.b, color.a],
                            *border_radius,
                        ));
                    }
                }
                PaintCommand::DrawBorder {
                    rect,
                    color,
                    border_radius,
                    width,
                    is_fixed,
                } => {
                    instances.push(InstanceRaw {
                        position: [rect.x, ypos(rect.y, *is_fixed)],
                        size: [rect.width, rect.height],
                        color: [color.r, color.g, color.b, color.a],
                        corner_radius: *border_radius,
                        kind: 1.0,
                        param: *width,
                        _padding: 0.0,
                    });
                }
                PaintCommand::DrawShadow {
                    rect,
                    color,
                    border_radius,
                    blur,
                    is_fixed,
                } => {
                    let pad = blur * SHADOW_PAD;
                    instances.push(InstanceRaw {
                        position: [rect.x - pad, ypos(rect.y, *is_fixed) - pad],
                        size: [rect.width + pad * 2.0, rect.height + pad * 2.0],
                        color: [color.r, color.g, color.b, color.a],
                        corner_radius: *border_radius,
                        kind: 2.0,
                        param: *blur,
                        _padding: 0.0,
                    });
                }
                PaintCommand::DrawIcon {
                    icon,
                    rect,
                    color,
                    stroke,
                    rotation,
                    is_fixed,
                } => {
                    instances.push(InstanceRaw {
                        position: [rect.x, ypos(rect.y, *is_fixed)],
                        size: [rect.width, rect.height],
                        color: [color.r, color.g, color.b, color.a],
                        corner_radius: *rotation,
                        kind: icon.shader_id(),
                        param: *stroke,
                        _padding: 0.0,
                    });
                }
                PaintCommand::DrawText {
                    text,
                    rect,
                    color,
                    font_size,
                    is_fixed,
                } => {
                    let y_pos = ypos(rect.y, *is_fixed);
                    if !*is_fixed && y_pos < content_top {
                        continue;
                    }
                    text_sections.push(TextItem {
                        text: text.clone(),
                        pos: [rect.x, y_pos],
                        color: *color,
                        size: *font_size,
                        font: FONT_PAGE,
                        centered_vertically: false,
                    });
                }
                PaintCommand::DrawLabel {
                    text,
                    rect,
                    color,
                    font_size,
                    bold,
                    is_fixed,
                } => {
                    let y_mid = ypos(rect.y, *is_fixed) + rect.height * 0.5;
                    text_sections.push(TextItem {
                        text: text.clone(),
                        pos: [rect.x, y_mid],
                        color: *color,
                        size: *font_size,
                        font: if *bold { FONT_UI_BOLD } else { FONT_UI },
                        centered_vertically: true,
                    });
                }
                PaintCommand::DrawImage {
                    rect,
                    src,
                    alt,
                    is_fixed,
                } => {
                    let y_pos = ypos(rect.y, *is_fixed);
                    if !*is_fixed && y_pos + rect.height <= content_top {
                        continue;
                    }
                    let actual_y = if !*is_fixed {
                        y_pos.max(content_top)
                    } else {
                        y_pos
                    };
                    let diff = actual_y - y_pos;
                    let actual_h = if !*is_fixed {
                        (rect.height - diff).max(0.0)
                    } else {
                        rect.height
                    };
                    if actual_h <= 0.0 {
                        continue;
                    }

                    let decoded_opt = external_cache
                        .and_then(|c| c.get(src))
                        .or_else(|| self.image_cache.get(src))
                        .cloned();

                    if let Some(decoded) = decoded_opt {
                        self.ensure_texture_uploaded(src, &decoded);
                        image_draws.push(([rect.x, actual_y], [rect.width, actual_h], src.clone()));
                    } else {
                        // Placeholder box and label while the image loads.
                        instances.push(InstanceRaw::fill(
                            [rect.x, actual_y],
                            [rect.width, actual_h],
                            [0.12, 0.16, 0.23, 1.0],
                            6.0,
                        ));
                        if actual_y >= content_top {
                            let label =
                                format!("Image [{}]", if alt.is_empty() { "Graphic" } else { alt });
                            text_sections.push(TextItem {
                                text: label,
                                pos: [rect.x + 8.0, actual_y + 8.0],
                                color: Color::new(0.22, 0.74, 0.97, 1.0),
                                size: 14.0,
                                font: FONT_PAGE,
                                centered_vertically: false,
                            });
                        }
                    }
                }
            }
        }

        // Rectangles / shapes / icons
        let instance_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Instance Buffer"),
                contents: bytemuck::cast_slice(&instances),
                usage: wgpu::BufferUsages::VERTEX,
            });

        {
            let load = if clear {
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: PAGE_CLEAR[0],
                    g: PAGE_CLEAR[1],
                    b: PAGE_CLEAR[2],
                    a: 1.0,
                })
            } else {
                wgpu::LoadOp::Load
            };
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            if !instances.is_empty() {
                render_pass.set_pipeline(&self.render_pipeline);
                render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
                render_pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
                render_pass.set_vertex_buffer(1, instance_buffer.slice(..));
                render_pass.draw(0..VERTICES.len() as u32, 0..instances.len() as u32);
            }

            for (pos, size, src) in &image_draws {
                if let Some((_, bind_group)) = self.gpu_image_cache.get(src) {
                    let img_instance = ImageInstanceRaw {
                        position: *pos,
                        size: *size,
                    };
                    let img_instance_buffer =
                        self.device
                            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("Image Instance Buffer"),
                                contents: bytemuck::cast_slice(&[img_instance]),
                                usage: wgpu::BufferUsages::VERTEX,
                            });
                    render_pass.set_pipeline(&self.image_pipeline);
                    render_pass.set_bind_group(0, &self.viewport_bind_group, &[]);
                    render_pass.set_bind_group(1, bind_group, &[]);
                    render_pass.set_vertex_buffer(0, self.image_vertex_buffer.slice(..));
                    render_pass.set_vertex_buffer(1, img_instance_buffer.slice(..));
                    render_pass.draw(0..IMAGE_VERTICES.len() as u32, 0..1);
                }
            }
        }

        // Text on top of this layer's shapes
        for item in &text_sections {
            let layout = if item.centered_vertically {
                Layout::default_single_line().v_align(VerticalAlign::Center)
            } else {
                Layout::default()
            };
            self.glyph_brush.queue(Section {
                screen_position: (item.pos[0], item.pos[1]),
                bounds: (
                    self.size.width as f32 - item.pos[0],
                    self.size.height as f32 - item.pos[1] + item.size * 2.0,
                ),
                layout,
                text: vec![Text::new(&item.text)
                    .with_color([item.color.r, item.color.g, item.color.b, item.color.a])
                    .with_scale(item.size)
                    .with_font_id(FontId(item.font))],
            });
        }

        self.glyph_brush
            .draw_queued(
                &self.device,
                &mut self.staging_belt,
                encoder,
                view,
                self.size.width,
                self.size.height,
            )
            .expect("Failed to draw queued glyphs");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_image_cache_decoding() {
        let png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        let mut cache = ImageCache::new();
        assert!(cache.is_empty());
        let res = cache.load_from_memory("https://example.com/logo.png", &png_bytes);
        assert!(res.is_ok());
        let decoded = res.unwrap();
        assert_eq!(decoded.width, 1);
        assert_eq!(decoded.height, 1);
        assert_eq!(decoded.rgba.len(), 4);
        assert_eq!(cache.len(), 1);
    }
}
