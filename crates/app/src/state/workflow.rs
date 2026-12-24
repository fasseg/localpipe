//! Which model can do what, and the workflow template for it.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, bail};
use lp_core::training::{DESCRIBE, TRAIN};
use lp_core::{Family, material};

/// The model that makes the image.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Base {
    ZImage,
    Qwen,
    Flux,
    /// File name of a checkpoint of the SDXL family, relative to `models/checkpoints`.
    Checkpoint(String),
}

/// What a starting picture is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Use {
    Change,
    Repaint,
    Edit,
    Pose,
    Depth,
    Outline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Task {
    /// From words alone.
    Text,
    With(Use),
    Upscale,
}

/// What a workflow template needs to know about the model, without the checkpoint's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    ZImage,
    Qwen,
    Flux,
    Sdxl,
}

pub const MAX_PICTURES: usize = 3;

/// Every template that this app fills.
const TEMPLATES: [(&str, Engine, Task); 17] = [
    ("text_to_image", Engine::ZImage, Task::Text),
    ("text_to_image_qwen", Engine::Qwen, Task::Text),
    ("text_to_image_flux", Engine::Flux, Task::Text),
    ("text_to_image_sdxl", Engine::Sdxl, Task::Text),
    ("image_to_image", Engine::ZImage, Task::With(Use::Change)),
    ("image_to_image_sdxl", Engine::Sdxl, Task::With(Use::Change)),
    ("inpaint", Engine::ZImage, Task::With(Use::Repaint)),
    ("edit_image_1", Engine::Qwen, Task::With(Use::Edit)),
    ("edit_image_2", Engine::Qwen, Task::With(Use::Edit)),
    ("edit_image_3", Engine::Qwen, Task::With(Use::Edit)),
    ("edit_image_flux_1", Engine::Flux, Task::With(Use::Edit)),
    ("edit_image_flux_2", Engine::Flux, Task::With(Use::Edit)),
    ("edit_image_flux_3", Engine::Flux, Task::With(Use::Edit)),
    ("pose_to_image", Engine::ZImage, Task::With(Use::Pose)),
    ("depth_to_image", Engine::ZImage, Task::With(Use::Depth)),
    ("outline_to_image", Engine::ZImage, Task::With(Use::Outline)),
    ("upscale", Engine::ZImage, Task::Upscale),
];

/// Templates that make cut-outs and 3D models. See `studio`.
const ASSET_TEMPLATES: [&str; 5] =
    ["cut_out", "image_to_3d_draft", "image_to_3d", "image_to_3d_pixal_draft", "image_to_3d_pixal"];
/// Templates for textures and the maps of materials. See `materials`.
const MATERIAL_TEMPLATES: [&[&str]; 2] = [&material::TEXTURES, &material::MAPS];

impl Base {
    pub fn engine(&self) -> Engine {
        match self {
            Self::ZImage => Engine::ZImage,
            Self::Qwen => Engine::Qwen,
            Self::Flux => Engine::Flux,
            Self::Checkpoint(_) => Engine::Sdxl,
        }
    }

    pub fn supports(&self, purpose: Use) -> bool {
        workflow(self.engine(), Task::With(purpose), 1).is_some()
    }

    /// Width and height must be multiples of this.
    pub fn grid(&self) -> u32 {
        if *self == Self::Qwen { 32 } else { 16 }
    }
}

/// `None` if the model cannot do it. `pictures` only matters for editing.
pub fn workflow(engine: Engine, task: Task, pictures: usize) -> Option<&'static str> {
    let mut fitting = TEMPLATES.iter().filter(|(_, e, t)| *e == engine && *t == task);
    let index = if task == Task::With(Use::Edit) { pictures.clamp(1, MAX_PICTURES) - 1 } else { 0 };
    fitting.nth(index).map(|(name, ..)| *name)
}

/// `None` for workflows that do not make images.
pub fn parse(workflow: &str) -> Option<(Engine, Task)> {
    TEMPLATES.iter().find(|(name, ..)| *name == workflow).map(|(_, engine, task)| (*engine, *task))
}

/// The lasting name of a template that this app fills.
pub fn template(workflow: &str) -> Option<&'static str> {
    all_templates().find(|name| *name == workflow)
}

fn all_templates() -> impl Iterator<Item = &'static str> {
    let materials = MATERIAL_TEMPLATES.into_iter().flatten().copied();
    TEMPLATES.iter().map(|(name, ..)| *name).chain(ASSET_TEMPLATES).chain(materials)
}

/// The catalogue models that each template needs.
#[derive(Debug, Clone, Default)]
pub struct Templates(BTreeMap<&'static str, Vec<String>>);

impl Templates {
    pub fn load(folder: &Path) -> anyhow::Result<Self> {
        #[derive(serde::Deserialize)]
        struct Template {
            models: Vec<String>,
        }
        let read = |name: &str| -> anyhow::Result<Vec<String>> {
            let path = folder.join(format!("{name}.json"));
            let read = || -> anyhow::Result<Template> {
                Ok(serde_json::from_str(&std::fs::read_to_string(&path)?)?)
            };
            Ok(read().with_context(|| format!("cannot read {}", path.display()))?.models)
        };
        let mut models = BTreeMap::new();
        for name in all_templates() {
            models.insert(name, read(name)?);
        }
        if models["text_to_image"].is_empty() {
            bail!("the workflow text_to_image names no model");
        }
        Ok(Self(models))
    }

    pub fn models(&self, workflow: &str) -> &[String] {
        self.0.get(workflow).map_or(&[], Vec::as_slice)
    }

    /// Whether agents need this model for anything. They cannot train, and spare ones for unusual
    /// graphics cards are not needed.
    pub fn need(&self, model: &str) -> bool {
        let is_for_training = |workflow: &str| [TRAIN, DESCRIBE].contains(&workflow);
        let useful = self.0.iter().filter(|(workflow, _)| !is_for_training(workflow));
        useful.flat_map(|(_, models)| models).any(|id| id == model)
    }

    #[cfg(test)]
    pub fn names() -> impl Iterator<Item = &'static str> {
        TEMPLATES.iter().map(|(name, ..)| *name)
    }
}

/// The family that LoRAs have to fit when nothing more is known about the checkpoint.
pub fn default_family(engine: Engine) -> Family {
    match engine {
        Engine::ZImage => Family::ZImage,
        Engine::Qwen => Family::QwenImage2,
        Engine::Flux => Family::Flux3Klein,
        Engine::Sdxl => Family::Sdxl,
    }
}

const MEGAPIXEL: f64 = 1024.0 * 1024.0;
/// Results larger than this take too long and need too much memory.
const MAX_UPSCALED: f64 = 4.2e6;
const MIN_SIDE: u32 = 256;

fn round_to(value: f64, grid: u32) -> u32 {
    ((value / f64::from(grid)).round() as u32 * grid).max(grid)
}

/// The size with the shape of `picture` and about one megapixel, which is what the image models
/// were trained on. Very long pictures are cut to 3:1.
pub fn fit_size(picture: (u32, u32), grid: u32) -> (u32, u32) {
    let ratio = f64::from(picture.0.max(1)) / f64::from(picture.1.max(1));
    let width = (MEGAPIXEL * ratio.clamp(1.0 / 3.0, 3.0)).sqrt();
    (round_to(width, grid), round_to(MEGAPIXEL / width, grid))
}

/// The nearest size on the model's grid.
pub fn snap_size(size: (u32, u32), grid: u32) -> (u32, u32) {
    let snap = |side: u32| round_to(side.into(), grid).max(MIN_SIDE);
    (snap(size.0), snap(size.1))
}

/// Twice the size, or as much as the limit allows. `None` if there is nothing left to gain.
pub fn upscaled_size(picture: (u32, u32)) -> Option<(u32, u32)> {
    let (width, height) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
    let factor = (MAX_UPSCALED / (width * height)).sqrt().min(2.0);
    let down = |side: f64| (side * factor / 16.0 + 1e-6).floor() as u32 * 16;
    let size = if factor == 2.0 {
        (round_to(width * 2.0, 16), round_to(height * 2.0, 16))
    } else {
        (down(width), down(height))
    };
    (factor >= 1.15).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_follow_the_shape_of_the_picture() {
        assert_eq!(fit_size((1024, 1024), 16), (1024, 1024));
        for picture in [(4000, 3000), (3000, 4000), (1920, 1080), (300, 200), (5000, 100), (1, 1)] {
            for grid in [16, 32] {
                let (width, height) = fit_size(picture, grid);
                assert_eq!((width % grid, height % grid), (0, 0));
                let area = f64::from(width) * f64::from(height) / MEGAPIXEL;
                assert!((0.93..=1.07).contains(&area), "{picture:?}: {width} x {height}");
                let wanted = (f64::from(picture.0) / f64::from(picture.1)).clamp(1.0 / 3.0, 3.0);
                let ratio = f64::from(width) / f64::from(height);
                assert!((ratio / wanted - 1.0).abs() < 0.05, "{picture:?}: {width} x {height}");
            }
        }
    }

    #[test]
    fn upscaling_doubles_until_the_limit() {
        assert_eq!(upscaled_size((1024, 1024)), Some((2048, 2048)));
        assert_eq!(upscaled_size((1360, 768)), Some((2720, 1536)));
        let (width, height) = upscaled_size((1536, 1536)).unwrap();
        assert!(width > 1536 && u64::from(width) * u64::from(height) <= 4_200_000);
        assert_eq!((width % 16, height % 16), (0, 0));
        assert_eq!(upscaled_size((2048, 2048)), None);
    }

    #[test]
    fn every_template_is_found_again() {
        for (name, engine, task) in TEMPLATES {
            assert_eq!(parse(name), Some((engine, task)));
        }
        assert_eq!(workflow(Engine::Qwen, Task::With(Use::Edit), 3), Some("edit_image_3"));
        assert_eq!(workflow(Engine::Flux, Task::With(Use::Edit), 2), Some("edit_image_flux_2"));
        assert_eq!(workflow(Engine::Sdxl, Task::With(Use::Repaint), 1), None);
        assert_eq!(parse("image_to_3d"), None);
    }
}
