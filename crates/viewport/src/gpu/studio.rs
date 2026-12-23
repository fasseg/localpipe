//! Bakes the light of the studio into the textures that the lighting reads. Done once for
//! a device; it takes the graphics card a few milliseconds.

use iced::wgpu;

use super::{BLUR_LEVELS, shared};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Pixels along one side of the sharpest reflection.
const MIRROR_SIDE: u32 = 256;
/// The light on matt surfaces changes slowly, so a few pixels are enough.
const MATT_SIDE: u32 = 32;
const TABLE_SIDE: u32 = 64;

pub struct Studio {
    /// A cube whose mip levels show the studio for surfaces from mirror to fully rough.
    pub blurred: wgpu::TextureView,
    /// A cube with the light that reaches a matt surface facing each direction.
    pub matt: wgpu::TextureView,
    /// The brightness of reflections by viewing angle and roughness.
    pub table: wgpu::TextureView,
}

pub fn bake(device: &wgpu::Device, queue: &wgpu::Queue) -> Studio {
    let source =
        [&shared(), include_str!("shaders/studio.wgsl"), include_str!("shaders/bake.wgsl")];
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("viewport studio"),
        source: wgpu::ShaderSource::Wgsl(source.concat().into()),
    });
    let pipeline = |entry: &str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("viewport studio"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("whole"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(FORMAT.into())],
            }),
            multiview: None,
            cache: None,
        })
    };
    let texture = |side: u32, layers: u32, levels: u32| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("viewport studio"),
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: layers },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    };
    let blurred = texture(MIRROR_SIDE, 6, BLUR_LEVELS);
    let matt = texture(MATT_SIDE, 6, 1);
    let table = texture(TABLE_SIDE, 1, 1);

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    // The shader reads from the number of the instance which side and level it bakes.
    let mut fill =
        |pipeline: &wgpu::RenderPipeline, texture: &wgpu::Texture, side: u32, level: u32| {
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_mip_level: level,
                mip_level_count: Some(1),
                base_array_layer: side,
                array_layer_count: Some(1),
                ..Default::default()
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport studio"),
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
            let job = side + 6 * level;
            pass.set_pipeline(pipeline);
            pass.draw(0..3, job..job + 1);
        };
    let (for_blurred, for_matt, for_table) =
        (pipeline("blurred"), pipeline("matt"), pipeline("table"));
    for side in 0..6 {
        (0..BLUR_LEVELS).for_each(|level| fill(&for_blurred, &blurred, side, level));
        fill(&for_matt, &matt, side, 0);
    }
    fill(&for_table, &table, 0, 0);
    queue.submit([encoder.finish()]);

    let cube = wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    };
    Studio {
        blurred: blurred.create_view(&cube),
        matt: matt.create_view(&cube),
        table: table.create_view(&wgpu::TextureViewDescriptor::default()),
    }
}
