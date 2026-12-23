//! Draws models on a graphics device: the one of the window, or the one that renders pictures.
//!
//! A [`Renderer`] holds what a device needs once. A [`Model`] is a model in the memory of
//! the graphics card. A [`Target`] holds the pictures one viewer draws into.

mod studio;
mod target;
mod upload;

use iced::Size;
use iced::wgpu;
use lp_core::material::{Look, Metal};
use lp_core::rig::Pose;

pub use target::Target;
pub use upload::{Model, Uploader};

use crate::camera::Subject;
use crate::math::{Mat4, Vec3, vec3};
use crate::model::{Data, HULL_VERTEX, MESH_VERTEX, SKIN_VERTEX, Stand};
use crate::skeleton::MAX_BONES;
use crate::{Camera, Shading, View};

/// Samples per pixel that smooth the edges.
const SAMPLES: u32 = 4;
/// Viewers draw colours for the eye; the graphics card does the arithmetic with light.
const SCENE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Pixels along one side of the shadow map of the main light.
const SHADOW_PIXELS: u32 = 2048;
/// The side of the square that the shadow map covers, in model radii.
const SHADOW_SIDE: f32 = 2.08;
/// Mip levels of the blurred studio: level 0 is a mirror, the last one is fully rough.
const BLUR_LEVELS: u32 = 7;
/// Towards the main light for a viewer who stands in front of the model (at +Z): up on the
/// left. The studio, and this direction with it, turns with the viewer.
const MAIN_LIGHT: Vec3 = vec3(-0.50, 0.62, 0.60);

/// Bytes of the `Globals` of `globals.wgsl`.
const GLOBALS: u64 = 256;
/// Bytes of a `Mark` of `marks.wgsl`.
pub const MARK: usize = 48;
/// As many marks as a viewer draws at most.
pub const MAX_MARKS: usize = 64;
/// The widest shadow map, in model radii. A pose cannot reach further than this.
const MAX_SHADOW: f32 = 3.0;

/// Where finished pictures go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Into a window with this format, over what is there.
    Window(wgpu::TextureFormat),
    /// Into the pixels of a picture file.
    File,
}

impl Output {
    pub const FILE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    fn format(self) -> wgpu::TextureFormat {
        match self {
            Self::Window(format) => format,
            Self::File => Self::FILE,
        }
    }

    /// The number for `Placing::values` in `composite.wgsl`.
    fn values(self) -> u32 {
        match self {
            Self::Window(format) if format.is_srgb() => 0,
            Self::Window(_) => 1,
            Self::File => 2,
        }
    }
}

/// `skin.wgsl` for shaders that find the table of bones at `binding` of their first group.
/// The window allows only two groups, and the second belongs to the material.
fn skin(binding: u32) -> String {
    format!(
        "const MAX_BONES: u32 = {MAX_BONES}u;\n\
         @group(0) @binding({binding}) var<uniform> bones: Bones;\n{}",
        include_str!("shaders/skin.wgsl")
    )
}

/// Constants that shaders share with this code.
fn shared() -> String {
    let Vec3 { x, y, z } = MAIN_LIGHT;
    format!(
        "const BLUR_LEVELS: f32 = {BLUR_LEVELS}.0;\nconst SHADOW_SIDE: f32 = {SHADOW_SIDE};\n\
         const MAIN_LIGHT: vec3<f32> = vec3({x:?}, {y:?}, {z:?});\n"
    )
}

pub struct Renderer {
    pub uploader: Uploader,
    output: Output,
    /// For the shadow pass: what the viewer knows, without the textures of the light.
    light_layout: wgpu::BindGroupLayout,
    scene_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    shadow: wgpu::RenderPipeline,
    model: wgpu::RenderPipeline,
    /// The same two for a character in a pose.
    posed_shadow: wgpu::RenderPipeline,
    posed_model: wgpu::RenderPipeline,
    marks: wgpu::RenderPipeline,
    ground: wgpu::RenderPipeline,
    hulls: wgpu::RenderPipeline,
    texture: wgpu::RenderPipeline,
    net: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    studio: studio::Studio,
    smooth: wgpu::Sampler,
    shadow_test: wgpu::Sampler,
}

impl Renderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, output: Output) -> Self {
        let uploader = Uploader::new(device, queue);
        let uniform = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let light_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport light"),
            entries: &[uniform(0), uniform(1)],
        });
        let cube = wgpu::TextureViewDimension::Cube;
        let flat = wgpu::TextureViewDimension::D2;
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let comparing = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison);
        let depth = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: flat,
            multisampled: false,
        };
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport scene"),
            entries: &[
                uniform(0),
                fragment(1, texture(cube)),
                fragment(2, texture(cube)),
                fragment(3, texture(flat)),
                fragment(4, filtering),
                fragment(5, depth),
                fragment(6, comparing),
                uniform(7),
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport composite"),
            entries: &[fragment(0, texture(flat)), uniform(1)],
        });

        let module = |label: &str, parts: &[&str]| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(parts.concat().into()),
            })
        };
        let globals = include_str!("shaders/globals.wgsl");
        let light = include_str!("shaders/studio.wgsl");
        let shadow_module =
            module("viewport shadow", &[globals, &skin(1), include_str!("shaders/shadow.wgsl")]);
        let scene_module = module(
            "viewport scene",
            &[
                &shared(),
                light,
                globals,
                &skin(7),
                include_str!("shaders/scene.wgsl"),
                include_str!("shaders/marks.wgsl"),
            ],
        );
        let composite_module =
            module("viewport composite", &[include_str!("shaders/composite.wgsl")]);

        let layout = |label: &str, groups: &[&wgpu::BindGroupLayout]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            })
        };
        let for_shadow = layout("viewport shadow", &[&light_layout]);
        let with_material = layout("viewport material", &[&scene_layout, &uploader.layout]);
        let plain = layout("viewport plain", &[&scene_layout]);
        let for_composite = layout("viewport composite", &[&composite_layout]);

        let mesh = wgpu::VertexBufferLayout {
            array_stride: MESH_VERTEX as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x2
            ],
        };
        let mesh_positions = wgpu::VertexBufferLayout {
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            ..mesh.clone()
        };
        let hull = wgpu::VertexBufferLayout {
            array_stride: HULL_VERTEX as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3],
        };
        let skin = wgpu::VertexBufferLayout {
            array_stride: SKIN_VERTEX as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![4 => Uint8x4, 5 => Float32x4],
        };
        let mark = wgpu::VertexBufferLayout {
            array_stride: MARK as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4
            ],
        };

        let depth = |write: bool, compare: wgpu::CompareFunction, bias: (i32, f32)| {
            Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: write,
                depth_compare: compare,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState { constant: bias.0, slope_scale: bias.1, clamp: 0.0 },
            })
        };
        let solid = Some(wgpu::BlendState::REPLACE);
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let less = wgpu::CompareFunction::Less;
        let in_scene = |label, layout, entries, buffers, blend, depth, cull| {
            pipeline(
                device,
                &Recipe { label, layout, module: &scene_module, entries, buffers, depth, cull },
                Some((SCENE, blend)),
                SAMPLES,
            )
        };

        let shadow = pipeline(
            device,
            &Recipe {
                label: "viewport shadow",
                layout: &for_shadow,
                module: &shadow_module,
                entries: ("vertex", None),
                buffers: std::slice::from_ref(&mesh_positions),
                // Pushed away from the light a little more on slopes, against stripes.
                depth: depth(true, less, (2, 2.0)),
                cull: None,
            },
            None,
            1,
        );
        let posed_positions = [mesh_positions.clone(), skin.clone()];
        let posed_mesh = [mesh.clone(), skin];
        let posed_shadow = pipeline(
            device,
            &Recipe {
                label: "viewport posed shadow",
                layout: &for_shadow,
                module: &shadow_module,
                entries: ("posed_vertex", None),
                buffers: &posed_positions,
                depth: depth(true, less, (2, 2.0)),
                cull: None,
            },
            None,
            1,
        );
        let posed_model = in_scene(
            "viewport posed model",
            &with_material,
            ("posed_vertex", Some("model_fragment")),
            &posed_mesh,
            solid,
            depth(true, less, (0, 0.0)),
            None,
        );
        let mesh = std::slice::from_ref(&mesh);
        let model = in_scene(
            "viewport model",
            &with_material,
            ("model_vertex", Some("model_fragment")),
            mesh,
            solid,
            depth(true, less, (0, 0.0)),
            None,
        );
        let ground = in_scene(
            "viewport ground",
            &plain,
            ("ground_vertex", Some("ground_fragment")),
            &[],
            over,
            depth(false, less, (0, 0.0)),
            None,
        );
        // Collision shapes often lie exactly on the model. Pulled towards the eye, they win.
        let hulls = in_scene(
            "viewport hulls",
            &plain,
            ("hull_vertex", Some("hull_fragment")),
            std::slice::from_ref(&hull),
            over,
            depth(false, wgpu::CompareFunction::LessEqual, (-8, -1.0)),
            Some(wgpu::Face::Back),
        );
        let always = wgpu::CompareFunction::Always;
        let texture = in_scene(
            "viewport texture",
            &with_material,
            ("texture_vertex", Some("texture_fragment")),
            &[],
            solid,
            depth(false, always, (0, 0.0)),
            None,
        );
        let net = in_scene(
            "viewport net",
            &with_material,
            ("net_vertex", Some("net_fragment")),
            mesh,
            over,
            depth(false, always, (0, 0.0)),
            None,
        );
        let marks = in_scene(
            "viewport marks",
            &plain,
            ("mark_vertex", Some("mark_fragment")),
            std::slice::from_ref(&mark),
            over,
            depth(false, always, (0, 0.0)),
            None,
        );
        let composite = pipeline(
            device,
            &Recipe {
                label: "viewport composite",
                layout: &for_composite,
                module: &composite_module,
                entries: ("vertex", Some("fragment")),
                buffers: &[],
                depth: None,
                cull: None,
            },
            Some((output.format(), if output == Output::File { solid } else { over })),
            1,
        );

        let smooth = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewport smooth"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shadow_test = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewport shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        Self {
            studio: studio::bake(device, queue),
            uploader,
            output,
            light_layout,
            scene_layout,
            composite_layout,
            shadow,
            model,
            posed_shadow,
            posed_model,
            marks,
            ground,
            hulls,
            texture,
            net,
            composite,
            smooth,
            shadow_test,
        }
    }
}

fn texture(view_dimension: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension,
        multisampled: false,
    }
}

fn fragment(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty,
        count: None,
    }
}

struct Recipe<'a> {
    label: &'a str,
    layout: &'a wgpu::PipelineLayout,
    module: &'a wgpu::ShaderModule,
    /// The names of the vertex and the fragment function.
    entries: (&'a str, Option<&'a str>),
    buffers: &'a [wgpu::VertexBufferLayout<'a>],
    depth: Option<wgpu::DepthStencilState>,
    cull: Option<wgpu::Face>,
}

fn pipeline(
    device: &wgpu::Device,
    recipe: &Recipe<'_>,
    colour: Option<(wgpu::TextureFormat, Option<wgpu::BlendState>)>,
    samples: u32,
) -> wgpu::RenderPipeline {
    let targets = colour.map(|(format, blend)| {
        Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })
    });
    let fragment = recipe.entries.1.map(|entry| wgpu::FragmentState {
        module: recipe.module,
        entry_point: Some(entry),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        targets: targets.as_slice(),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(recipe.label),
        layout: Some(recipe.layout),
        vertex: wgpu::VertexState {
            module: recipe.module,
            entry_point: Some(recipe.entries.0),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: recipe.buffers,
        },
        primitive: wgpu::PrimitiveState { cull_mode: recipe.cull, ..Default::default() },
        depth_stencil: recipe.depth.clone(),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        fragment,
        multiview: None,
        cache: None,
    })
}

/// One picture of a model: what is shown, from where, and how large.
#[derive(Debug, Clone, Copy)]
pub struct Shot {
    pub camera: Camera,
    pub view: View,
    /// The size of the viewer in logical pixels.
    pub size: Size,
    /// Physical pixels per logical one.
    pub ratio: f32,
}

/// What the graphics card has to know for one picture.
pub struct Scene {
    /// The `Globals` of `globals.wgsl`.
    pub globals: Vec<u8>,
    /// The `Bones` of `skin.wgsl`, for a character in a pose.
    pub bones: Option<Vec<u8>>,
}

/// Whether the view shows a pose that the model can take.
fn posing(skeleton: bool, view: &View) -> bool {
    skeleton && view.pose != Pose::Rest && view.shading != Shading::Uv
}

impl Shot {
    pub fn scene(&self, data: &Data) -> Scene {
        let Stand { subject, ground } = data.stand(self.view.level);
        let Subject { centre, radius } = subject;
        let skeleton = data.skeleton.as_ref().filter(|_| posing(true, &self.view));
        let posed =
            skeleton.map(|skeleton| (skeleton, skeleton.pose(self.view.pose, self.view.time)));
        // The shadow map grows with a pose that reaches out of the ball around the model.
        let wider = posed.as_ref().map_or(1.0, |(skeleton, posed)| {
            let wider = posed.radius(skeleton, centre) / radius;
            if wider.is_finite() { wider.clamp(1.0, MAX_SHADOW) } else { 1.0 }
        });
        let lit = Subject { centre, radius: radius * wider };
        let eye = self.camera.eye(subject, self.size);
        // The studio turns with the viewer, and further by what the view asks for.
        let turn =
            self.camera.yaw + if self.view.light.is_finite() { self.view.light } else { 0.0 };
        let towards_light = towards_light(turn);
        let (scale, offset) = self.camera.flat_transform(self.size);
        let turn = turn.to_radians();
        let shading = match self.view.shading {
            // The flat view draws no model, so its number does not matter.
            Shading::Lit | Shading::Uv => 0,
            Shading::Clay => 1,
            Shading::Colour => 2,
            Shading::Normals => 3,
            Shading::Roughness => 4,
            Shading::Metallic => 5,
        };
        // Without a look, numbers that change nothing.
        let Look { relief, gloss, .. } = self.view.look.unwrap_or_default();
        let metal = match self.view.look.map(|look| look.metal) {
            None => 0,
            Some(Metal::None) => 1,
            Some(Metal::All) => 2,
            Some(Metal::GreyParts) => 3,
        };

        let mut bytes = Vec::with_capacity(GLOBALS as usize);
        let mut numbers = |numbers: &[f32]| {
            numbers.iter().for_each(|number| bytes.extend_from_slice(&number.to_le_bytes()));
        };
        numbers(&eye.matrix.array());
        numbers(&shadow_matrix(lit, towards_light).array());
        numbers(&[eye.position.x, eye.position.y, eye.position.z, 1.0]);
        numbers(&[towards_light.x, towards_light.y, towards_light.z, 0.0]);
        numbers(&[centre.x, centre.y, centre.z, radius]);
        numbers(&[turn.cos(), turn.sin(), ground, self.ratio]);
        numbers(&[scale[0], scale[1], offset[0], offset[1]]);
        numbers(&[relief, gloss, 0.0, 0.0]);
        let pixels = [self.size.width * self.ratio, self.size.height * self.ratio];
        numbers(&[pixels[0].max(1.0), pixels[1].max(1.0), wider, 0.0]);
        for flag in [shading, u32::from(self.view.wireframe), u32::from(self.view.grid), metal] {
            bytes.extend_from_slice(&flag.to_le_bytes());
        }
        Scene { globals: bytes, bones: posed.map(|(_, posed)| posed.table()) }
    }
}

/// The direction towards the main light after the studio was turned by `degrees`.
fn towards_light(degrees: f32) -> Vec3 {
    let (sine, cosine) = degrees.to_radians().sin_cos();
    let rest = MAIN_LIGHT;
    let turned = vec3(rest.x * cosine + rest.z * sine, rest.y, rest.z * cosine - rest.x * sine);
    turned.direction().unwrap_or(Vec3::UP)
}

/// The view of the main light: a square that just holds the ball around the model.
fn shadow_matrix(subject: Subject, towards_light: Vec3) -> Mat4 {
    let right = Vec3::UP.cross(towards_light).direction().unwrap_or(vec3(1.0, 0.0, 0.0));
    let up = towards_light.cross(right);
    let eye = subject.centre + towards_light * (subject.radius * 2.0);
    let lens = Mat4::orthographic(SHADOW_SIDE / 2.0 * subject.radius, 0.0, subject.radius * 4.0);
    lens * Mat4::view(eye, right, up, -towards_light)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shadow_map_holds_the_whole_model() {
        let subject = Subject { centre: vec3(3.0, -1.0, 2.0), radius: 0.4 };
        for degrees in [0.0, 77.0, 180.0, -260.0] {
            let towards_light = towards_light(degrees);
            assert!((towards_light.length() - 1.0).abs() < 1e-5);
            assert!(towards_light.y > 0.5, "the light comes from above");
            let matrix = shadow_matrix(subject, towards_light);
            for direction in [vec3(1.0, 0.0, 0.0), Vec3::UP, vec3(0.0, 0.0, -1.0), towards_light] {
                for sign in [-1.0, 1.0] {
                    let place =
                        matrix.project(subject.centre + direction * (subject.radius * sign));
                    let place = place.unwrap();
                    assert!(place.x.abs() < 1.0 && place.y.abs() < 1.0, "{place:?}");
                    assert!(place.z > 0.0 && place.z < 1.0, "{place:?}");
                }
            }
            // Nearer to the light means a smaller depth.
            let near = matrix.project(subject.centre + towards_light * 0.1).unwrap();
            let far = matrix.project(subject.centre - towards_light * 0.1).unwrap();
            assert!(near.z < far.z);
        }
        let turned = towards_light(90.0);
        let quarter = vec3(MAIN_LIGHT.z, MAIN_LIGHT.y, -MAIN_LIGHT.x).direction().unwrap();
        assert!((turned - quarter).length() < 1e-5);
    }

    #[test]
    fn the_globals_have_the_size_the_shader_expects() {
        let shot = Shot {
            camera: Camera::default(),
            view: View::default(),
            size: Size::new(640.0, 480.0),
            ratio: 1.0,
        };
        let data = crate::load::parse(&crate::tests::triangle_glb()).unwrap();
        let scene = shot.scene(&data);
        assert_eq!(scene.globals.len() as u64, GLOBALS);
        assert!(scene.bones.is_none());
    }
}
