//! Shows 3D models: loads a GLB, draws it with physically based lighting inside iced, and renders
//! pictures of it without a window.

mod accessor;
mod camera;
mod geometry;
mod gpu;
mod guess;
mod joints;
mod label;
mod load;
mod material;
mod math;
mod model;
mod movement;
mod names;
mod picture;
mod skeleton;
mod skin;
#[cfg(test)]
mod tests;
mod texture;
mod tree;
mod widget;

use std::path::Path;
use std::sync::Arc;

use iced::{Element, Fill};
use image::RgbaImage;
use lp_core::material::Look;
use lp_core::movement::Act;
use lp_core::rig::{Joint, Joints};

pub use camera::{Camera, Ray, Side};
pub use guess::Guess;
pub use joints::JointEvent;
pub use material::{Body, MaterialFiles, SurfaceFiles};
use model::Data;

/// A loaded model. Cheap to clone. Meshes follow the names described in `lp_core::asset`; a file
/// without such names has one level and no collision shapes.
#[derive(Debug, Clone)]
pub struct Model(Arc<Data>);

/// One level of detail.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub triangles: usize,
    pub vertices: usize,
    /// Width, height and depth in metres.
    pub size: [f32; 3],
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("the file could not be read: {0}")]
    Read(#[from] std::io::Error),
    #[error("the file cannot be used: {0}")]
    Invalid(String),
}

impl Model {
    /// Slow. Call it on a thread that may block.
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        load::file(path).map(|data| Self(Arc::new(data)))
    }

    /// A surface to look at, on every [`Body`]. `size` is how many metres its pictures cover
    /// before they repeat. Slow. Call it on a thread that may block.
    pub fn material(files: &MaterialFiles, size: f32) -> Result<Self, LoadError> {
        material::load(files, size).map(|data| Self(Arc::new(data)))
    }

    /// From most to least detailed, or the bodies of a material. Never empty.
    pub fn levels(&self) -> &[Level] {
        &self.0.levels
    }

    pub fn collision_shapes(&self) -> usize {
        self.0.hulls.shapes
    }

    /// Whether it has a skeleton, so that it can take poses and move.
    pub fn has_skeleton(&self) -> bool {
        self.0.skeleton.is_some()
    }

    /// Where the joints of a character are, from its shape. `None` if the model has no volume.
    /// Takes some milliseconds. Call it on a thread that may block.
    pub fn guess_joints(&self) -> Option<Guess> {
        guess::joints(&self.0)
    }

    /// Width and height of the largest texture.
    pub fn texture_size(&self) -> Option<(u32, u32)> {
        let sizes = self.0.textures.iter().map(|texture| texture.pixels.dimensions());
        sizes.max_by_key(|(width, height)| u64::from(*width) * u64::from(*height))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Shading {
    /// Lit, with all material maps.
    #[default]
    Lit,
    /// Lit, but plain grey, to judge the shape.
    Clay,
    /// The base colour without light.
    Colour,
    Normals,
    Roughness,
    Metallic,
    /// The texture as a flat picture with the outlines of the triangles on it.
    Uv,
}

/// What to show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub shading: Shading,
    pub wireframe: bool,
    /// Index into [`Model::levels`]. Too large ones show the last level.
    pub level: usize,
    /// Draw the collision shapes over the model.
    pub collision: bool,
    pub grid: bool,
    /// Direction of the main light around the upright axis, in degrees. At 0 it shines from
    /// the upper left of the viewer, wherever the camera is: the lights stand still and the
    /// model turns in front of them, as on a turntable.
    pub light: f32,
    /// Changes the material on the way to the screen, by the formulas of [`Look`], and replaces
    /// the metal that its files hold. `None` shows it as it is stored, which is right for models
    /// and for materials that are finished already.
    pub look: Option<Look>,
    /// Only for models with a skeleton.
    pub act: Act,
    /// Seconds since a movement began.
    pub time: f32,
}

impl Default for View {
    fn default() -> Self {
        let shading = Shading::default();
        Self {
            shading,
            wireframe: false,
            level: 0,
            collision: false,
            grid: true,
            light: 0.0,
            look: None,
            act: Act::default(),
            time: 0.0,
        }
    }
}

/// Fills the available space. Dragging turns, dragging with Shift or the middle or right button
/// moves, the wheel zooms, a double click fits the model. In [`Shading::Uv`] every drag moves the
/// texture.
///
/// The model is sent to the graphics card when it is first shown, without holding up the window,
/// and leaves it with the first frame that does not show it any more. Without a graphics card
/// behind the window the viewer stays empty.
pub fn viewport<'a, Message: 'a>(
    model: &Model,
    camera: Camera,
    view: View,
    on_camera: impl Fn(Camera) -> Message + 'a,
) -> Element<'a, Message> {
    let on_camera = Box::new(on_camera);
    let viewer = widget::Viewer { model: model.clone(), camera, view, on_camera, handles: None };
    iced::widget::shader(viewer).width(Fill).height(Fill).into()
}

/// Like [`viewport`], with the joints of a character drawn on top of the model, even where it hides
/// them. Dragging a joint moves it; everything else works as without joints. A joint that is
/// dragged over the model moves to the middle of what lies under the cursor, so that it ends up
/// inside the limb and not on its surface. Next to the model, and everywhere while Control is
/// held, it moves sideways and up and down as the viewer sees it, and keeps its distance.
///
/// A click on a joint chooses it and one next to all joints chooses none. With Shift, the left
/// button moves the camera even on a joint. The joints belong to the model as it was made: show
/// them on a character in rest. [`Shading::Uv`] shows none.
pub fn viewport_with_joints<'a, Message: 'a>(
    model: &Model,
    camera: Camera,
    view: View,
    joints: &Joints,
    chosen: Option<Joint>,
    on_camera: impl Fn(Camera) -> Message + 'a,
    on_joint: impl Fn(JointEvent) -> Message + 'a,
) -> Element<'a, Message> {
    let handles = widget::Handles { joints: *joints, chosen, on_joint: Box::new(on_joint) };
    let on_camera = Box::new(on_camera);
    let handles = Some(handles);
    let viewer = widget::Viewer { model: model.clone(), camera, view, on_camera, handles };
    let viewer = iced::widget::shader(viewer).width(Fill).height(Fill).into();
    let (model, joints) = (model.clone(), *joints);
    Element::new(label::Labelled { viewer, model, camera, view, joints, chosen })
}

/// Renders a picture with a transparent background, without a window. Slow. `None` if there is no
/// usable graphics driver. May be called from any thread; pictures are rendered one at a time.
pub fn picture(model: &Model, camera: Camera, view: View, size: (u32, u32)) -> Option<RgbaImage> {
    picture::picture(model, camera, view, size)
}
