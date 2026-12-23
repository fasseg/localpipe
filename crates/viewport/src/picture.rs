//! Renders pictures without a window, on a graphics device of its own.

use std::sync::mpsc;
use std::sync::{Mutex, OnceLock, PoisonError};

use iced::futures::executor::block_on;
use iced::{Size, wgpu};
use image::RgbaImage;

use crate::gpu::{Output, Renderer, Shot, Target};
use crate::{Camera, Model, View};

/// Up to this size, pictures are rendered at twice the size and reduced, which smooths thin
/// parts such as wires much better than the samples of a single pixel can.
const SMOOTHED_UP_TO: u32 = 2048;

/// The device for pictures. Created when the first picture is asked for and kept, because
/// starting a graphics driver takes longer than a picture.
static DARKROOM: OnceLock<Option<Darkroom>> = OnceLock::new();

struct Darkroom {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    /// Pictures are taken one after the other. The target of the last one is kept for the
    /// next of the same size.
    target: Mutex<Option<Target>>,
}

pub fn picture(model: &Model, camera: Camera, view: View, size: (u32, u32)) -> Option<RgbaImage> {
    DARKROOM.get_or_init(Darkroom::open).as_ref()?.take(model, camera, view, size)
}

/// The device for pictures, for tests that need one.
#[cfg(test)]
pub fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let darkroom = DARKROOM.get_or_init(Darkroom::open).as_ref()?;
    Some((darkroom.device.clone(), darkroom.queue.clone()))
}

impl Darkroom {
    fn open() -> Option<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()?;
        // What every usual graphics card offers, or else what old ones do.
        let (device, queue) = [wgpu::Limits::default(), wgpu::Limits::downlevel_defaults()]
            .into_iter()
            .find_map(|required_limits| {
                let wanted = wgpu::DeviceDescriptor {
                    label: Some("viewport pictures"),
                    required_limits,
                    ..Default::default()
                };
                block_on(adapter.request_device(&wanted)).ok()
            })?;
        let renderer = Renderer::new(&device, &queue, Output::File);
        Some(Self { device, queue, renderer, target: Mutex::new(None) })
    }

    fn take(
        &self,
        model: &Model,
        camera: Camera,
        view: View,
        size: (u32, u32),
    ) -> Option<RgbaImage> {
        let limit = self.device.limits().max_texture_dimension_2d;
        let (width, height) = (size.0.clamp(1, limit), size.1.clamp(1, limit));
        let reduce = if width.max(height) <= SMOOTHED_UP_TO.min(limit / 2) { 2 } else { 1 };
        let mut target = self.target.lock().unwrap_or_else(PoisonError::into_inner);

        // A driver that runs out of memory reports it here instead of ending the program.
        self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pixels = self.render(model, camera, view, (width, height), reduce, &mut target);
        let failed = (0..2).filter_map(|_| block_on(self.device.pop_error_scope())).count() > 0;
        if failed {
            *target = None;
            return None;
        }
        RgbaImage::from_raw(width, height, pixels?)
    }

    fn render(
        &self,
        model: &Model,
        camera: Camera,
        view: View,
        (width, height): (u32, u32),
        reduce: u32,
        target: &mut Option<Target>,
    ) -> Option<Vec<u8>> {
        let (device, queue, renderer) = (&self.device, &self.queue, &self.renderer);
        let data = &*model.0;
        let on_card = data.offscreen.get_or_init(|| renderer.uploader.upload(device, queue, data));

        let scene = (width * reduce, height * reduce);
        let target = match target {
            Some(target) if target.size() == scene => target,
            _ => target.insert(Target::new(renderer, device, scene)),
        };
        let size = Size::new(width as f32, height as f32);
        // Lines are as wide in the reduced picture as in a viewer.
        let shot = Shot { camera, view, size, ratio: reduce as f32 };
        target.set_scene(queue, &shot.scene(data));
        target.set_place(renderer, queue, [0.0, 0.0], reduce);

        let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("viewport picture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Output::FILE,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let row = width as usize * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
        let download = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewport picture"),
            size: (padded * height as usize) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        target.draw(renderer, &mut encoder, on_card, &view);
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        target.composite(renderer, &mut encoder, &output_view, None, true);
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &download,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: None,
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);

        let (done, mapped) = mpsc::channel();
        download.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let _ = done.send(result);
        });
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        mapped.recv().ok()?.ok()?;
        let memory = download.slice(..).get_mapped_range();
        Some(memory.chunks_exact(padded).flat_map(|line| &line[..row]).copied().collect())
    }
}
