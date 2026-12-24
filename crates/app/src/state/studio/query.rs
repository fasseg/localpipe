//! What can be read from the 3D page and the jobs together.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lp_core::asset::PREPARE;
use lp_core::rig::RIG;
use lp_core::{Job, JobId, JobSpec, JobStatus, ParamValue};

use super::asset::{Asset, CUT_OUT, made_from, newest};
use super::models::Slot;
use super::prepare::Kind;
use super::{BATCH, From, Input, Look, Step, Studio, Unsuitable};
use crate::state::export::ExportState;
use crate::state::made::{Made, What, file_of, step, what};
use crate::state::materials::item::Item;
use crate::state::{Page, State, create, training};

/// Why the main button of a step cannot be pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    Form(create::Blocked),
    NoPicture,
    Looking,
    PictureMissing,
    TooSmall,
    NoCutOut,
    CutOutMissing,
    /// The cut-out is empty.
    NothingLeft,
    /// Models of this workflow have to be downloaded.
    Models(&'static str),
    Working,
    Seed,
    NoModel,
    Tools,
    Size,
    Grid,
    Triangles,
    NoReady,
    /// The prepared model cannot be opened.
    ReadyDamaged,
    /// The joints are being looked for.
    Joints,
    /// The prepared model has no volume.
    Flat,
    NoFolder,
    Exporting,
}

/// What the main button of a step with settings does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelNext {
    Make,
    /// There is a version with exactly these settings.
    Show(JobId),
    /// The version on the page has these settings.
    Continue,
}

fn is_active(job: &&Job) -> bool {
    !job.status.is_finished()
}

impl Studio {
    /// Only characters need a skeleton.
    pub fn after_prepare(&self) -> Step {
        if self.kind == Kind::Character { Step::Skeleton } else { Step::Export }
    }

    /// The version that is exported.
    pub fn exported(&self) -> Option<JobId> {
        self.rigged.filter(|_| self.with_skeleton).or(self.ready).or(self.rigged)
    }
}

impl State {
    fn is_same_batch(&self, first: &Job, job: &Job) -> bool {
        let text = |job: &Job| job.spec.params.get("prompt").cloned();
        what(job) == Some(What::Picture)
            && job.spec.preset == first.spec.preset
            && text(job) == text(first)
            && !matches!(job.status, JobStatus::Cancelled)
    }

    /// Pictures of the same description, in the order in which they were asked for, so that they
    /// keep their place while they are made.
    pub fn studio_batch(&self) -> Vec<&Job> {
        let Some(first) = self.studio.batch.and_then(|id| self.jobs.get(id)) else {
            return Vec::new();
        };
        let mut batch: Vec<&Job> =
            self.jobs.iter().filter(|job| self.is_same_batch(first, job)).collect();
        batch.sort_unstable_by_key(|job| job.id);
        let hidden = batch.len().saturating_sub(BATCH);
        batch.split_off(hidden)
    }

    /// File of a finished model, relative to the library.
    pub fn model_file(&self, id: Option<JobId>) -> Option<String> {
        let file = self.jobs.get(id?).and_then(file_of)?;
        Some(file.to_string_lossy().into_owned())
    }

    /// The newest job of a step for what is on the page.
    pub fn studio_job(&self, step: Step) -> Option<&Job> {
        let studio = &self.studio;
        let path = |input: &Option<Input>| input.as_ref().map(|input| input.path.clone());
        match step {
            Step::Picture => self.studio_batch().into_iter().find(is_active),
            Step::CutOut => newest(&self.jobs, What::CutOut, &path(&studio.picture)?),
            Step::Model => newest(&self.jobs, What::Model, &path(&studio.cut_out)?),
            Step::Prepare => newest(&self.jobs, What::Ready, &self.model_file(studio.model)?),
            Step::Skeleton => newest(&self.jobs, What::Rigged, &self.model_file(studio.ready)?),
            Step::Export => None,
        }
    }

    pub fn studio_working(&self, step: Step) -> Option<&Job> {
        self.studio_job(step).filter(is_active)
    }

    /// The job whose progress is shown: that of the open step, otherwise any other one.
    pub fn studio_progress(&self) -> Option<&Job> {
        let others = Step::ALL.into_iter().rev();
        std::iter::once(self.studio.step).chain(others).find_map(|step| self.studio_working(step))
    }

    /// The last attempt in the open step went wrong, and the user has not looked away yet.
    pub fn studio_failure(&self) -> Option<&Job> {
        let step = self.studio.step;
        let failed = |job: &&Job| matches!(job.status, JobStatus::Failed | JobStatus::Interrupted);
        // Pictures show their problems in their own tiles.
        let job = self.studio_job(step).filter(|_| step != Step::Picture).filter(failed)?;
        let is_news = self.studio.follow && self.studio.dismissed != Some(job.id);
        is_news.then_some(job)
    }

    /// Whether there is anything to do in a step.
    pub fn studio_reached(&self, step: Step) -> bool {
        let studio = &self.studio;
        match step {
            Step::Picture => true,
            Step::CutOut => studio.picture.is_some() || studio.cut_out.is_some(),
            Step::Model => studio.cut_out.is_some() || studio.model.is_some(),
            Step::Prepare => studio.model.is_some() || studio.ready.is_some(),
            Step::Skeleton | Step::Export => studio.ready.is_some() || studio.rigged.is_some(),
        }
    }

    pub fn studio_blocked(&self) -> Option<Blocked> {
        let studio = &self.studio;
        if self.studio_working(studio.step).is_some() || studio.starting == Some(studio.step) {
            // More pictures of the same description may wait behind the others.
            if studio.step != Step::Picture || studio.starting.is_some() {
                return Some(Blocked::Working);
            }
        }
        match studio.step {
            Step::Picture if studio.from == From::Words => {
                self.specs_of(&studio.words).err().map(Blocked::Form)
            }
            Step::Picture => self.picture_blocked(),
            Step::CutOut => self.cut_out_blocked(),
            Step::Model => self.model_blocked(),
            Step::Prepare => self.prepare_blocked(),
            Step::Skeleton => self.skeleton_blocked(),
            Step::Export => self.export_blocked(),
        }
    }

    fn picture_blocked(&self) -> Option<Blocked> {
        let Some(picture) = &self.studio.picture else { return Some(Blocked::NoPicture) };
        match picture.look {
            _ if self.studio.importing => Some(Blocked::Looking),
            Look::Pending => Some(Blocked::Looking),
            Look::Missing => Some(Blocked::PictureMissing),
            Look::Known(seen) if seen.problem() == Some(Unsuitable::Tiny) => {
                Some(Blocked::TooSmall)
            }
            Look::Known(_) => None,
        }
    }

    fn cut_out_blocked(&self) -> Option<Blocked> {
        let Some(cut_out) = &self.studio.cut_out else {
            return self.picture_blocked().or_else(|| self.models_missing(CUT_OUT));
        };
        match cut_out.look {
            Look::Pending => Some(Blocked::Looking),
            Look::Missing => Some(Blocked::CutOutMissing),
            Look::Known(seen) => seen.empty.then_some(Blocked::NothingLeft),
        }
    }

    fn model_blocked(&self) -> Option<Blocked> {
        if self.studio_model_next() != ModelNext::Make {
            return None;
        }
        self.model_source_blocked()
            .or_else(|| self.models_missing(self.studio.shape.workflow()))
            .or_else(|| self.shape_params().is_none().then_some(Blocked::Seed))
    }

    /// Why no other version of the model can be made.
    pub fn model_source_blocked(&self) -> Option<Blocked> {
        match &self.studio.cut_out {
            None => Some(Blocked::NoCutOut),
            Some(Input { look: Look::Missing, .. }) => Some(Blocked::CutOutMissing),
            Some(Input { look: Look::Pending, .. }) => Some(Blocked::Looking),
            Some(_) => None,
        }
    }

    fn prepare_blocked(&self) -> Option<Blocked> {
        if self.studio_prepare_next() != ModelNext::Make {
            return None;
        }
        if self.studio.model.is_none() {
            return Some(Blocked::NoModel);
        }
        if !self.tools {
            return Some(Blocked::Tools);
        }
        let form = &self.studio.prepare;
        let size = form.metres().is_none().then_some(Blocked::Size);
        let size = size.or_else(|| form.grid().is_none().then_some(Blocked::Grid));
        size.or_else(|| form.triangle_limit().is_none().then_some(Blocked::Triangles))
    }

    fn skeleton_blocked(&self) -> Option<Blocked> {
        if self.studio_skeleton_next() != ModelNext::Make {
            return None;
        }
        match self.studio.ready {
            None => Some(Blocked::NoReady),
            Some(_) if !self.tools => Some(Blocked::Tools),
            Some(_) if self.skeleton_params().is_some() => None,
            Some(id) if self.is_damaged(id) => Some(Blocked::ReadyDamaged),
            Some(_) if self.is_flat() => Some(Blocked::Flat),
            Some(_) => Some(Blocked::Joints),
        }
    }

    fn export_blocked(&self) -> Option<Blocked> {
        let working = self.export_state() == Some(&ExportState::Working);
        match () {
            () if self.studio.exported().is_none() => Some(Blocked::NoReady),
            () if !self.tools => Some(Blocked::Tools),
            () if working => Some(Blocked::Exporting),
            () => self.export_folder().is_none().then_some(Blocked::NoFolder),
        }
    }

    pub(super) fn models_missing(&self, workflow: &'static str) -> Option<Blocked> {
        let missing = self.missing(self.templates.models(workflow)).next().is_some();
        missing.then_some(Blocked::Models(workflow))
    }

    /// Catalogue models that the main button of the open page needs.
    pub fn needed_here(&self) -> Vec<String> {
        if let Some(workflow) = self.training_workflow() {
            return self.models_of_training(workflow);
        }
        let form = match (self.page, self.studio.step) {
            (Page::Materials, _) => {
                let workflow = self.material_workflow();
                return workflow.map_or(&[][..], |name| self.templates.models(name)).to_vec();
            }
            (Page::Studio, Step::CutOut) => {
                return self.templates.models(CUT_OUT).to_vec();
            }
            (Page::Studio, Step::Picture) => &self.studio.words,
            (Page::Studio, _) => {
                return self.templates.models(self.studio.shape.workflow()).to_vec();
            }
            _ => &self.create,
        };
        self.needed_models(&form.base(), form.workflow())
    }

    pub(super) fn shape_params(&self) -> Option<BTreeMap<String, ParamValue>> {
        self.studio.shape.params(&self.studio.cut_out.as_ref()?.path)
    }

    pub(super) fn prepare_params(&self) -> Option<BTreeMap<String, ParamValue>> {
        self.studio.prepare.params(&self.model_file(self.studio.model)?)
    }

    /// The character is called like the model that it is made from.
    pub(super) fn skeleton_params(&self) -> Option<BTreeMap<String, ParamValue>> {
        let ready = Asset::of(self.jobs.get(self.studio.ready?)?)?;
        let file = self.model_file(self.studio.ready)?;
        self.studio.skeleton.params(&file, ready.text("name").unwrap_or("model"))
    }

    pub fn studio_model_next(&self) -> ModelNext {
        let studio = &self.studio;
        let Some(cut_out) = &studio.cut_out else {
            return if studio.model.is_some() { ModelNext::Continue } else { ModelNext::Make };
        };
        let params = self.shape_params();
        let workflow = studio.shape.workflow();
        self.next(studio.model, What::Model, &cut_out.path, workflow, params)
    }

    pub fn studio_prepare_next(&self) -> ModelNext {
        let studio = &self.studio;
        let Some(file) = self.model_file(studio.model) else {
            return if studio.ready.is_some() { ModelNext::Continue } else { ModelNext::Make };
        };
        self.next(studio.ready, What::Ready, &file, PREPARE, self.prepare_params())
    }

    pub fn studio_skeleton_next(&self) -> ModelNext {
        let studio = &self.studio;
        let next = match self.model_file(studio.ready) {
            Some(file) => {
                self.next(studio.rigged, What::Rigged, &file, RIG, self.skeleton_params())
            }
            None if studio.rigged.is_some() => ModelNext::Continue,
            None => ModelNext::Make,
        };
        match (next, studio.rigged) {
            // The stage may still show the joints.
            (ModelNext::Continue, Some(id)) if studio.shown != Some(id) => ModelNext::Show(id),
            _ => next,
        }
    }

    fn next(
        &self,
        current: Option<JobId>,
        what: What,
        input: &str,
        workflow: &str,
        params: Option<BTreeMap<String, ParamValue>>,
    ) -> ModelNext {
        let Some(params) = params else { return ModelNext::Make };
        let is_same = |job: &&Job| {
            job.status == JobStatus::Succeeded
                && job.spec.workflow == workflow
                && job.spec.params == params
                && !self.is_damaged(job.id)
        };
        if current.and_then(|id| self.jobs.get(id)).as_ref().is_some_and(is_same) {
            return ModelNext::Continue;
        }
        let known = made_from(&self.jobs, what, input).find(is_same);
        known.map_or(ModelNext::Make, |job| ModelNext::Show(job.id))
    }

    /// The file could not be opened, so the model has to be made again.
    pub fn is_damaged(&self, id: JobId) -> bool {
        let file = self.model_file(Some(id)).map(|file| self.absolute(file));
        let slot = file.and_then(|file| self.studio.models.get(&file));
        matches!(slot, Some(Slot::Failed(_)))
    }

    /// A job for the object on the page. It carries what the object is called and what kind it is.
    pub(super) fn studio_spec(
        &self,
        workflow: &str,
        params: BTreeMap<String, ParamValue>,
    ) -> JobSpec {
        let studio = &self.studio;
        let title = if studio.title.is_empty() { "3D object" } else { &studio.title };
        let preset = Some(studio.kind.preset().into());
        step(workflow, title, params, studio.prompt.clone(), preset)
    }

    /// Full path of the model on the stage.
    pub fn stage_path(&self) -> Option<PathBuf> {
        self.model_file(self.studio.shown).map(|file| self.absolute(file))
    }

    /// The model to draw, and whether it is the one that was asked for.
    pub fn stage_model(&self) -> Option<(&lp_viewport::Model, bool)> {
        let studio = &self.studio;
        let shown = self.stage_path().and_then(|path| studio.models.ready(&path));
        let last = || studio.last_drawn.as_ref().and_then(|path| studio.models.ready(path));
        shown.map(|model| (model, true)).or_else(|| last().map(|model| (model, false)))
    }

    /// Running and finished models for the strip, newest first.
    pub fn studio_models(&self) -> impl Iterator<Item = &Job> {
        let is_wanted = |job: &&Job| {
            what(job).is_some_and(What::is_model)
                && matches!(
                    job.status,
                    JobStatus::Running | JobStatus::Queued | JobStatus::Succeeded
                )
        };
        self.jobs.iter().filter(is_wanted)
    }

    /// Other jobs that were made from the result of this one and cannot be repeated without it.
    pub fn dependants<'a>(&'a self, job: &'a Job) -> impl Iterator<Item = &'a Job> {
        let is_file = |path: &str| job.outputs.iter().any(|file| file == Path::new(path));
        self.jobs.kept().filter(move |other| {
            Asset::of(other).is_some_and(|asset| is_file(asset.input()))
                || Item::of(other).is_some_and(|item| item.inputs().any(is_file))
        })
    }

    /// What the job is about, in the user's words.
    pub fn name_of<'a>(&self, job: &'a Job) -> Cow<'a, str> {
        let made = || Made::of(job).map_or(job.spec.title.as_str(), |made| made.prompt());
        training::title(job).map_or_else(|| made().into(), Cow::from)
    }
}
