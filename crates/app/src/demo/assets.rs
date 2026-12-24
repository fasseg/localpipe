//! The jobs of the 3D and Materials pages, and exports.

use std::path::{Path, PathBuf};

use anyhow::Context;
use image::{DynamicImage, RgbImage, imageops};
use lp_core::api::{Event, Export, Progress};
use lp_core::asset::is_tool_job;
use lp_core::material::{BASE_COLOR, HEIGHT, NORMAL, OCCLUSION, ORM, ROUGHNESS};
use lp_core::rig::{Joints, RIG};
use lp_core::{ExportProfile, Job, JobId, JobStatus};

use super::figure::Thing;
use super::object::{self, Part};
use super::{Demo, kit, now, surface};
use crate::state::made::{What, what};
use crate::state::materials::finish::Finish;
use crate::state::materials::item::{Item, Kind};
use crate::state::materials::kit::{ALL_PIECES, Kit, SAMPLE};
use crate::state::materials::{Detail, texture};
use crate::state::studio::asset::Asset;
use crate::state::studio::prepare::{self, Collision, Pivot, Prepare};
use crate::state::studio::shape::{Quality, Seed, Shape};

/// Ticks per stage.
type Stages = &'static [(&'static str, u32)];

fn stages(job: &Job) -> Stages {
    if let Some(item) = Item::of(job) {
        return match item.kind {
            Kind::Texture => &[("Load model", 6), ("Paint the texture", 18), ("Fit the edges", 6)],
            Kind::Maps => &[("Load model", 6), ("Find the relief", 12), ("Find the gloss", 8)],
            Kind::Material => &[("Put the maps together", 10)],
            Kind::Pieces => &[("Build the pieces", 14), ("Write the files", 8)],
        };
    }
    match what(job) {
        Some(What::CutOut) => &[("Load model", 6), ("Remove background", 6)],
        Some(What::Rigged) => &[("Place the bones", 6), ("Connect the surface", 14)],
        Some(What::Ready) => {
            &[("Simplify", 8), ("Make levels of detail", 8), ("Make collision shapes", 10)]
        }
        _ if Quality::of(job) == Quality::Draft => {
            &[("Load model", 8), ("Find the rough shape", 12), ("Paint", 12), ("Unwrap", 6)]
        }
        _ => &[
            ("Load model", 8),
            ("Find the rough shape", 15),
            ("Work out the details", 25),
            ("Paint", 20),
            ("Unwrap", 10),
        ],
    }
}

/// The same picture always becomes the same object.
fn thing(kind: Option<prepare::Kind>, image: &str, seed: &str) -> Thing {
    let seed: u32 = seed.parse::<i64>().unwrap_or(0) as u32;
    let start = image.bytes().fold(7_u32, |hash, byte| hash.wrapping_mul(31) ^ u32::from(byte));
    // A new texture must not change the shape, so only the seed of the shape counts.
    Thing::new(kind, start ^ seed)
}

impl Demo {
    /// `ticks` have passed since the job began.
    pub(super) fn tick_asset(&mut self, job: &Job, ticks: u32) {
        let stages = stages(job);
        let mut start = 0;
        for (index, (stage, duration)) in stages.iter().enumerate() {
            if ticks == start + 1 {
                let step = Some((index as u32 + 1, stages.len() as u32));
                let nodes = (index as u32, stages.len() as u32);
                self.send(Event::Progress(Progress {
                    job: job.id,
                    stage: (*stage).into(),
                    step,
                    nodes,
                }));
            }
            start += duration;
        }
        if ticks < start {
            return;
        }
        let saved = match Item::of(job) {
            Some(item) => save_item(&self.paths.library(), &item),
            None => self.save_asset(job).map(|file| vec![file]),
        };
        self.finish_saved(job.id, saved);
    }

    /// Runs next to jobs on the graphics card.
    pub(super) fn tick_tool(&mut self) {
        let tool = |job: &&mut Job| is_tool_job(&job.spec.workflow);
        let mut jobs = self.jobs.iter_mut().filter(tool);
        let Some(job) = jobs.find(|job| !job.status.is_finished()) else { return };
        if job.status == JobStatus::Queued {
            (job.status, job.started_at) = (JobStatus::Running, Some(now()));
            let job = job.clone();
            self.tool_ticks = 0;
            self.send(Event::Job(job));
            return;
        }
        let job = job.clone();
        self.tool_ticks += 1;
        self.tick_asset(&job, self.tool_ticks);
    }

    fn save_asset(&self, job: &Job) -> anyhow::Result<PathBuf> {
        let library = self.paths.library();
        let input = Asset::of(job).map_or("", |asset| asset.input());
        let (file, content) = match what(job) {
            Some(What::CutOut) => {
                let image = object::cut_out(&image::open(library.join(input))?.into_rgb8());
                let file = PathBuf::from(format!("images/{}-cutout.png", job.id));
                std::fs::create_dir_all(library.join("images"))?;
                image.save(library.join(&file))?;
                return Ok(file);
            }
            Some(What::Ready) => ("ready", self.prepared(job)),
            Some(What::Rigged) => ("character", self.rigged(job)?),
            _ => ("model", modelled(job)),
        };
        let file = PathBuf::from(format!("models/{}-{file}.glb", job.id));
        std::fs::create_dir_all(library.join("models"))?;
        std::fs::write(library.join(&file), content)?;
        Ok(file)
    }

    /// The job that made what this one starts from.
    fn source(&self, job: &Job) -> Option<&Job> {
        let input = Path::new(Asset::of(job)?.input());
        self.jobs.iter().find(|job| job.outputs.iter().any(|file| file == input))
    }

    fn rigged(&self, job: &Job) -> anyhow::Result<Vec<u8>> {
        let ready = self.source(job).context("its model is gone")?;
        let form = Prepare::from_job(ready);
        let thing = self.source(ready).map_or_else(|| Thing::new(None, 0), shape_of);
        let asset = Asset::of(job).context("it is no character")?;
        let joints = Joints::from_text(asset.text("joints").unwrap_or_default());
        let joints = joints.context("some joints have no place")?;
        let softness = asset.number("softness").unwrap_or(0.5) as f32;
        let height = form.metres().unwrap_or(1.0) as f32;
        let stands = form.pivot == Pivot::Bottom;
        Ok(thing.rigged(height, stands, &levels(&form), &joints, softness))
    }

    fn prepared(&self, job: &Job) -> Vec<u8> {
        let form = Prepare::from_job(job);
        let object = self.source(job).map_or_else(|| Thing::new(None, 0), shape_of);
        let name = form.file_name();
        let shapes = match form.collision {
            Collision::None => 0,
            _ => 1,
        };
        let shapes =
            (0..shapes).map(|index| Part { name: format!("{name}_COL_{index:02}"), segments: 8 });
        let parts: Vec<Part> = levels(&form).into_iter().chain(shapes).collect();
        // The invented objects are always higher than wide, so both axes mean the same.
        let height = form.metres().unwrap_or(1.0) as f32;
        object.glb(height, form.pivot == Pivot::Bottom, false, &parts)
    }

    pub(super) fn export(
        &mut self,
        job: JobId,
        profile: ExportProfile,
        folder: PathBuf,
        movements: Vec<String>,
        replace: bool,
    ) {
        let result = self.write_export(job, profile, &folder, &movements, replace);
        if matches!(result, Export::Done { .. }) {
            (self.settings.export_profile, self.settings.export_folder) = (profile, Some(folder));
            let job = self.jobs.iter().find(|other| other.id == job);
            if job.is_some_and(|job| job.spec.workflow == RIG) {
                self.settings.export_movements = movements;
            }
            self.send(Event::Settings(self.settings.clone()));
        }
        self.send(Event::Exported { job, profile, result });
    }

    pub(super) fn write_export(
        &self,
        job: JobId,
        profile: ExportProfile,
        folder: &Path,
        movements: &[String],
        replace: bool,
    ) -> Export {
        self.try_export(job, profile, folder, movements, replace).unwrap_or_else(|error| {
            Export::Failed(format!("The files could not be written: {error}"))
        })
    }

    fn try_export(
        &self,
        id: JobId,
        profile: ExportProfile,
        folder: &Path,
        movements: &[String],
        replace: bool,
    ) -> anyhow::Result<Export> {
        let job = self.jobs.iter().find(|job| job.id == id);
        let Some(job) = job else {
            return Ok(Export::Failed("It does not exist any more.".into()));
        };
        let item = Item::of(job);
        let name = item.and_then(|item| item.text("name")).map(str::to_owned);
        let name = name.unwrap_or_else(|| Prepare::from_job(job).file_name());
        let target = folder.join(profile.folder(&job.spec.workflow, &name));
        if target.exists() && !replace {
            return Ok(Export::Exists(target));
        }
        std::fs::create_dir_all(&target)?;
        let copy = |model: &PathBuf| -> anyhow::Result<PathBuf> {
            let part = model.file_stem().map(|stem| stem.to_string_lossy()).unwrap_or_default();
            let part = part.split_once('-').map_or("", |(_, part)| part);
            let file = match item.map(|item| item.kind) {
                Some(Kind::Material) => target.join(format!("{name}_{part}.png")),
                _ => target.join(format!("{name}.glb")),
            };
            std::fs::copy(self.paths.library().join(model), &file)?;
            Ok(file)
        };
        // Of building pieces, the example house stays here.
        let wanted = job.outputs.iter().skip(match item.map(|item| item.kind) {
            Some(Kind::Pieces) => 1,
            _ => 0,
        });
        let mut files: Vec<PathBuf> = wanted.map(copy).collect::<anyhow::Result<_>>()?;
        // The invented figure keeps still, but says what it would do.
        if job.spec.workflow == RIG && !movements.is_empty() {
            let file = target.join("README.txt");
            std::fs::write(&file, format!("Movements: {}\n", movements.join(", ")))?;
            files.push(file);
        }
        Ok(Export::Done { folder: target, files })
    }
}

/// The files that a job for materials or building pieces makes, relative to the library.
pub fn save_item(library: &Path, item: &Item<'_>) -> anyhow::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(library.join("images"))?;
    let open = |name: &str| -> anyhow::Result<RgbImage> {
        let file = item.text(name).with_context(|| format!("there is no {name}"))?;
        Ok(image::open(library.join(file))?.into_rgb8())
    };
    let id = item.job.id;
    let save = |image: DynamicImage, name: &str| -> anyhow::Result<PathBuf> {
        let file = PathBuf::from(format!("images/{id}-{name}.png"));
        image.save(library.join(&file))?;
        Ok(file)
    };
    match item.kind {
        Kind::Texture => {
            let seed = item.number("seed").unwrap_or(0.0) as i64 as u32;
            let image = if item.job.spec.workflow == "repair_texture" {
                surface::square(&open("image")?)
            } else {
                surface::texture(texture::Kind::of_job(item.job), seed)
            };
            Ok(vec![save(image.into(), "image")?])
        }
        Kind::Maps => {
            let scale = if item.detail() == Detail::Double { 2 } else { 1 };
            let maps = surface::maps(open("image")?, scale);
            Ok(vec![
                save(maps.base_color.into(), BASE_COLOR)?,
                save(maps.normal.into(), NORMAL)?,
                save(maps.height.into(), HEIGHT)?,
                save(maps.roughness.into(), ROUGHNESS)?,
                save(maps.occlusion.into(), OCCLUSION)?,
            ])
        }
        Kind::Material => {
            let grey = |name| open(name).map(|image| imageops::grayscale(&image));
            let maps = surface::Maps {
                base_color: open(BASE_COLOR)?,
                normal: open(NORMAL)?,
                height: grey(HEIGHT)?,
                roughness: grey(ROUGHNESS)?,
                occlusion: grey(OCCLUSION)?,
            };
            let (normal, orm) = surface::finish(&maps, Finish::from_job(item.job).look());
            Ok(vec![
                save(maps.base_color.into(), BASE_COLOR)?,
                save(normal.into(), NORMAL)?,
                save(orm.into(), ORM)?,
                save(maps.height.into(), HEIGHT)?,
            ])
        }
        Kind::Pieces => {
            let cover = |part: &str| -> anyhow::Result<kit::Cover> {
                Ok(kit::Cover {
                    base_color: open(&format!("{part}_{BASE_COLOR}"))?,
                    orm: open(&format!("{part}_{ORM}"))?,
                    size: item.number(&format!("{part}_size")).unwrap_or(1.0),
                })
            };
            let floors = item.text("floor_base_color").map(|_| cover("floor")).transpose()?;
            let models = kit::models(&Kit::from_job(item.job), &cover("wall")?, floors.as_ref());
            std::fs::create_dir_all(library.join("models"))?;
            let files = [SAMPLE, ALL_PIECES].into_iter().zip(models);
            let write = |(name, content): (&str, Vec<u8>)| {
                let file = PathBuf::from(format!("models/{id}-{name}.glb"));
                std::fs::write(library.join(&file), content)?;
                Ok(file)
            };
            files.map(write).collect()
        }
    }
}

fn levels(form: &Prepare) -> Vec<Part> {
    let name = form.file_name();
    let finest = segments(form.triangle_limit().unwrap_or(10_000));
    let level = |level: u32| Part {
        name: format!("{name}_LOD{level}"),
        segments: (finest as f32 / 2_f32.powf(level as f32 / 2.0)) as u32,
    };
    (0..form.levels).map(level).collect()
}

/// So that the model has about this many triangles.
fn segments(triangles: u32) -> u32 {
    ((triangles / 2) as f32).sqrt().max(8.0) as u32
}

fn shape_of(job: &Job) -> Thing {
    let image = Asset::of(job).map_or("", |asset| asset.input());
    let kind = prepare::Kind::of_preset(job.spec.preset.as_deref());
    thing(kind, image, Shape::from_job(job).seed(Seed::Surface))
}

fn modelled(job: &Job) -> Vec<u8> {
    let shape = Shape::from_job(job);
    let part = Part { name: "model".into(), segments: segments(shape.faces) };
    shape_of(job).glb(1.0, false, shape.quality == Quality::Draft, &[part])
}
