//! Headless drawing with wgpu: no window, the picture is read back from the GPU.

use wgpu::util::DeviceExt;

use crate::R;
use crate::texture::Texture;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub nrm: [f32; 3],
    pub uv: [f32; 2],
}

/// how a material is drawn: 0 solid, 1 glow (added), 2 glass (blended)
pub struct Draw<'a> {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub kind: u32,
    pub albedo: &'a wgpu::Texture,
    pub normal: Option<&'a wgpu::Texture>,
    pub spec: Option<&'a wgpu::Texture>,
}

pub struct Gpu {
    pub device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: [wgpu::RenderPipeline; 3],
    material_layout: wgpu::BindGroupLayout,
    globals_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    irr: wgpu::TextureView,
    refl: wgpu::TextureView,
    pub adapter: String,
}

const TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm; // the shader encodes sRGB itself
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty, count: None }
}

fn tex_entry(binding: u32, view_dimension: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    entry(binding, wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension,
        multisampled: false,
    })
}

const UNIFORM: wgpu::BindingType =
    wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };

impl Gpu {
    pub fn new(software: bool, irr: &Texture, refl: &Texture) -> R<Gpu> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: software,
            ..Default::default()
        }))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: wgpu::Features::TEXTURE_COMPRESSION_BC,
            ..Default::default()
        }))?;
        let info = adapter.get_info();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(include_str!("picture.wgsl").into()),
        });
        let cube = wgpu::TextureViewDimension::Cube;
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0, UNIFORM), tex_entry(1, cube), tex_entry(2, cube),
                       entry(3, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))],
        });
        let d2 = wgpu::TextureViewDimension::D2;
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0, UNIFORM), tex_entry(1, d2), tex_entry(2, d2), tex_entry(3, d2)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&globals_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let pipeline = |blend: Option<wgpu::BlendState>, depth_write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attrs,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: TARGET, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(), // no culling
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::{BlendComponent as C, BlendFactor as B, BlendOperation::Add};
        let glow = wgpu::BlendState {
            color: C { src_factor: B::One, dst_factor: B::One, operation: Add },
            alpha: C { src_factor: B::Zero, dst_factor: B::One, operation: Add },
        };
        let pipelines = [pipeline(None, true), pipeline(Some(glow), false),
                         pipeline(Some(wgpu::BlendState::ALPHA_BLENDING), false)];
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let cube_view = |t: &Texture| -> R<wgpu::TextureView> {
            Ok(upload(&device, &queue, t, false)?.create_view(&wgpu::TextureViewDescriptor { dimension: Some(cube), ..Default::default() }))
        };
        let (irr, refl) = (cube_view(irr)?, cube_view(refl)?);
        let adapter = format!("{} ({:?})", info.name, info.backend);
        Ok(Gpu { device, queue, pipelines, material_layout, globals_layout, sampler, irr, refl, adapter })
    }

    pub fn upload(&self, t: &Texture, srgb: bool) -> R<wgpu::Texture> {
        upload(&self.device, &self.queue, t, srgb)
    }

    /// draws solid pieces, then glass, then glow, at `size` px; -> RGBA8 rows, top first
    pub fn draw(&self, draws: &[Draw], size: u32, focal: f32, gain: f32, glow: f32) -> R<Vec<u8>> {
        let d = &self.device;
        let target_desc = |format, usage| wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        };
        let color = d.create_texture(&target_desc(TARGET, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC));
        let depth = d.create_texture(&target_desc(DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT));
        let uniform = |data: &[u8]| d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: data,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let globals = uniform(bytemuck::cast_slice(&[focal, gain, glow, 0.0]));
        let globals_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.globals_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.irr) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.refl) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        struct Ready { vb: wgpu::Buffer, ib: wgpu::Buffer, count: u32, kind: u32, group: wgpu::BindGroup }
        let ready: Vec<Ready> = draws.iter().map(|dr| {
            let view = |t: &wgpu::Texture| t.create_view(&Default::default());
            let (alb, nrm, spec) = (view(dr.albedo), view(dr.normal.unwrap_or(dr.albedo)), view(dr.spec.unwrap_or(dr.albedo)));
            let mat = uniform(bytemuck::cast_slice(&[dr.kind, dr.normal.is_some() as u32, dr.spec.is_some() as u32, 0]));
            let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.material_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: mat.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&alb) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&nrm) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&spec) },
                ],
            });
            let buf = |contents: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
            Ready {
                vb: buf(bytemuck::cast_slice(&dr.vertices), wgpu::BufferUsages::VERTEX),
                ib: buf(bytemuck::cast_slice(&dr.indices), wgpu::BufferUsages::INDEX),
                count: dr.indices.len() as u32,
                kind: dr.kind,
                group,
            }
        }).collect();
        let row = (size * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * size) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let color_view = color.create_view(&Default::default());
            let depth_view = depth.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &globals_group, &[]);
            for kind in [0, 2, 1] {
                pass.set_pipeline(&self.pipelines[kind as usize]);
                for r in ready.iter().filter(|r| r.kind == kind) {
                    pass.set_bind_group(1, &r.group, &[]);
                    pass.set_vertex_buffer(0, r.vb.slice(..));
                    pass.set_index_buffer(r.ib.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..r.count, 0, 0..1);
                }
            }
        }
        enc.copy_texture_to_buffer(
            color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        d.poll(wgpu::PollType::wait_indefinitely())?;
        let mapped = readback.slice(..).get_mapped_range()?;
        Ok(mapped.chunks(row as usize).flat_map(|r| &r[..size as usize * 4]).copied().collect())
    }
}

/// a game texture on the GPU, still block-compressed; `srgb` picks the sRGB or the linear view of its format
fn upload(device: &wgpu::Device, queue: &wgpu::Queue, t: &Texture, srgb: bool) -> R<wgpu::Texture> {
    let format = if srgb { t.format.add_srgb_suffix() } else { t.format.remove_srgb_suffix() };
    let size = wgpu::Extent3d { width: t.width, height: t.height, depth_or_array_layers: t.layers };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: t.mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (bw, bh) = format.block_dimensions();
    let block = format.block_copy_size(None).ok_or("no block size")?;
    for (mip, faces) in t.mips.iter().enumerate() {
        let ext = size.mip_level_size(mip as u32, wgpu::TextureDimension::D2).physical_size(format);
        for (layer, data) in faces.iter().enumerate() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: mip as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer as u32 },
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ext.width / bw * block), rows_per_image: Some(ext.height / bh) },
                wgpu::Extent3d { depth_or_array_layers: 1, ..ext },
            );
        }
    }
    Ok(tex)
}
