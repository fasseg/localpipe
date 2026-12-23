//! Copies a model into the memory of the graphics card.
//!
//! This may run on any thread. Nothing here waits for the thread that draws the window: the
//! data is written into fresh memory that only this thread sees, and the graphics card makes
//! the small versions of the textures itself.

use std::borrow::Cow;

use iced::wgpu;
use image::RgbaImage;

use crate::model::{Data, Material, Part, Texture, Wrap};

/// Bytes that are handed to the graphics card in one piece.
const PIECE: u64 = 32 << 20;

/// A model in the memory of the graphics card.
pub struct Model {
    /// From most to least detailed.
    pub levels: Vec<Level>,
    pub hulls: Option<Hulls>,
    /// What each material binds, in the order of [`Data::materials`].
    pub materials: Vec<wgpu::BindGroup>,
}

pub struct Level {
    pub vertices: wgpu::Buffer,
    /// Of a character: the bones that every corner follows.
    pub skin: Option<wgpu::Buffer>,
    pub parts: Vec<Part>,
}

pub struct Hulls {
    pub vertices: wgpu::Buffer,
    pub corners: u32,
}

/// What uploading needs from a device. Cheap to clone, so that a thread can take one along.
#[derive(Clone)]
pub struct Uploader {
    /// What a material binds: its numbers, and four textures with their samplers.
    pub layout: wgpu::BindGroupLayout,
    /// Halve a texture of measurements, and one of colours.
    halve: [wgpu::RenderPipeline; 2],
    halve_layout: wgpu::BindGroupLayout,
    smooth: wgpu::Sampler,
    /// Stand in for textures that a material does not have.
    white: wgpu::TextureView,
    level: wgpu::TextureView,
}

impl Uploader {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let texture = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: float,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let numbers = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let mut entries = vec![numbers];
        entries.extend((0..4).flat_map(|map| [texture(1 + 2 * map), sampler(2 + 2 * map)]));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport material"),
            entries: &entries,
        });

        let halve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport halve"),
            entries: &[texture(0), sampler(1)],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewport halve"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/mip.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewport halve"),
            bind_group_layouts: &[&halve_layout],
            push_constant_ranges: &[],
        });
        let halve = [false, true].map(|colour| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("viewport halve"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fragment"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(format(colour).into())],
                }),
                multiview: None,
                cache: None,
            })
        });
        let smooth = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewport halve"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let single = |pixel: [u8; 4]| {
            let size = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("viewport blank"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: format(false),
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let layout = wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: None,
            };
            queue.write_texture(texture.as_image_copy(), &pixel, layout, size);
            texture.create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self {
            layout,
            halve,
            halve_layout,
            smooth,
            white: single([255; 4]),
            // A normal texture without relief.
            level: single([128, 128, 255, 255]),
        }
    }

    pub fn upload(&self, device: &wgpu::Device, queue: &wgpu::Queue, data: &Data) -> Model {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let textures: Vec<(wgpu::TextureView, wgpu::Sampler)> = data
            .textures
            .iter()
            .map(|texture| {
                (self.texture(device, &mut encoder, texture), sampler(device, texture.wrap))
            })
            .collect();
        queue.submit([encoder.finish()]);

        let plain = sampler(device, [Wrap::Repeat; 2]);
        let materials = data.materials.iter().map(|material| {
            let numbers = filled(device, wgpu::BufferUsages::UNIFORM, &numbers(material));
            let maps = [
                material.maps.colour,
                material.maps.surface,
                material.maps.normal,
                material.maps.occlusion,
            ];
            let blank = [&self.white, &self.white, &self.level, &self.white];
            let mut entries =
                vec![wgpu::BindGroupEntry { binding: 0, resource: numbers.as_entire_binding() }];
            for (map, (index, blank)) in maps.into_iter().zip(blank).enumerate() {
                let (view, sampler) = match index.and_then(|index| textures.get(index)) {
                    Some((view, sampler)) => (view, sampler),
                    None => (blank, &plain),
                };
                let binding = 1 + 2 * map as u32;
                entries.push(wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(view),
                });
                entries.push(wgpu::BindGroupEntry {
                    binding: binding + 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                });
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("viewport material"),
                layout: &self.layout,
                entries: &entries,
            })
        });

        let vertex = wgpu::BufferUsages::VERTEX;
        Model {
            materials: materials.collect(),
            levels: data
                .meshes
                .iter()
                .map(|mesh| Level {
                    vertices: filled(device, vertex, &mesh.vertices),
                    skin: (!mesh.skin.is_empty()).then(|| filled(device, vertex, &mesh.skin)),
                    parts: mesh.parts.clone(),
                })
                .collect(),
            hulls: (!data.hulls.vertices.is_empty()).then(|| Hulls {
                vertices: filled(device, vertex, &data.hulls.vertices),
                corners: (data.hulls.vertices.len() / crate::model::HULL_VERTEX) as u32,
            }),
        }
    }

    /// Creates a texture with all its smaller versions. The commands to fill it go to
    /// `encoder`.
    fn texture(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &Texture,
    ) -> wgpu::TextureView {
        // An old graphics card may not hold a picture this large.
        let limit = device.limits().max_texture_dimension_2d;
        let (width, height) = texture.pixels.dimensions();
        let shrink = (width.max(height) as f32 / limit as f32).max(1.0);
        let pixels: Cow<'_, RgbaImage> = if shrink > 1.0 {
            let fit = |side: u32| ((side as f32 / shrink) as u32).clamp(1, limit);
            Cow::Owned(image::imageops::thumbnail(&texture.pixels, fit(width), fit(height)))
        } else {
            Cow::Borrowed(&texture.pixels)
        };
        let (width, height) = pixels.dimensions();
        let levels = width.max(height).ilog2() + 1;
        let format = format(texture.colour);
        let on_card = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("viewport texture"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });

        // The graphics card wants rows of a length it likes, in pieces of a size it accepts.
        let row = width as usize * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
        let rows_per_piece = (PIECE / padded as u64).max(1) as u32;
        for first in (0..height).step_by(rows_per_piece as usize) {
            let rows = rows_per_piece.min(height - first);
            let piece = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewport texture"),
                size: padded as u64 * u64::from(rows),
                usage: wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            });
            {
                let mut memory = piece.slice(..).get_mapped_range_mut();
                let from = &pixels.as_raw()[first as usize * row..][..rows as usize * row];
                if padded == row {
                    memory.copy_from_slice(from);
                } else {
                    for (to, from) in memory.chunks_exact_mut(padded).zip(from.chunks_exact(row)) {
                        to[..row].copy_from_slice(from);
                    }
                }
            }
            piece.unmap();
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &piece,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded as u32),
                        rows_per_image: None,
                    },
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &on_card,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: first, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d { width, height: rows, depth_or_array_layers: 1 },
            );
        }

        let level = |level: u32| {
            on_card.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        for smaller in 1..levels {
            let larger = level(smaller - 1);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("viewport halve"),
                layout: &self.halve_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&larger),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.smooth),
                    },
                ],
            });
            let view = level(smaller);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport halve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.halve[usize::from(texture.colour)]);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        on_card.create_view(&wgpu::TextureViewDescriptor::default())
    }
}

fn format(colour: bool) -> wgpu::TextureFormat {
    if colour { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm }
}

/// The `Material` of `scene.wgsl`.
fn numbers(material: &Material) -> Vec<u8> {
    let factors = [
        material.metallic,
        material.roughness,
        material.relief,
        material.occlusion,
        f32::from(u8::from(material.both_sides)),
        // The size of a uniform is a multiple of 16 bytes.
        0.0,
        0.0,
        0.0,
    ];
    material.colour.iter().chain(&factors).flat_map(|number| number.to_le_bytes()).collect()
}

/// A buffer with the given content. The content is written before the graphics card sees
/// the buffer, so nobody has to wait for anybody.
fn filled(device: &wgpu::Device, usage: wgpu::BufferUsages, content: &[u8]) -> wgpu::Buffer {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("viewport model"),
        size: content.len().next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize) as u64,
        usage,
        mapped_at_creation: true,
    });
    buffer.slice(..).get_mapped_range_mut()[..content.len()].copy_from_slice(content);
    buffer.unmap();
    buffer
}

fn sampler(device: &wgpu::Device, wrap: [Wrap; 2]) -> wgpu::Sampler {
    let [across, down] = wrap.map(|wrap| match wrap {
        Wrap::Repeat => wgpu::AddressMode::Repeat,
        Wrap::Mirror => wgpu::AddressMode::MirrorRepeat,
        Wrap::Clamp => wgpu::AddressMode::ClampToEdge,
    });
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("viewport texture"),
        address_mode_u: across,
        address_mode_v: down,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Linear,
        // Keeps textures sharp on surfaces that are seen at a flat angle.
        anisotropy_clamp: 16,
        ..Default::default()
    })
}
