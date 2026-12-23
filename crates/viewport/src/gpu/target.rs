//! The pictures one viewer draws into, with its own depth and its own smoothing of edges.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use iced::wgpu;

use super::{
    DEPTH, GLOBALS, MARK, MAX_MARKS, Model, Renderer, SAMPLES, SCENE, SHADOW_PIXELS, Scene, posing,
};
use crate::skeleton::TABLE;
use crate::{Shading, View};

pub struct Target {
    /// Pixels of the picture of the scene.
    size: (u32, u32),
    /// Several samples per pixel.
    colour: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// The finished picture, one value per pixel.
    resolved: wgpu::TextureView,
    shadow: wgpu::TextureView,
    globals: wgpu::Buffer,
    placing: wgpu::Buffer,
    for_shadow: wgpu::BindGroup,
    for_scene: wgpu::BindGroup,
    for_composite: wgpu::BindGroup,
    /// The table of bones of a pose.
    bones: wgpu::Buffer,
    /// The marks that are drawn over the model, from the first one on, and how many of them
    /// the next picture shows.
    marks: OnceLock<wgpu::Buffer>,
    marked: AtomicU32,
}

impl Target {
    /// `size` is in pixels and at least 1 by 1.
    pub fn new(renderer: &Renderer, device: &wgpu::Device, size: (u32, u32)) -> Self {
        let texture = |format: wgpu::TextureFormat, (width, height): (u32, u32), samples: u32| {
            let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
            if samples == 1 {
                usage |= wgpu::TextureUsages::TEXTURE_BINDING;
            }
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("viewport target"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            });
            texture.create_view(&wgpu::TextureViewDescriptor::default())
        };
        let colour = texture(SCENE, size, SAMPLES);
        let depth = texture(DEPTH, size, SAMPLES);
        let resolved = texture(SCENE, size, 1);
        let shadow = texture(DEPTH, (SHADOW_PIXELS, SHADOW_PIXELS), 1);

        let uniform = |size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewport target"),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = uniform(GLOBALS);
        let bones = uniform(TABLE as u64);
        let placing = uniform(16);
        let view = wgpu::BindingResource::TextureView;
        let entry = |binding: u32, resource| wgpu::BindGroupEntry { binding, resource };
        let for_shadow = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewport shadow"),
            layout: &renderer.light_layout,
            entries: &[entry(0, globals.as_entire_binding()), entry(1, bones.as_entire_binding())],
        });
        let for_scene = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewport scene"),
            layout: &renderer.scene_layout,
            entries: &[
                entry(0, globals.as_entire_binding()),
                entry(1, view(&renderer.studio.blurred)),
                entry(2, view(&renderer.studio.matt)),
                entry(3, view(&renderer.studio.table)),
                entry(4, wgpu::BindingResource::Sampler(&renderer.smooth)),
                entry(5, view(&shadow)),
                entry(6, wgpu::BindingResource::Sampler(&renderer.shadow_test)),
                entry(7, bones.as_entire_binding()),
            ],
        });
        let for_composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewport composite"),
            layout: &renderer.composite_layout,
            entries: &[entry(0, view(&resolved)), entry(1, placing.as_entire_binding())],
        });
        Self {
            size,
            colour,
            depth,
            resolved,
            shadow,
            globals,
            placing,
            for_shadow,
            for_scene,
            for_composite,
            bones,
            marks: OnceLock::new(),
            marked: AtomicU32::new(0),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Sets what the next [`Target::draw`] shows; the scene comes from [`super::Shot`].
    pub fn set_scene(&self, queue: &wgpu::Queue, scene: &Scene) {
        queue.write_buffer(&self.globals, 0, &scene.globals);
        if let Some(table) = &scene.bones {
            queue.write_buffer(&self.bones, 0, table);
        }
    }

    /// Sets the marks that the next [`Target::draw`] puts over the model: [`MARK`] bytes for
    /// each `Mark` of `marks.wgsl`, the lowest first.
    pub fn set_marks(&self, device: &wgpu::Device, queue: &wgpu::Queue, marks: &[u8]) {
        let count = (marks.len() / MARK).min(MAX_MARKS);
        self.marked.store(count as u32, Ordering::Relaxed);
        if count == 0 {
            return;
        }
        let buffer = self.marks.get_or_init(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("viewport marks"),
                size: (MARK * MAX_MARKS) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        queue.write_buffer(buffer, 0, &marks[..count * MARK]);
    }

    /// Sets where the next [`Target::composite`] puts the picture: `corner` is its top left
    /// corner in the pixels of the output, and `reduce` says how many pixels of the picture
    /// make one of the output, in each direction.
    pub fn set_place(
        &self,
        renderer: &Renderer,
        queue: &wgpu::Queue,
        corner: [f32; 2],
        reduce: u32,
    ) {
        let mut bytes = Vec::with_capacity(16);
        corner.iter().for_each(|number| bytes.extend_from_slice(&number.to_le_bytes()));
        bytes.extend_from_slice(&reduce.to_le_bytes());
        bytes.extend_from_slice(&renderer.output.values().to_le_bytes());
        queue.write_buffer(&self.placing, 0, &bytes);
    }

    /// Draws the scene into the picture of this target.
    pub fn draw(
        &self,
        renderer: &Renderer,
        encoder: &mut wgpu::CommandEncoder,
        model: &Model,
        view: &View,
    ) {
        let Some(level) = model.levels.get(view.level).or(model.levels.last()) else { return };
        let flat = view.shading == Shading::Uv;
        let shadows = matches!(view.shading, Shading::Lit | Shading::Clay);
        // The bones of a character in a pose, for both passes.
        let posed = level.skin.as_ref().filter(|_| posing(true, view));
        if shadows {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(depth_attachment(&self.shadow)),
                ..Default::default()
            });
            pass.set_pipeline(&renderer.shadow);
            pass.set_bind_group(0, &self.for_shadow, &[]);
            pass.set_vertex_buffer(0, level.vertices.slice(..));
            if let Some(skin) = posed {
                pass.set_pipeline(&renderer.posed_shadow);
                pass.set_vertex_buffer(1, skin.slice(..));
            }
            for part in &level.parts {
                pass.draw(part.first..part.first + part.count, 0..1);
            }
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewport scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.colour,
                depth_slice: None,
                resolve_target: Some(&self.resolved),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    // Only the averaged picture is needed afterwards.
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(depth_attachment(&self.depth)),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.for_scene, &[]);
        pass.set_vertex_buffer(0, level.vertices.slice(..));
        if flat {
            // The colour texture of the first material, and on it the triangles of all.
            let Some(material) =
                level.parts.first().and_then(|part| model.materials.get(part.material))
            else {
                return;
            };
            pass.set_bind_group(1, material, &[]);
            pass.set_pipeline(&renderer.texture);
            pass.draw(0..6, 0..1);
            pass.set_pipeline(&renderer.net);
            for part in &level.parts {
                pass.draw(part.first..part.first + part.count, 0..1);
            }
            return;
        }
        pass.set_pipeline(&renderer.model);
        if let Some(skin) = posed {
            pass.set_pipeline(&renderer.posed_model);
            pass.set_vertex_buffer(1, skin.slice(..));
        }
        for part in &level.parts {
            if let Some(material) = model.materials.get(part.material) {
                pass.set_bind_group(1, material, &[]);
                pass.draw(part.first..part.first + part.count, 0..1);
            }
        }
        pass.set_pipeline(&renderer.ground);
        pass.draw(0..6, 0..1);
        if let Some(hulls) = model.hulls.as_ref().filter(|_| view.collision) {
            pass.set_pipeline(&renderer.hulls);
            pass.set_vertex_buffer(0, hulls.vertices.slice(..));
            pass.draw(0..hulls.corners, 0..1);
        }
        let marked = self.marked.load(Ordering::Relaxed);
        if let Some(marks) = self.marks.get().filter(|_| marked > 0) {
            pass.set_pipeline(&renderer.marks);
            pass.set_vertex_buffer(0, marks.slice(..));
            pass.draw(0..6, 0..marked);
        }
    }

    /// Puts the picture of this target into `output`. `clip` is the part of the output that
    /// may change, as left, top, width and height; `clear` empties the output first.
    pub fn composite(
        &self,
        renderer: &Renderer,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        clip: Option<[u32; 4]>,
        clear: bool,
    ) {
        let load =
            if clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewport composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        if let Some([left, top, width, height]) = clip {
            pass.set_scissor_rect(left, top, width, height);
        }
        pass.set_pipeline(&renderer.composite);
        pass.set_bind_group(0, &self.for_composite, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn depth_attachment(view: &wgpu::TextureView) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: None,
    }
}
