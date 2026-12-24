//! What can be done with a finished picture without going through the form.

use lp_core::{Job, JobId, JobSpec, ParamValue};

use super::create::{DEFAULT_STEPS, Measured, Source, random_seed, title};
use super::made::{Made, file_of, step};
use super::studio::asset::CUT_OUT;
use super::workflow::{Engine, Task, Use, fit_size, snap_size, upscaled_size, workflow};

const VARIATIONS: usize = 4;
/// Close to the original, but clearly different.
const Z_IMAGE_VARIATION: f64 = 0.86;
const SDXL_VARIATION: f64 = 0.6;
/// Larger pictures are varied at the usual size.
const LARGE: u32 = 1_500_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start(Use),
    Upscale,
    Variations,
    Reuse,
    Compare,
    Favourite,
    OpenFolder,
    Delete,
    /// Shows the picture on the Create page.
    Show,
    RemoveBackground,
    /// Starts the way to a 3D model with this picture.
    Make3d,
    /// Continues with a cut-out or model on the 3D page.
    OpenIn3d,
    /// Starts the way to a material with this picture.
    MakeTexture,
    /// Continues with it on the Materials page.
    OpenInMaterials,
    /// Teaches a LoRA with this picture.
    UseForTraining,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct On {
    pub action: Action,
    pub job: JobId,
}

fn based_on(job: &Job, made: &Made<'_>, workflow: &str) -> Option<JobSpec> {
    let picture = file_of(job)?.to_string_lossy().into_owned();
    let mut spec = JobSpec {
        workflow: workflow.into(),
        title: job.spec.title.clone(),
        params: Default::default(),
        loras: Vec::new(),
        low_memory: false,
        written_prompt: job.spec.written_prompt.clone(),
        preset: job.spec.preset.clone(),
        agent: None,
        training: None,
    };
    set(&mut spec, "prompt", ParamValue::Text(made.full_prompt().into()));
    set(&mut spec, "image", ParamValue::Text(picture));
    Some(spec)
}

fn set(spec: &mut JobSpec, name: &str, value: ParamValue) {
    spec.params.insert(name.into(), value);
}

fn set_size(spec: &mut JobSpec, (width, height): (u32, u32)) {
    set(spec, "width", ParamValue::Int(width.into()));
    set(spec, "height", ParamValue::Int(height.into()));
}

pub fn remove_background(job: &Job) -> Option<JobSpec> {
    let image = ParamValue::Text(file_of(job)?.to_string_lossy().into_owned());
    Some(JobSpec {
        workflow: CUT_OUT.into(),
        title: job.spec.title.clone(),
        params: [("image".to_owned(), image)].into(),
        loras: Vec::new(),
        low_memory: false,
        written_prompt: Made::of(job).map(|made| made.prompt().to_owned()),
        // Keeps what the object is, for the way to a 3D model.
        preset: job.spec.preset.clone(),
        agent: None,
        training: None,
    })
}

/// `None` if the picture is as large as it can get.
pub fn upscale(job: &Job) -> Option<JobSpec> {
    let made = Made::of(job)?;
    let size = upscaled_size(made.size())?;
    let mut spec = based_on(job, &made, workflow(Engine::ZImage, Task::Upscale, 1)?)?;
    set_size(&mut spec, size);
    set(&mut spec, "seed", ParamValue::Int(random_seed()));
    if made.base().engine() == Engine::ZImage {
        spec.loras = job.spec.loras.clone();
    }
    Some(spec)
}

/// The same for a picture that no job made. `words` say what it shows.
pub fn upscale_file(source: &Source, words: &str) -> Option<JobSpec> {
    let Measured::Known(width, height) = source.size else { return None };
    let workflow = workflow(Engine::ZImage, Task::Upscale, 1)?;
    let mut spec = step(workflow, &title(words), Default::default(), None, None);
    set(&mut spec, "prompt", ParamValue::Text(words.trim().into()));
    set(&mut spec, "image", ParamValue::Text(source.path.clone()));
    set_size(&mut spec, upscaled_size((width, height))?);
    set(&mut spec, "seed", ParamValue::Int(random_seed()));
    Some(spec)
}

pub fn variations(job: &Job) -> Vec<JobSpec> {
    let Some(spec) = variation(job) else { return Vec::new() };
    let with_seed = |seed| {
        let mut spec = spec.clone();
        set(&mut spec, "seed", ParamValue::Int(seed));
        spec
    };
    (0..VARIATIONS).map(|_| with_seed(random_seed())).collect()
}

fn variation(job: &Job) -> Option<JobSpec> {
    let made = Made::of(job)?;
    // Its prompt says what to change in another picture, so only the same edit makes sense.
    if made.task == Task::With(Use::Edit) {
        return Some(JobSpec { low_memory: false, ..job.spec.clone() });
    }
    let from = made.base().engine();
    let engine = if from == Engine::Sdxl { Engine::Sdxl } else { Engine::ZImage };
    let mut spec = based_on(job, &made, workflow(engine, Task::With(Use::Change), 1)?)?;
    let size = made.size();
    set_size(
        &mut spec,
        if size.0 * size.1 > LARGE { fit_size(size, 16) } else { snap_size(size, 16) },
    );
    if engine == Engine::Sdxl {
        for name in ["checkpoint", "negative", "steps", "cfg", "sampler", "scheduler"] {
            if let Some(value) = job.spec.params.get(name) {
                set(&mut spec, name, value.clone());
            }
        }
        set(&mut spec, "strength", ParamValue::Float(SDXL_VARIATION));
    } else {
        let steps = made.steps().filter(|_| from == engine && made.task != Task::Upscale);
        let steps = steps.unwrap_or(DEFAULT_STEPS);
        set(&mut spec, "steps", ParamValue::Int(steps.into()));
        set(&mut spec, "strength", ParamValue::Float(Z_IMAGE_VARIATION));
    }
    if from == engine {
        spec.loras = job.spec.loras.clone();
    }
    Some(spec)
}
