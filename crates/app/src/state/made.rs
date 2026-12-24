//! Typed access to the settings stored in a job.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lp_core::asset::PREPARE;
use lp_core::material::{BASE_COLOR, output};
use lp_core::rig::RIG;
use lp_core::{Job, JobSpec, JobStatus, ParamValue, ProjectPaths};

use super::materials::item::Item;
use super::materials::kit::SAMPLE;
use super::workflow::{Base, Engine, Task, Use, parse};

pub fn text<'a>(job: &'a Job, name: &str) -> Option<&'a str> {
    match job.spec.params.get(name) {
        Some(ParamValue::Text(text)) => Some(text),
        _ => None,
    }
}

pub fn whole(job: &Job, name: &str) -> Option<i64> {
    match job.spec.params.get(name) {
        Some(ParamValue::Int(value)) => Some(*value),
        _ => None,
    }
}

pub fn number(job: &Job, name: &str) -> Option<f64> {
    match job.spec.params.get(name) {
        Some(ParamValue::Float(value)) => Some(*value),
        _ => whole(job, name).map(|value| value as f64),
    }
}

/// A job for one step on the way to a 3D model or a material. It carries what the thing is called,
/// how it was described and what kind it is.
pub fn step(
    workflow: &str,
    title: &str,
    params: BTreeMap<String, ParamValue>,
    written_prompt: Option<String>,
    preset: Option<String>,
) -> JobSpec {
    JobSpec {
        workflow: workflow.into(),
        title: title.into(),
        params,
        loras: Vec::new(),
        low_memory: false,
        written_prompt,
        preset,
        agent: None,
        training: None,
    }
}

/// Where the picture of a 3D model or material is kept. Never outdated, because no job has two
/// results.
pub fn cover_file(job: &Job, paths: &ProjectPaths) -> Option<PathBuf> {
    let name = file_of(job)?.file_stem()?.to_string_lossy();
    Some(paths.cache().join("covers").join(format!("{}-{name}.png", job.id)))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Made<'a> {
    job: &'a Job,
    engine: Engine,
    pub task: Task,
}

impl<'a> Made<'a> {
    /// `None` for jobs that do not make images for the user. Test pictures of a training belong
    /// only to their training.
    pub fn of(job: &'a Job) -> Option<Self> {
        if job.spec.training.is_some() {
            return None;
        }
        let (engine, task) = parse(&job.spec.workflow)?;
        Some(Self { job, engine, task })
    }

    pub fn text(&self, name: &str) -> Option<&'a str> {
        text(self.job, name)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        number(self.job, name)
    }

    fn whole(&self, name: &str) -> Option<i64> {
        whole(self.job, name)
    }

    pub fn base(&self) -> Base {
        match self.engine {
            Engine::ZImage => Base::ZImage,
            Engine::Qwen => Base::Qwen,
            Engine::Flux => Base::Flux,
            Engine::Sdxl => Base::Checkpoint(self.text("checkpoint").unwrap_or_default().into()),
        }
    }

    /// The complete text that the model got.
    pub fn full_prompt(&self) -> &'a str {
        self.text("prompt").unwrap_or(&self.job.spec.title)
    }

    /// What the user typed.
    pub fn prompt(&self) -> &'a str {
        self.job.spec.written_prompt.as_deref().unwrap_or(self.full_prompt())
    }

    pub fn seed(&self) -> i64 {
        self.whole("seed").unwrap_or(0)
    }

    pub fn steps(&self) -> Option<u32> {
        self.whole("steps").and_then(|steps| u32::try_from(steps).ok())
    }

    pub fn size(&self) -> (u32, u32) {
        let side = |name| {
            self.whole(name).and_then(|v| u32::try_from(v).ok()).filter(|v| *v > 0).unwrap_or(1024)
        };
        (side("width"), side("height"))
    }

    /// The pictures it was made from, relative to the library.
    pub fn sources(&self) -> Vec<&'a str> {
        match self.task {
            Task::Text => Vec::new(),
            Task::With(Use::Edit) => {
                ["image_1", "image_2", "image_3"].iter().filter_map(|n| self.text(n)).collect()
            }
            _ => self.text("image").into_iter().collect(),
        }
    }

    /// "1024 × 1024 · seed 42 · 8 steps"
    pub fn summary(&self) -> String {
        let (width, height) = self.size();
        let mut text = format!("{width} × {height} · seed {}", self.seed());
        let steps = match self.engine {
            // The number is fixed there, so it says nothing.
            Engine::Qwen => None,
            _ => self.steps(),
        };
        if self.task == Task::Upscale {
            text.push_str(" · enlarged");
        } else if let Some(steps) = steps {
            text.push_str(&format!(" · {steps} steps"));
        }
        text
    }
}

/// The file that stands for the result of a job, relative to the library. Jobs that follow a pose
/// or a depth map also save that guide, and those for materials save several files.
pub fn file_of(job: &Job) -> Option<&Path> {
    if job.outputs.len() > 1
        && let Some(main) = [BASE_COLOR, SAMPLE].iter().find_map(|name| output(job, name))
    {
        return Some(main);
    }
    let is_guide = |path: &&PathBuf| {
        path.file_stem().is_some_and(|name| name.to_string_lossy().contains("-guide"))
    };
    job.outputs.iter().find(|path| !is_guide(path)).or(job.outputs.first()).map(PathBuf::as_path)
}

/// What a job adds to the library. See [`Item`] for materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Picture,
    /// A picture without its background.
    CutOut,
    /// A 3D model as the engine made it.
    Model,
    /// A 3D model that is ready for games.
    Ready,
    /// The same with a skeleton.
    Rigged,
}

impl What {
    pub fn is_model(self) -> bool {
        matches!(self, Self::Model | Self::Ready | Self::Rigged)
    }
}

/// `None` also for everything that belongs to a training.
pub fn what(job: &Job) -> Option<What> {
    if job.spec.training.is_some() {
        return None;
    }
    match job.spec.workflow.as_str() {
        "cut_out" => Some(What::CutOut),
        "image_to_3d" | "image_to_3d_draft" | "image_to_3d_pixal" | "image_to_3d_pixal_draft" => {
            Some(What::Model)
        }
        PREPARE => Some(What::Ready),
        RIG => Some(What::Rigged),
        other => parse(other).map(|_| What::Picture),
    }
}

pub fn is_model(job: &Job) -> bool {
    what(job).is_some_and(What::is_model)
}

/// A finished job whose result belongs to the library.
pub fn is_kept(job: &Job) -> bool {
    job.status == JobStatus::Succeeded
        && !job.outputs.is_empty()
        && (what(job).is_some() || Item::of(job).is_some())
}

/// A finished image, as opposed to a failed job, a cut-out or a 3D model.
pub fn is_result(job: &Job) -> bool {
    job.status == JobStatus::Succeeded
        && !job.outputs.is_empty()
        && what(job) == Some(What::Picture)
}
