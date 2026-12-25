//! GPU side of the wrapped view: draws the model into its own multisampled
//! image with a depth buffer, then copies that image into egui's frame.
//!
//! The open image (the "canvas") is a texture of its own with mipmaps, so it
//! stays sharp up close and calm from far away. Only the part that changed is
//! sent each frame; the mipmaps are rebuilt on the GPU.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor, wgpu};
use wgpu::util::DeviceExt;

/// Vertex flags.
pub const CUTOUT: u32 = 1;
pub const GREY: u32 = 2;
pub const CANVAS: u32 = 4;
/// A see-through material (glass, or a body whose texture has the windows).
pub const SEE_THROUGH: u32 = 8;

const MSAA: u32 = 4;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub nrm: [f32; 3],
    pub uv: [f32; 2],
    pub flags: u32,
}

const EMPTY_VERTEX: Vertex = Vertex {
    pos: [0.0; 3],
    nrm: [0.0; 3],
    uv: [0.0; 2],
    flags: 0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexSlot {
    Canvas,
    Other(usize),
    White,
}

#[derive(Clone, Debug)]
pub struct Batch {
    pub start: u32,
    pub count: u32,
    pub tex: TexSlot,
    pub transparent: bool,
}

/// Everything about the model that only changes when it's (re)loaded or the
/// set of parts showing the canvas changes.
pub struct MeshData {
    pub id: u64,
    pub vertices: Vec<Vertex>,
    pub batches: Vec<Batch>,
    /// The model's other textures: width, height, RGBA pixels.
    pub textures: Vec<Arc<(u32, u32, Vec<u8>)>>,
}

/// A changed part of the canvas (or all of it).
pub struct CanvasUpload {
    pub key: u64,
    pub size: [u32; 2],
    /// x, y, w, h of the part.
    pub region: [u32; 4],
    pub pixels: CanvasPixels,
}

pub enum CanvasPixels {
    Rgba(Vec<u8>),
    /// The layers are on the GPU already.
    Layers(crate::mixer::MixJob),
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Uniforms {
    pub view_proj: [f32; 16],
    pub eye: [f32; 4],
    /// x: flip V, y: lighting on, z: mute other textures, w: unused.
    pub params: [f32; 4],
}

pub struct WrapCallback {
    pub mesh: Option<Arc<MeshData>>,
    pub canvas: Option<Arc<CanvasUpload>>,
    /// Which canvas the GPU should be showing (doc key, or 0 for none).
    pub canvas_key: u64,
    /// The GPU writes the key of the canvas it holds here.
    pub gpu_canvas: Arc<AtomicU64>,
    pub uniforms: Uniforms,
    pub size_px: [u32; 2],
    pub clear: [f64; 3],
}

struct GpuTex {
    tex: wgpu::Texture,
    bind: wgpu::BindGroup,
}

struct GpuMesh {
    id: u64,
    vbuf: wgpu::Buffer,
    batches: Vec<Batch>,
    textures: Vec<GpuTex>,
}

struct Target {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolve: wgpu::TextureView,
    blit: wgpu::BindGroup,
}

pub struct Gpu {
    opaque: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    mip: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    uniform_bind: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    repeat: wgpu::Sampler,
    clamp: wgpu::Sampler,
    white: GpuTex,
    mesh: Option<GpuMesh>,
    canvas: Option<(u64, [u32; 2], GpuTex)>,
    target: Option<Target>,
}

const SCENE_WGSL: &str = r#"
struct U { view_proj: mat4x4<f32>, eye: vec4<f32>, params: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) nrm: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) flags: u32,
};
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) nrm: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) flags: u32,
    @location(3) wpos: vec3<f32>,
};

@vertex fn vs(v: VIn) -> VOut {
    var o: VOut;
    o.clip = u.view_proj * vec4<f32>(v.pos, 1.0);
    o.nrm = v.nrm;
    o.uv = v.uv;
    o.flags = v.flags;
    o.wpos = v.pos;
    return o;
}

fn shade(i: VOut, front: bool) -> vec4<f32> {
    var uv = i.uv;
    // Flip V is for the open image only; the model's own textures are read from disk as the game reads them.
    if (u.params.x > 0.5 && (i.flags & 4u) != 0u) { uv.y = 1.0 - uv.y; }
    let s = textureSample(tex, samp, uv);
    var c = s;
    let canvas = (i.flags & 4u) != 0u;
    if ((i.flags & 2u) != 0u) {
        c = vec4<f32>(0.55, 0.57, 0.6, 1.0);
    } else if (!canvas && u.params.z > 0.5) {
        let g = dot(c.rgb, vec3<f32>(0.3, 0.59, 0.11));
        c = vec4<f32>(vec3<f32>(g * 0.45 + 0.12), c.a);
    }
    var n = normalize(i.nrm);
    if (!front) { n = -n; }
    let v = normalize(u.eye.xyz - i.wpos);
    let l = normalize(v + vec3<f32>(0.0, 0.0, 0.8));
    let diff = max(dot(n, l), 0.0);
    let amb = 0.42 + 0.12 * n.z;
    let lit = mix(1.0, amb + 0.68 * diff, u.params.y);
    return vec4<f32>(c.rgb * lit, c.a);
}

@fragment fn fs_opaque(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = shade(i, front);
    if ((i.flags & 1u) != 0u && c.a < 0.5) { discard; }
    // See-through parts draw their solid areas here, with depth, like the
    // model editor; only the see-through areas are left for the blend pass.
    if ((i.flags & 8u) != 0u && c.a < 0.98) { discard; }
    return vec4<f32>(c.rgb, 1.0);
}

@fragment fn fs_blend(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = shade(i, front);
    if (c.a >= 0.98) { discard; }
    return vec4<f32>(c.rgb, max(c.a, 0.15));
}
"#;

const BLIT_WGSL: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
struct VOut { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
    var o: VOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.clip = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, i.uv);
}
"#;

fn mips_for(w: u32, h: u32) -> u32 {
    32 - w.max(h).max(1).leading_zeros()
}

impl Gpu {
    /// Set up pipelines and put them where the paint callback finds them.
    pub fn install(rs: &egui_wgpu::RenderState) {
        let gpu = Gpu::new(&rs.device, &rs.queue, rs.target_format);
        rs.renderer.write().callback_resources.insert(gpu);
    }

    fn new(device: &wgpu::Device, queue: &wgpu::Queue, target: wgpu::TextureFormat) -> Gpu {
        let scene = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wrap scene"),
            source: wgpu::ShaderSource::Wgsl(SCENE_WGSL.into()),
        });
        let blit = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wrap blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wrap uniforms"),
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
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wrap texture"),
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
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wrap uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wrap uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wrap scene"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wrap blit"),
            bind_group_layouts: &[Some(&tex_layout)],
            immediate_size: 0,
        });
        let attrs =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Uint32];
        let scene_pipe = |fs: &str, blend: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&scene_layout),
                vertex: wgpu::VertexState {
                    module: &scene,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attrs,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!blend),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: MSAA,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &scene,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let blit_pipe = |format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("wrap blit"),
                layout: Some(&blit_layout),
                vertex: wgpu::VertexState {
                    module: &blit,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &blit,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = |mode: wgpu::AddressMode, aniso: u16| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("wrap"),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: aniso,
                ..Default::default()
            })
        };
        let repeat = sampler(wgpu::AddressMode::Repeat, 8);
        let clamp = sampler(wgpu::AddressMode::ClampToEdge, 1);
        let white_tex = device.create_texture(&tex_desc(1, 1, 1));
        write_region(queue, &white_tex, [0, 0, 1, 1], &[255, 255, 255, 255]);
        let white_bind = bind_tex(
            device,
            &tex_layout,
            &white_tex.create_view(&Default::default()),
            &repeat,
        );
        Gpu {
            opaque: scene_pipe("fs_opaque", false),
            blend: scene_pipe("fs_blend", true),
            mip: blit_pipe(COLOR),
            blit: blit_pipe(target),
            uniforms,
            uniform_bind,
            white: GpuTex {
                tex: white_tex,
                bind: white_bind,
            },
            tex_layout,
            repeat,
            clamp,
            mesh: None,
            canvas: None,
            target: None,
        }
    }

    fn make_tex(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> GpuTex {
        let tex = device.create_texture(&tex_desc(w, h, mips_for(w, h)));
        write_region(queue, &tex, [0, 0, w, h], rgba);
        self.gen_mips(device, enc, &tex);
        let view = tex.create_view(&Default::default());
        let bind = self.bind_tex(device, &view, &self.repeat);
        GpuTex { tex, bind }
    }

    fn bind_tex(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        bind_tex(device, &self.tex_layout, view, sampler)
    }
}

fn bind_tex(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wrap texture"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }
}

impl Gpu {
    /// Rebuild every mip level from the one above it.
    fn gen_mips(&self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture) {
        let level_view = |l: u32| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: l,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        for l in 1..tex.mip_level_count() {
            let src = level_view(l - 1);
            let dst = level_view(l);
            let bind = self.bind_tex(device, &src, &self.clamp);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wrap mip"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst,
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
            pass.set_pipeline(&self.mip);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    fn ensure_target(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let make = |format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("wrap target"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
            })
        };
        let msaa = make(COLOR, MSAA, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wrap depth"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: MSAA,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let resolve = make(
            COLOR,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        // egui's frame expects gamma-encoded values, so read the sRGB image raw.
        let raw = resolve.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        });
        let blit = self.bind_tex(device, &raw, &self.clamp);
        self.target = Some(Target {
            size,
            msaa: msaa.create_view(&Default::default()),
            depth: depth.create_view(&Default::default()),
            resolve: resolve.create_view(&Default::default()),
            blit,
        });
    }
}

fn tex_desc(w: u32, h: u32, mips: u32) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some("wrap texture"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: COLOR,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
    }
}

fn write_region(queue: &wgpu::Queue, tex: &wgpu::Texture, r: [u32; 4], rgba: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: r[0],
                y: r[1],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * r[2]),
            rows_per_image: Some(r[3]),
        },
        wgpu::Extent3d {
            width: r[2],
            height: r[3],
            depth_or_array_layers: 1,
        },
    );
}

impl CallbackTrait for WrapCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        enc: &mut wgpu::CommandEncoder,
        res: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(gpu) = res.get_mut::<Gpu>() else {
            return Vec::new();
        };
        let max = device.limits().max_texture_dimension_2d;

        // Model.
        match &self.mesh {
            None => gpu.mesh = None,
            Some(m) if gpu.mesh.as_ref().is_none_or(|g| g.id != m.id) => {
                let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("wrap vertices"),
                    // Never empty: wgpu refuses empty buffers (everything may be hidden).
                    contents: if m.vertices.is_empty() {
                        bytemuck::bytes_of(&EMPTY_VERTEX)
                    } else {
                        bytemuck::cast_slice(&m.vertices)
                    },
                    usage: wgpu::BufferUsages::VERTEX,
                });
                let textures = m
                    .textures
                    .iter()
                    .map(|t| {
                        let (w, h, px) = &**t;
                        if *w == 0 || *h == 0 || *w > max || *h > max {
                            gpu.make_tex(device, queue, enc, 1, 1, &[255, 255, 255, 255])
                        } else {
                            gpu.make_tex(device, queue, enc, *w, *h, px)
                        }
                    })
                    .collect();
                gpu.mesh = Some(GpuMesh {
                    id: m.id,
                    vbuf,
                    batches: m.batches.clone(),
                    textures,
                });
            }
            _ => {}
        }

        // Canvas.
        if let Some(up) = &self.canvas {
            let [w, h] = up.size;
            if w > 0 && h > 0 && w <= max && h <= max {
                let same = gpu
                    .canvas
                    .as_ref()
                    .is_some_and(|(k, s, _)| *k == up.key && *s == up.size);
                let full = up.region == [0, 0, w, h];
                if same || full {
                    if !same {
                        let tex = device.create_texture(&tex_desc(w, h, mips_for(w, h)));
                        let view = tex.create_view(&Default::default());
                        let bind = gpu.bind_tex(device, &view, &gpu.repeat);
                        gpu.canvas = Some((up.key, up.size, GpuTex { tex, bind }));
                    }
                    let (_, _, t) = gpu.canvas.as_ref().unwrap();
                    match &up.pixels {
                        CanvasPixels::Rgba(data) => write_region(queue, &t.tex, up.region, data),
                        CanvasPixels::Layers(job) => {
                            let to = t.tex.create_view(&wgpu::TextureViewDescriptor {
                                format: Some(wgpu::TextureFormat::Rgba8Unorm),
                                mip_level_count: Some(1),
                                ..Default::default()
                            });
                            job.draw(enc, &to);
                        }
                    }
                    gpu.gen_mips(device, enc, &t.tex);
                }
            }
        }
        if self.canvas_key == 0 {
            gpu.canvas = None;
        }
        self.gpu_canvas.store(
            gpu.canvas.as_ref().map_or(0, |(k, _, _)| *k),
            Ordering::Relaxed,
        );

        // Draw.
        let size = [self.size_px[0].max(1), self.size_px[1].max(1)];
        gpu.ensure_target(device, size);
        queue.write_buffer(&gpu.uniforms, 0, bytemuck::bytes_of(&self.uniforms));
        let target = gpu.target.as_ref().unwrap();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wrap scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.msaa,
                depth_slice: None,
                resolve_target: Some(&target.resolve),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: self.clear[0],
                        g: self.clear[1],
                        b: self.clear[2],
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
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
        if let Some(mesh) = gpu.mesh.as_ref().filter(|m| !m.batches.is_empty()) {
            pass.set_bind_group(0, &gpu.uniform_bind, &[]);
            pass.set_vertex_buffer(0, mesh.vbuf.slice(..));
            for transparent in [false, true] {
                pass.set_pipeline(if transparent { &gpu.blend } else { &gpu.opaque });
                // See-through batches go in both passes: solid areas first, then glass.
                for b in mesh
                    .batches
                    .iter()
                    .filter(|b| b.transparent || !transparent)
                {
                    let bind = match b.tex {
                        TexSlot::Canvas => gpu
                            .canvas
                            .as_ref()
                            .filter(|(k, _, _)| *k == self.canvas_key)
                            .map_or(&gpu.white.bind, |(_, _, t)| &t.bind),
                        TexSlot::Other(i) => {
                            mesh.textures.get(i).map_or(&gpu.white.bind, |t| &t.bind)
                        }
                        TexSlot::White => &gpu.white.bind,
                    };
                    pass.set_bind_group(1, bind, &[]);
                    pass.draw(b.start..b.start + b.count, 0..1);
                }
            }
        }
        drop(pass);
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &CallbackResources,
    ) {
        let Some(t) = res
            .get::<Gpu>()
            .and_then(|g| g.target.as_ref().map(|t| (g, t)))
        else {
            return;
        };
        let (gpu, target) = t;
        pass.set_pipeline(&gpu.blit);
        pass.set_bind_group(0, &target.blit, &[]);
        pass.draw(0..3, 0..1);
    }
}

use eframe::egui;
