//! What is known about the trainings and their jobs.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use lp_core::training::{
    DESCRIBE, DESCRIBE_MODELS, Entry, FEWEST_PICTURES, Kept, Stage, TEST, TRAIN, TRAIN_MODELS,
    TrainingSettings, Unready, is_run,
};
use lp_core::{AddonKind, Job, JobId, JobSpec, JobStatus, Training, TrainingId};

use super::{Open, Step};
use crate::format;
use crate::state::compare::Shot;
use crate::state::made::{file_of, number, text, whole};
use crate::state::{Page, State, addons};

/// Why the main button cannot be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Importing,
    /// How many pictures are missing.
    Pictures(usize),
    Trigger,
    /// How many pictures have no description.
    Texts(usize),
    /// Models of this workflow are missing.
    Models(&'static str),
    Describing,
    /// Its id is not known yet.
    Saving,
    Testing,
    /// No version is chosen yet.
    NothingChosen,
    Keeping,
}

/// What the main button of the open step does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Main {
    Show(Step),
    /// How many pictures get a description.
    Describe(usize),
    Start,
    Pause(JobId),
    GoOn(JobId),
    Test,
    Keep(Option<Stage>),
    Use(Stage),
}

/// Where a training is, for the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    Pictures(usize),
    Describing,
    Waiting,
    /// With the time that is left.
    Running(String),
    Paused(Option<(u32, u32)>),
    /// By an error.
    Stopped(Option<(u32, u32)>),
    Testing,
    Ready,
    Kept,
}

impl Standing {
    pub fn text(&self) -> String {
        let at = |step: &Option<(u32, u32)>| {
            step.map_or(String::new(), |(step, of)| format!(" at step {step} of {of}"))
        };
        match self {
            Self::Pictures(0) => "No pictures yet".into(),
            Self::Pictures(1) => "1 picture".into(),
            Self::Pictures(count) => format!("{count} pictures"),
            Self::Describing => "Descriptions are being written".into(),
            Self::Waiting => "Waiting to be trained".into(),
            Self::Running(left) => format!("Training, {left}"),
            Self::Paused(step) => format!("Paused{}", at(step)),
            Self::Stopped(step) => format!("Stopped by an error{}", at(step)),
            Self::Testing => "Test pictures are being made".into(),
            Self::Ready => "Ready to compare".into(),
            Self::Kept => "Kept".into(),
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Describing | Self::Running(_) | Self::Testing)
    }
}

/// Test pictures that differ only in the LoRA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row<'a> {
    pub prompt: Cow<'a, str>,
    pub seed: i64,
}

/// What a job of a training does, in the user's words. `None` for all other jobs.
pub fn title(job: &Job) -> Option<String> {
    job.spec.training?;
    let name = &job.spec.title;
    Some(match job.spec.workflow.as_str() {
        TRAIN => format!("Train LoRA {name}"),
        DESCRIBE => format!("Describe pictures of {name}"),
        _ => format!("Test picture of {name}"),
    })
}

/// The settings of such a job in a few words.
pub fn summary(job: &Job) -> Option<String> {
    job.spec.training?;
    Some(match job.spec.workflow.as_str() {
        TRAIN => {
            let settings = trained_with(job);
            format!("{} steps · {} pixels", settings.steps, settings.size)
        }
        DESCRIBE => {
            let entries = text(job, "pictures").map(serde_json::from_str::<Vec<Entry>>);
            match entries.and_then(Result::ok).map_or(0, |entries| entries.len()) {
                1 => "1 picture".into(),
                count => format!("{count} pictures"),
            }
        }
        _ => {
            let file = job.spec.loras.first().map(|used| Path::new(&used.file));
            let name = file.and_then(Path::file_name).and_then(|name| name.to_str());
            let step = name.and_then(Stage::step_of);
            let version = version_name(step.map(|step| Stage { run: 0, step }));
            format!("{version} · {}", prompt_of(job))
        }
    })
}

/// The settings that a run was started with.
pub fn trained_with(job: &Job) -> TrainingSettings {
    let value = |name| whole(job, name).and_then(|value| u32::try_from(value).ok()).unwrap_or(0);
    TrainingSettings {
        size: value("size"),
        steps: value("steps"),
        rank: value("rank"),
        learning_rate: number(job, "learning_rate").unwrap_or_default(),
        seed: value("seed"),
    }
}

pub fn prompt_of(job: &Job) -> &str {
    text(job, "prompt").unwrap_or_default()
}

fn seed_of(job: &Job) -> i64 {
    whole(job, "seed").unwrap_or_default()
}

fn is_active(job: &Job) -> bool {
    !job.status.is_finished()
}

/// The stage that a test picture was made with. `None` if it was made without.
fn stage_of(training: &Training, job: &Job) -> Option<Stage> {
    let file = &job.spec.loras.first()?.file;
    training.stages.iter().copied().find(|stage| stage.lora_file(training.id) == *file)
}

/// The best picture of a kind comes first: a finished one, then one that is on its way.
fn rank(job: &Job) -> (u8, JobId) {
    let rank = match job.status {
        JobStatus::Succeeded => 2,
        JobStatus::Queued | JobStatus::Running => 1,
        _ => 0,
    };
    (rank, job.id)
}

impl State {
    /// Jobs of one kind, newest first.
    fn training_jobs(&self, id: TrainingId, workflow: &'static str) -> Vec<&Job> {
        let wanted = |job: &&Job| job.spec.training == Some(id) && job.spec.workflow == workflow;
        let mut jobs: Vec<&Job> = self.jobs.iter().filter(wanted).collect();
        jobs.sort_unstable_by_key(|job| std::cmp::Reverse(job.id));
        jobs
    }

    /// The training that is on the page right now.
    pub fn visible_training(&self) -> Option<&Open> {
        let here = self.page == Page::Addons && self.addons.tab == addons::Tab::Own;
        self.training.open.as_ref().filter(|_| here)
    }

    pub fn describing(&self, id: TrainingId) -> Option<&Job> {
        self.training_jobs(id, DESCRIBE).into_iter().find(|job| is_active(job))
    }

    /// The job whose progress the page shows.
    pub fn training_progress_on_page(&self) -> Option<&Job> {
        let open = self.visible_training()?;
        match open.step {
            Step::Texts => self.describing(open.now.id),
            Step::Train => self.newest_run(open.now.id).filter(|job| is_active(job)),
            Step::Pictures | Step::Compare => None,
        }
    }

    /// The last attempt to write descriptions went wrong.
    pub fn describing_failed(&self, id: TrainingId) -> Option<&Job> {
        let newest = self.training_jobs(id, DESCRIBE).into_iter().next();
        newest.filter(|job| job.status == JobStatus::Failed)
    }

    pub fn newest_run(&self, id: TrainingId) -> Option<&Job> {
        self.training_jobs(id, TRAIN).into_iter().next()
    }

    /// The run on the graphics card, whichever training it belongs to.
    pub fn running_training(&self) -> Option<&Job> {
        self.jobs.running().find(|job| is_run(job))
    }

    /// The step that a run has reached, and how many it has.
    pub fn run_steps(&self, job: &Job) -> Option<(u32, u32)> {
        let pace = self.training.paces.get(&job.id).map(|pace| pace.at.0);
        // After a start of the app only the files tell how far it came.
        let training = job.spec.training.and_then(|id| self.training.get(id));
        let stages = training.into_iter().flat_map(|training| &training.stages);
        let saved = stages.filter(|stage| stage.run == job.id).map(|stage| stage.step).max();
        Some((pace.max(saved)?, trained_with(job).steps))
    }

    /// Measured, or from experience as long as nothing is measured yet.
    pub fn run_time_left(&self, job: &Job) -> String {
        let settings = trained_with(job);
        let pace = self.training.paces.get(&job.id).and_then(|pace| pace.seconds_per_step());
        let done = self.run_steps(job).map_or(0, |(step, _)| step);
        let steps = settings.steps.saturating_sub(done) as f32;
        format::remaining((steps * pace.unwrap_or(settings.seconds_per_step())) as u64)
    }

    pub fn standing(&self, training: &Training) -> Standing {
        let id = training.id;
        if let Some(run) = self.newest_run(id) {
            match run.status {
                JobStatus::Queued => return Standing::Waiting,
                JobStatus::Running => return Standing::Running(self.run_time_left(run)),
                JobStatus::Cancelled | JobStatus::Interrupted => {
                    return Standing::Paused(self.run_steps(run));
                }
                JobStatus::Failed => return Standing::Stopped(self.run_steps(run)),
                JobStatus::Succeeded => {}
            }
        }
        if self.describing(id).is_some() {
            Standing::Describing
        } else if training.kept.iter().any(|kept| self.is_there(kept)) {
            Standing::Kept
        } else if self.training_jobs(id, TEST).into_iter().any(is_active) {
            Standing::Testing
        } else if !training.stages.is_empty() {
            Standing::Ready
        } else {
            Standing::Pictures(training.pictures.len())
        }
    }

    /// The user can delete a LoRA that was kept.
    fn is_there(&self, kept: &Kept) -> bool {
        self.known().addon(AddonKind::Lora, &kept.file).is_some()
    }

    pub fn kept_file(&self, stage: Stage) -> Option<&str> {
        let kept = self.training.open.as_ref()?.kept(stage)?;
        self.is_there(kept).then_some(kept.file.as_str())
    }

    // --- The open training ---

    pub fn training_reached(&self, step: Step) -> bool {
        let Some(open) = &self.training.open else { return false };
        let pictures = open.now.pictures.len();
        let has_run = !open.now.stages.is_empty() || self.newest_run(open.now.id).is_some();
        match step {
            Step::Pictures => true,
            Step::Texts => pictures > 0,
            Step::Train => pictures >= FEWEST_PICTURES || has_run,
            Step::Compare => !open.now.stages.is_empty(),
        }
    }

    pub fn models_of_training(&self, workflow: &str) -> Vec<String> {
        let ids: &[&str] = match workflow {
            DESCRIBE => &DESCRIBE_MODELS,
            TRAIN => &TRAIN_MODELS,
            other => return self.templates.models(other).to_vec(),
        };
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    /// The workflow of the open step that needs models.
    pub(in crate::state) fn training_workflow(&self) -> Option<&'static str> {
        match self.visible_training()?.step {
            Step::Pictures => None,
            Step::Texts => Some(DESCRIBE),
            Step::Train => Some(TRAIN),
            Step::Compare => Some(TEST),
        }
    }

    fn lacks(&self, workflow: &'static str) -> Option<Blocked> {
        let needed = self.models_of_training(workflow);
        self.missing(&needed).next().map(|_| Blocked::Models(workflow))
    }

    /// What the main button does, and why it cannot be pressed.
    pub fn training_main(&self) -> Option<(Main, Option<Blocked>)> {
        let open = self.training.open.as_ref()?;
        let saving = (open.now.id == 0).then_some(Blocked::Saving);
        let describing = self.describing(open.now.id).map(|_| Blocked::Describing);
        let empty = open.now.pictures.iter().filter(|p| p.text.trim().is_empty()).count();
        Some(match open.step {
            Step::Pictures => {
                let missing = FEWEST_PICTURES.saturating_sub(open.now.pictures.len());
                let missing = (missing > 0).then_some(Blocked::Pictures(missing));
                let importing = open.import.is_busy().then_some(Blocked::Importing);
                (Main::Show(Step::Texts), importing.or(missing))
            }
            Step::Texts if empty > 0 && describing.is_none() => {
                (Main::Describe(empty), self.lacks(DESCRIBE).or(saving))
            }
            Step::Texts => {
                let blocked = open.now.unready().map(Blocked::from);
                (Main::Show(Step::Train), describing.or(blocked))
            }
            Step::Train => self.train_main(open, describing, saving),
            Step::Compare => self.compare_main(open),
        })
    }

    fn train_main(
        &self,
        open: &Open,
        describing: Option<Blocked>,
        saving: Option<Blocked>,
    ) -> (Main, Option<Blocked>) {
        let blocked = |because: Option<Blocked>| because.or_else(|| self.lacks(TRAIN));
        match self.newest_run(open.now.id) {
            Some(run) if is_active(run) => (Main::Pause(run.id), None),
            Some(run) if run.status != JobStatus::Succeeded => (Main::GoOn(run.id), blocked(None)),
            Some(run) if self.is_trained_as_it_is(open, run) => (Main::Show(Step::Compare), None),
            _ => {
                let unready = open.now.unready().map(Blocked::from);
                (Main::Start, describing.or(blocked(unready)).or(saving))
            }
        }
    }

    /// Whether another run would only repeat this one.
    fn is_trained_as_it_is(&self, open: &Open, run: &Job) -> bool {
        !open.now.stages.is_empty()
            && open.now.train().is_none_or(|spec| spec.params == run.spec.params)
    }

    /// Whether going on uses other pictures or settings than those on the page.
    pub fn has_changed_since(&self, run: &Job) -> bool {
        let open =
            self.training.open.as_ref().filter(|open| Some(open.now.id) == run.spec.training);
        let spec = open.and_then(|open| open.now.train());
        spec.is_some_and(|spec| spec.params != run.spec.params)
    }

    fn compare_main(&self, open: &Open) -> (Main, Option<Blocked>) {
        let large = open.large.and_then(|id| self.jobs.get(id));
        let chosen = large.and_then(|job| stage_of(&open.now, job));
        let of_run = self.compared_stages();
        let kept = || of_run.iter().rev().copied().find(|stage| self.kept_file(*stage).is_some());
        if let Some(stage) = chosen.or_else(kept) {
            return if self.kept_file(stage).is_some() {
                (Main::Use(stage), None)
            } else {
                (Main::Keep(Some(stage)), open.keeping.map(|_| Blocked::Keeping))
            };
        }
        let tests = self.compared_tests();
        if tests.iter().any(|job| job.status == JobStatus::Succeeded) {
            (Main::Keep(None), Some(Blocked::NothingChosen))
        } else if tests.iter().any(|job| is_active(job)) {
            (Main::Keep(None), Some(Blocked::Testing))
        } else {
            (Main::Test, self.lacks(TEST))
        }
    }

    /// Runs that have something to compare, newest first.
    pub fn runs_to_compare(&self) -> Vec<JobId> {
        let stages = self.training.open.iter().flat_map(|open| &open.now.stages);
        let mut runs: Vec<JobId> = stages.map(|stage| stage.run).collect();
        runs.sort_unstable_by(|a, b| b.cmp(a));
        runs.dedup();
        runs
    }

    pub fn compared_run(&self) -> Option<JobId> {
        let runs = self.runs_to_compare();
        let chosen = self.training.open.as_ref()?.run.filter(|run| runs.contains(run));
        chosen.or(runs.first().copied())
    }

    /// From the first to the last.
    pub fn compared_stages(&self) -> Vec<Stage> {
        let (Some(run), Some(open)) = (self.compared_run(), &self.training.open) else {
            return Vec::new();
        };
        let mut stages: Vec<Stage> =
            open.now.stages.iter().copied().filter(|stage| stage.run == run).collect();
        stages.sort_unstable();
        stages
    }

    /// Test pictures of the stages that are compared, without those that were made without them.
    fn compared_tests(&self) -> Vec<&Job> {
        let (Some(run), Some(open)) = (self.compared_run(), &self.training.open) else {
            return Vec::new();
        };
        let of_run = |job: &&Job| stage_of(&open.now, job).is_some_and(|stage| stage.run == run);
        self.training_jobs(open.now.id, TEST).into_iter().filter(of_run).collect()
    }

    /// One row for each prompt that was tried with this run: those of now first, then older ones.
    pub fn test_rows(&self) -> Vec<Row<'_>> {
        let Some(open) = &self.training.open else { return Vec::new() };
        let seed = i64::from(open.now.settings.seed);
        let current = open.now.test_prompts().into_iter().zip(seed..);
        let current: Vec<Row<'_>> =
            current.map(|(prompt, seed)| Row { prompt: prompt.into(), seed }).collect();
        let mut rows: Vec<Row<'_>> = Vec::new();
        // The oldest first, because this is the order in which they were asked for.
        for job in self.compared_tests().into_iter().rev() {
            let row = Row { prompt: prompt_of(job).into(), seed: seed_of(job) };
            if !rows.contains(&row) {
                rows.push(row);
            }
        }
        if rows.is_empty() {
            return current;
        }
        rows.sort_by_key(|row| current.iter().position(|now| now == row).unwrap_or(usize::MAX));
        rows
    }

    /// The test pictures of one row, in the order of `versions`.
    pub fn test_cells(&self, row: &Row<'_>, versions: &[Option<Stage>]) -> Vec<Option<&Job>> {
        let Some(open) = &self.training.open else { return Vec::new() };
        let jobs = self.training_jobs(open.now.id, TEST).into_iter();
        let jobs: Vec<&Job> =
            jobs.filter(|job| prompt_of(job) == row.prompt && seed_of(job) == row.seed).collect();
        let shows = |job: &Job, version: &Option<Stage>| match version {
            Some(stage) => stage_of(&open.now, job) == Some(*stage),
            None => job.spec.loras.is_empty(),
        };
        let best = |version| {
            jobs.iter().copied().filter(|job| shows(job, version)).max_by_key(|job| rank(job))
        };
        versions.iter().map(best).collect()
    }

    /// Without the LoRA first, then its stages.
    pub fn versions(&self) -> Vec<Option<Stage>> {
        std::iter::once(None).chain(self.compared_stages().into_iter().map(Some)).collect()
    }

    pub fn version_of(&self, job: &Job) -> Option<Stage> {
        stage_of(&self.training.open.as_ref()?.now, job)
    }

    /// Test pictures of the compared run that were not made yet, or that went wrong.
    pub fn missing_tests(&self) -> Vec<JobSpec> {
        let (Some(run), Some(open)) = (self.compared_run(), &self.training.open) else {
            return Vec::new();
        };
        let jobs = self.training_jobs(open.now.id, TEST);
        let is_there = |spec: &JobSpec| {
            jobs.iter().any(|job| {
                (is_active(job) || job.status == JobStatus::Succeeded)
                    && job.spec.params == spec.params
                    && job.spec.loras == spec.loras
            })
        };
        open.now.tests(run).into_iter().filter(|spec| !is_there(spec)).collect()
    }

    /// The first finished test picture of a stage, relative to the library.
    pub(super) fn preview_of(&self, stage: Stage) -> Option<PathBuf> {
        let jobs = self.test_rows();
        let mut cells = jobs.iter().flat_map(|row| self.test_cells(row, &[Some(stage)])).flatten();
        cells.find_map(|job| {
            file_of(job).filter(|_| job.status == JobStatus::Succeeded).map(PathBuf::from)
        })
    }

    /// A test picture for the comparison.
    pub fn test_shot(&self, job: &Job) -> Option<Shot> {
        let path = file_of(job).filter(|_| job.status == JobStatus::Succeeded)?;
        Some(Shot {
            path: path.to_string_lossy().into_owned(),
            name: version_name(self.version_of(job)).into(),
            size: Some(test_size(job)),
            about: Some(prompt_of(job).to_owned()),
        })
    }
}

pub fn test_size(job: &Job) -> (u32, u32) {
    let side = |name| whole(job, name).and_then(|side| u32::try_from(side).ok()).unwrap_or(1024);
    (side("width").max(1), side("height").max(1))
}

pub fn version_name(version: Option<Stage>) -> String {
    match version {
        Some(stage) => format!("After {} steps", stage.step),
        None => "Without the LoRA".into(),
    }
}

impl From<Unready> for Blocked {
    fn from(unready: Unready) -> Self {
        match unready {
            Unready::Pictures(missing) => Self::Pictures(missing),
            Unready::Texts(missing) => Self::Texts(missing),
            Unready::Trigger => Self::Trigger,
        }
    }
}
