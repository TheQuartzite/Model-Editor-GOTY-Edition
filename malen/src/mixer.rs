//! Puts the layers together on the GPU.
//!
//! Each open image keeps its layers there, and only pixels that changed are sent.
//! Moving an opacity slider, hiding a layer or changing its blend mode sends none.
//! `document::composite_region` does the same on the processor: it is what saving
//! uses, and what the canvas falls back to. Both must give the same picture.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use eframe::egui::{TextureId, mutex::RwLock};
use eframe::egui_wgpu::{self, wgpu};
use image::RgbaImage;

use crate::doc::ChannelView;
use crate::document::{BlendMode, Layer};

/// Images with more layer data than this are put together on the processor, and
/// images in other tabs give their share back when all of them hold more.
pub const BUDGET: u64 = 1 << 30;
/// The most layers a texture holds.
const MAX_LAYERS: usize = 256;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Shader mode: colours as they are, not multiplied by alpha.
const STRAIGHT: u32 = 6;

const WGSL: &str = r#"
struct Params { count: u32, mode: u32, a: u32, b: u32, layers: array<vec4<f32>, 256> };
@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var tex: texture_2d_array<f32>;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, 1.0 - f32(i & 2u) * 2.0, 0.0, 1.0);
}

// The numbers are `BlendMode as u32`.
fn blend(mode: u32, b: f32, s: f32) -> f32 {
    switch mode {
        case 1u: { return b * s; }
        case 2u: { return b + s - b * s; }
        case 3u: {
            if (b <= 0.5) { return 2.0 * b * s; }
            return 1.0 - 2.0 * (1.0 - b) * (1.0 - s);
        }
        case 4u: { return min(b, s); }
        case 5u: { return max(b, s); }
        case 6u: { return abs(b - s); }
        case 7u: { return min(b + s, 1.0); }
        case 8u: {
            if (b <= 0.0) { return 0.0; }
            if (s >= 1.0) { return 1.0; }
            return min(b / (1.0 - s), 1.0);
        }
        case 9u: {
            if (b >= 1.0) { return 1.0; }
            if (s <= 0.0) { return 0.0; }
            return 1.0 - min((1.0 - b) / s, 1.0);
        }
        default: { return s; }
    }
}

@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(pos.xy);
    var acc = vec4<f32>(0.0);
    for (var n = 0u; n < u.count; n++) {
        let l = u.layers[n];
        let p = textureLoad(tex, at, i32(l.x), 0);
        let sa = p.a * l.z;
        let mode = u32(l.y);
        // The bottom layer as it is: colour under zero alpha matters in game textures.
        if (n == 0u) { acc = vec4<f32>(p.rgb, sa); continue; }
        if (sa <= 0.0) { continue; }
        if (sa >= 1.0 && mode == 0u) { acc = vec4<f32>(p.rgb, 1.0); continue; }
        let ba = acc.a;
        let oa = sa + ba * (1.0 - sa);
        var mixed = p.rgb;
        if (mode != 0u) {
            let m = vec3<f32>(
                blend(mode, acc.r, p.r), blend(mode, acc.g, p.g), blend(mode, acc.b, p.b));
            mixed = (1.0 - ba) * p.rgb + ba * m;
        }
        let c = (mixed * sa + acc.rgb * ba * (1.0 - sa)) / oa;
        acc = vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), oa);
    }
    // Rounded to whole steps before anything else, as the processor does it.
    let q = vec4<u32>(acc * 255.0 + 0.5);
    var o = q;
    switch u.mode {
        case 0u: { o = vec4<u32>((q.rgb * q.a + 127u) / 255u, q.a); }
        case 1u: { o = vec4<u32>(q.rgb, 255u); }
        case 2u: { o = vec4<u32>(q.rrr, 255u); }
        case 3u: { o = vec4<u32>(q.ggg, 255u); }
        case 4u: { o = vec4<u32>(q.bbb, 255u); }
        case 5u: { o = vec4<u32>(q.aaa, 255u); }
        default: {}
    }
    return vec4<f32>(o) / 255.0;
}
"#;

type Region = (u32, u32, u32, u32);

pub struct Mixer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Arc<RwLock<egui_wgpu::Renderer>>,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// Pictures egui may still draw this frame, to be let go in the next one.
    unused: Arc<Mutex<Vec<TextureId>>>,
    /// The graphics memory ran out: the processor does it from then on.
    full: AtomicBool,
}

/// One image's layers on the GPU, and the picture they make.
pub struct Mixed {
    size: (u32, u32),
    layers: wgpu::Texture,
    /// What each slice of `layers` holds. A `Weak` also makes every edit of those
    /// pixels move them to a new `Arc`, so the same pointer means the same pixels.
    slots: Vec<Weak<RgbaImage>>,
    /// The slice of each layer, bottom first, when the picture was last made.
    order: Vec<Option<usize>>,
    /// For the canvas, and for the wrapped view.
    params: [wgpu::Buffer; 2],
    binds: [wgpu::BindGroup; 2],
    picture: wgpu::Texture,
    id: TextureId,
    unused: Arc<Mutex<Vec<TextureId>>>,
}

impl Drop for Mixed {
    fn drop(&mut self) {
        if let Ok(mut u) = self.unused.lock() {
            u.push(self.id);
        }
    }
}

/// Draws the layers into a texture of the image's size.
#[derive(Clone)]
pub struct MixJob {
    pipeline: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    region: Region,
}

impl MixJob {
    /// `to` must be an `Rgba8Unorm` view.
    pub fn draw(&self, enc: &mut wgpu::CommandEncoder, to: &wgpu::TextureView) {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("layers"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: to,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let (x0, y0, x1, y1) = self.region;
        pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn shown(l: &Layer) -> bool {
    l.visible && l.opacity > 0.0
}

fn bytes((w, h): (u32, u32), layers: usize) -> u64 {
    w as u64 * h as u64 * 4 * layers as u64
}

impl Mixer {
    /// None when there is no graphics card that is worth it. `MALEN_BLEND=cpu` or
    /// `gpu` settles it by hand.
    pub fn new(rs: &egui_wgpu::RenderState) -> Option<Mixer> {
        let info = rs.adapter.get_info();
        let able = info.backend != wgpu::Backend::Gl;
        let wanted = match std::env::var("MALEN_BLEND").as_deref() {
            Ok("cpu") => false,
            Ok("gpu") => true,
            // Without a card the "GPU" is the processor, only slower.
            _ => info.device_type != wgpu::DeviceType::Cpu,
        };
        (able && wanted).then(|| Mixer::on(&rs.device, &rs.queue, rs.renderer.clone()))
    }

    fn on(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: Arc<RwLock<egui_wgpu::Renderer>>,
    ) -> Mixer {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("layers"),
            source: wgpu::ShaderSource::Wgsl(WGSL.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("layers"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("layers"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("layers"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Mixer {
            device: device.clone(),
            queue: queue.clone(),
            renderer,
            pipeline,
            layout,
            unused: Default::default(),
            full: AtomicBool::new(false),
        }
    }

    /// Call at the start of a frame.
    pub fn tidy(&self) {
        let ids = std::mem::take(&mut *self.unused.lock().unwrap());
        if !ids.is_empty() {
            let mut r = self.renderer.write();
            for id in &ids {
                r.free_texture(id);
            }
        }
    }

    /// Bring `mixed` up to date with `layers`, of which `dirty` may have changed.
    /// False when the processor has to do it; `mixed` is None then.
    pub fn update(
        &self,
        mixed: &mut Option<Mixed>,
        size: (u32, u32),
        layers: &[Layer],
        view: ChannelView,
        mut dirty: Option<Region>,
    ) -> bool {
        let whole = (0, 0, size.0, size.1);
        if mixed.as_ref().is_some_and(|m| m.size != size) {
            *mixed = None;
        }
        if mixed.is_none() {
            dirty = Some(whole);
        }
        let Some(dirty) = dirty.filter(|r| r.0 < r.2 && r.1 < r.3) else {
            return mixed.is_some();
        };
        let max = self.device.limits().max_texture_dimension_2d;
        let need = layers.iter().filter(|l| shown(l)).count().max(1);
        let possible = size.0 > 0
            && size.1 > 0
            && size.0.max(size.1) <= max
            && need <= MAX_LAYERS
            && bytes(size, need) <= BUDGET
            && !self.full.load(Ordering::Relaxed);
        if !possible || !self.make_room(mixed, size, layers, need) {
            *mixed = None;
            return false;
        }
        let m = mixed.as_mut().unwrap();
        self.send(m, layers, dirty, dirty == whole);
        self.write_params(m, layers, view);
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.job(m, 0, dirty)
            .draw(&mut enc, &m.picture.create_view(&Default::default()));
        self.queue.submit([enc.finish()]);
        true
    }

    /// A job that puts the layers together for the wrapped view, as they were when
    /// [`Mixer::update`] was last called.
    pub fn straight(&self, m: &Mixed, region: Region) -> MixJob {
        self.job(m, 1, region)
    }

    fn job(&self, m: &Mixed, which: usize, region: Region) -> MixJob {
        MixJob {
            pipeline: self.pipeline.clone(),
            bind: m.binds[which].clone(),
            region,
        }
    }

    /// Have a slice for each layer that shows. False when the memory ran out.
    fn make_room(
        &self,
        mixed: &mut Option<Mixed>,
        size: (u32, u32),
        layers: &[Layer],
        need: usize,
    ) -> bool {
        // Slices of hidden layers are only given up when there is no room to grow.
        let hidden = mixed.as_ref().map_or(0, |m| {
            let kept = |l: &&Layer| !shown(l) && m.slot_of(l).is_some();
            layers.iter().filter(kept).count()
        });
        let fits = |n: usize| n <= MAX_LAYERS && bytes(size, n) <= BUDGET;
        let want = if fits(need + hidden) {
            need + hidden
        } else {
            need
        };
        if mixed.as_ref().is_some_and(|m| m.slots.len() >= want) {
            return true;
        }
        // One to spare, so that not every new layer copies all of them.
        let count = if want > 1 && fits(want + 1) {
            want + 1
        } else {
            want
        };
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let texture = |count: usize, usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("layers"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: count as u32,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let stack = texture(
            count,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        );
        let picture = mixed.is_none().then(|| {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
            texture(1, usage)
        });
        let result = std::pin::pin!(scope.pop());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        if let std::task::Poll::Ready(Some(_)) = result.poll(&mut cx) {
            self.full.store(true, Ordering::Relaxed);
            return false;
        }
        let params = [(); 2].map(|()| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("layers"),
                size: 16 + 16 * MAX_LAYERS as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let all = stack.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let binds = [0, 1].map(|i| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("layers"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: params[i].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&all),
                    },
                ],
            })
        });
        match (mixed.as_mut(), picture) {
            (Some(m), _) => {
                let mut enc = self.device.create_command_encoder(&Default::default());
                enc.copy_texture_to_texture(
                    m.layers.as_image_copy(),
                    stack.as_image_copy(),
                    m.layers.size(),
                );
                self.queue.submit([enc.finish()]);
                m.layers = stack;
                m.slots.resize_with(count, Weak::new);
                m.params = params;
                m.binds = binds;
            }
            (None, Some(picture)) => {
                let id = self
                    .renderer
                    .write()
                    .register_native_texture_with_sampler_options(
                        &self.device,
                        &picture.create_view(&Default::default()),
                        wgpu::SamplerDescriptor {
                            label: Some("canvas"),
                            mag_filter: wgpu::FilterMode::Nearest,
                            min_filter: wgpu::FilterMode::Linear,
                            ..Default::default()
                        },
                    );
                *mixed = Some(Mixed {
                    size,
                    layers: stack,
                    slots: (0..count).map(|_| Weak::new()).collect(),
                    order: Vec::new(),
                    params,
                    binds,
                    picture,
                    id,
                    unused: self.unused.clone(),
                });
            }
            (None, None) => unreachable!("a new image gets a picture"),
        }
        true
    }

    /// Send the pixels the GPU doesn't have yet. Returns how many that were.
    fn send(&self, m: &mut Mixed, layers: &[Layer], dirty: Region, whole: bool) -> u64 {
        let before = std::mem::take(&mut m.order);
        let mut order: Vec<Option<usize>> = layers.iter().map(|l| m.slot_of(l)).collect();
        let mut taken: Vec<bool> = vec![false; m.slots.len()];
        for s in order.iter().flatten() {
            taken[*s] = true;
        }
        let mut sent = 0;
        for (i, l) in layers.iter().enumerate() {
            if !shown(l) || order[i].is_some() {
                continue;
            }
            // While one part of a layer is painted on, its slice has the rest.
            let same = (!whole && before.len() == layers.len())
                .then(|| before[i])
                .flatten()
                .filter(|s| !taken[*s]);
            let free = |dead: bool| {
                (0..taken.len()).find(|s| !taken[*s] && (!dead || m.slots[*s].strong_count() == 0))
            };
            let slot = same.or_else(|| free(true)).or_else(|| free(false));
            let slot = slot.unwrap_or_else(|| {
                // No room to keep hidden layers: one of them gives way.
                let h = (0..layers.len())
                    .find(|&j| !shown(&layers[j]) && order[j].is_some())
                    .expect("a slice for each layer that shows");
                order[h].take().unwrap()
            });
            let r = if same.is_some() {
                dirty
            } else {
                (0, 0, m.size.0, m.size.1)
            };
            self.send_part(m, slot, &l.pixels, r);
            sent += (r.2 - r.0) as u64 * (r.3 - r.1) as u64;
            m.slots[slot] = Arc::downgrade(&l.pixels);
            taken[slot] = true;
            order[i] = Some(slot);
            if same.is_none() {
                // Whole layers one at a time, so their copies don't pile up.
                self.queue.submit([]);
            }
        }
        m.order = order;
        sent
    }

    fn send_part(&self, m: &Mixed, slot: usize, px: &RgbaImage, (x0, y0, x1, y1): Region) {
        let row = m.size.0 as usize * 4;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &m.layers,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: x0,
                    y: y0,
                    z: slot as u32,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &px.as_raw()[y0 as usize * row + x0 as usize * 4..],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: x1 - x0,
                height: y1 - y0,
                depth_or_array_layers: 1,
            },
        );
    }

    fn write_params(&self, m: &Mixed, layers: &[Layer], view: ChannelView) {
        let list: Vec<[f32; 4]> = layers
            .iter()
            .zip(&m.order)
            .filter(|(l, _)| shown(l))
            .filter_map(|(l, slot)| Some([(*slot)? as f32, blend_number(l.blend), l.opacity, 0.0]))
            .collect();
        let canvas = match view {
            ChannelView::All => 0,
            ChannelView::Rgb => 1,
            v => 2 + v.channel().unwrap_or(0) as u32,
        };
        for (buf, mode) in m.params.iter().zip([canvas, STRAIGHT]) {
            let head = [list.len() as u32, mode, 0, 0];
            self.queue.write_buffer(buf, 0, bytemuck::cast_slice(&head));
            if !list.is_empty() {
                self.queue
                    .write_buffer(buf, 16, bytemuck::cast_slice(&list));
            }
        }
    }
}

fn blend_number(b: BlendMode) -> f32 {
    b as u32 as f32
}

impl Mixed {
    pub fn id(&self) -> TextureId {
        self.id
    }

    /// The graphics memory this takes.
    pub fn bytes(&self) -> u64 {
        bytes(self.size, self.slots.len() + 1)
    }

    fn slot_of(&self, l: &Layer) -> Option<usize> {
        let of = Arc::downgrade(&l.pixels);
        self.slots.iter().position(|s| s.ptr_eq(&of))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{DocState, composite_region};
    use eframe::egui::Color32;

    /// None on machines without any Vulkan, Metal or DirectX, where there is
    /// nothing to test.
    fn mixer() -> Option<Mixer> {
        fn wait<T>(f: impl Future<Output = T>) -> T {
            let mut f = std::pin::pin!(f);
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            loop {
                if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                    return v;
                }
            }
        }
        let instance = wgpu::Instance::default();
        let adapter = wait(instance.request_adapter(&Default::default())).ok()?;
        if adapter.get_info().backend == wgpu::Backend::Gl {
            return None;
        }
        let (device, queue) = wait(adapter.request_device(&Default::default())).ok()?;
        let renderer = egui_wgpu::Renderer::new(&device, FORMAT, Default::default());
        Some(Mixer::on(&device, &queue, Arc::new(RwLock::new(renderer))))
    }

    impl Mixer {
        fn read(&self, tex: &wgpu::Texture) -> Vec<u8> {
            let (w, h) = (tex.width(), tex.height());
            let row = (w * 4).next_multiple_of(256);
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: row as u64 * h as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                tex.size(),
            );
            self.queue.submit([enc.finish()]);
            buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let data = buf.slice(..).get_mapped_range().unwrap();
            data.chunks(row as usize)
                .flat_map(|r| r[..w as usize * 4].to_vec())
                .collect()
        }

        fn straight_picture(&self, m: &Mixed) -> Vec<u8> {
            let to = self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: m.picture.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            self.straight(m, (0, 0, m.size.0, m.size.1))
                .draw(&mut enc, &to.create_view(&Default::default()));
            self.queue.submit([enc.finish()]);
            self.read(&to)
        }
    }

    /// The two may round differently, but by no more than one step of 255.
    fn same(gpu: &[u8], cpu: &[u8], what: &str) {
        assert_eq!(gpu.len(), cpu.len());
        let far = gpu.iter().zip(cpu).position(|(a, b)| a.abs_diff(*b) > 1);
        if let Some(i) = far {
            let i = i / 4 * 4;
            panic!(
                "{what}: pixel {}: {:?} {:?}",
                i / 4,
                &gpu[i..i + 4],
                &cpu[i..i + 4]
            );
        }
    }

    /// Every sort of pixel, with a good share fully clear and fully solid.
    fn noise(w: u32, h: u32, seed: u32) -> RgbaImage {
        let mut n = seed.wrapping_mul(0x9e37_79b9) | 1;
        RgbaImage::from_fn(w, h, |_, _| {
            n ^= n << 13;
            n ^= n >> 17;
            n ^= n << 5;
            let [r, g, b, a] = n.to_le_bytes();
            let pick = |v: u8| match v {
                0..40 => 0,
                216.. => 255,
                v => v,
            };
            image::Rgba([pick(r), pick(g), pick(b), pick(a)])
        })
    }

    const SIZE: (u32, u32) = (90, 70);
    const WHOLE: Option<Region> = Some((0, 0, SIZE.0, SIZE.1));

    fn check(mixer: &Mixer, m: &Option<Mixed>, st: &DocState, what: &str) {
        let got = mixer.straight_picture(m.as_ref().unwrap());
        same(&got, st.flatten().as_raw(), what);
    }

    #[test]
    fn the_gpu_gives_the_same_picture() {
        let Some(mixer) = mixer() else {
            eprintln!("no graphics: not tested");
            return;
        };
        let (w, h) = SIZE;
        for blend in BlendMode::ALL {
            for opacity in [1.0, 0.4] {
                let mut st = DocState::new(Layer::new("a", noise(w, h, 1)));
                st.layers.push(Layer::new("b", noise(w, h, 2)));
                st.layers.push(Layer::new("c", noise(w, h, 3)));
                st.layers[1].blend = blend;
                st.layers[1].opacity = opacity;
                st.layers[2].opacity = opacity;
                let mut m = None;
                assert!(mixer.update(&mut m, SIZE, &st.layers, ChannelView::All, WHOLE));
                check(&mixer, &m, &st, blend.name());
            }
        }
        // What the canvas shows, in each view.
        let img = noise(w, h, 9);
        let st = DocState::new(Layer::new("a", img.clone()));
        let mut m = None;
        for view in ChannelView::ALL {
            assert!(mixer.update(&mut m, SIZE, &st.layers, view, WHOLE));
            let want: Vec<u8> = img
                .pixels()
                .flat_map(|p| {
                    let [r, g, b, a] = p.0;
                    match view {
                        ChannelView::All => Color32::from_rgba_unmultiplied(r, g, b, a),
                        ChannelView::Rgb => Color32::from_rgb(r, g, b),
                        v => Color32::from_gray(p.0[v.channel().unwrap()]),
                    }
                    .to_array()
                })
                .collect();
            same(
                &mixer.read(&m.as_ref().unwrap().picture),
                &want,
                view.short(),
            );
        }
    }

    #[test]
    fn only_changed_pixels_are_sent() {
        let Some(mixer) = mixer() else {
            eprintln!("no graphics: not tested");
            return;
        };
        let (w, h) = SIZE;
        let all = w as u64 * h as u64;
        let mut m = None;
        // What `update` does, but telling how much was sent.
        let mut go = |st: &DocState, r: Region, what: &str| {
            let need = st.layers.iter().filter(|l| shown(l)).count().max(1);
            assert!(mixer.make_room(&mut m, SIZE, &st.layers, need));
            let mm = m.as_mut().unwrap();
            let sent = mixer.send(mm, &st.layers, r, Some(r) == WHOLE);
            mixer.write_params(mm, &st.layers, ChannelView::All);
            check(&mixer, &m, st, what);
            sent
        };
        let whole = WHOLE.unwrap();
        let mut st = DocState::new(Layer::new("a", noise(w, h, 1)));
        st.layers.push(Layer::new("b", noise(w, h, 2)));
        assert_eq!(go(&st, whole, "open"), 2 * all);
        let first = st.clone();
        // A stroke: the pixels part from the history's, then change in place.
        st.active = 1;
        for x in [10, 20] {
            for y in 5..9 {
                st.active_pixels_mut()
                    .put_pixel(x, y, image::Rgba([1, 2, 3, 255]));
            }
            assert_eq!(go(&st, (x, 5, x + 1, 9), "stroke"), 4);
        }
        // Opacity, blend mode, hiding and order send nothing.
        st.layers[1].opacity = 0.5;
        st.layers[1].blend = BlendMode::Screen;
        assert_eq!(go(&st, whole, "properties"), 0);
        st.layers[0].visible = false;
        assert_eq!(go(&st, whole, "hidden"), 0);
        st.layers[0].visible = true;
        assert_eq!(go(&st, whole, "shown"), 0);
        st.layers.swap(0, 1);
        assert_eq!(go(&st, whole, "order"), 0);
        // New layers send only themselves, however many there are.
        for i in 0..5 {
            st.layers.insert(1, Layer::new("n", noise(w, h, 10 + i)));
            assert_eq!(go(&st, whole, "new layer"), all);
        }
        st.layers.remove(2);
        assert_eq!(go(&st, whole, "deleted"), 0);
        // A change of everything, and going back to the start.
        st.active = 0;
        st.active_pixels_mut().put_pixel(0, 0, image::Rgba([9; 4]));
        assert_eq!(go(&st, whole, "adjusted"), all);
        go(&first, whole, "undone");
        // Nothing left to see.
        st.layers.iter_mut().for_each(|l| l.visible = false);
        go(&st, whole, "all hidden");
    }

    #[test]
    fn too_big_for_the_gpu() {
        let Some(mixer) = mixer() else { return };
        let one = Layer::new("a", RgbaImage::new(4, 4));
        let many = vec![one; MAX_LAYERS + 1];
        let mut m = None;
        let view = ChannelView::All;
        assert!(!mixer.update(&mut m, (4, 4), &many, view, Some((0, 0, 4, 4))));
        assert!(m.is_none());
        assert!(mixer.update(&mut m, (4, 4), &many[..256], view, Some((0, 0, 4, 4))));
    }

    /// `MALEN_BLEND` is not looked at. `cargo test --release -- --ignored bench --nocapture`
    #[test]
    #[ignore]
    fn bench_mixer_4096() {
        let Some(mixer) = mixer() else { return };
        let size = (4096, 4096);
        let whole = Some((0, 0, 4096, 4096));
        let view = ChannelView::All;
        let mut layers = vec![
            Layer::new("a", noise(4096, 4096, 1)),
            Layer::new("b", noise(4096, 4096, 2)),
        ];
        let mut m = None;
        let mut time = |what: &str, layers: &[Layer], r| {
            let t = std::time::Instant::now();
            assert!(mixer.update(&mut m, size, layers, view, r));
            let own = t.elapsed();
            mixer
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            eprintln!("{what}: {own:?}, GPU done after {:?}", t.elapsed());
        };
        time("open 2 layers", &layers, whole);
        layers[1].opacity = 0.5;
        time("opacity", &layers, whole);
        Arc::make_mut(&mut layers[1].pixels).put_pixel(0, 0, image::Rgba([0; 4]));
        time("one layer changed", &layers, whole);
        Arc::make_mut(&mut layers[1].pixels).put_pixel(9, 9, image::Rgba([0; 4]));
        time("100 x 100 changed", &layers, Some((0, 0, 100, 100)));
        let mut out = RgbaImage::new(4096, 4096);
        let t = std::time::Instant::now();
        composite_region(&layers, &mut out, 0, 0, 4096, 4096);
        eprintln!("processor, whole: {:?}", t.elapsed());
    }
}
