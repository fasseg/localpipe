//! A simulated backend for `--demo`: setup, downloads, previews, success and failures without a
//! GPU. Commands and ticks drive it, so tests can run it without waiting.

mod art;
mod assets;
mod figure;
mod kit;
mod object;
pub mod shop;
mod surface;
pub mod training;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use image::{ImageFormat, RgbImage};
use lp_core::agent::Answer;
use lp_core::api::{
    BackendLink, Command, EngineState, Event, ModelState, Notice, NoticeLevel, Progress,
    SetupState, Snapshot, VramUsage,
};
use lp_core::asset::is_tool_job;
use lp_core::online::CATALOG_HOST;
use lp_core::training::is_run;
use lp_core::{
    Catalog, ErrorKind, Job, JobError, JobId, JobSpec, JobStatus, ParamValue, ProjectPaths,
    Settings,
};
use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::state::materials::item::Item;
use crate::state::studio::asset::Asset;
use art::encode;
#[cfg(test)]
pub use art::scene;
#[cfg(test)]
pub use assets::save_item;
#[cfg(test)]
pub use figure::Thing;
#[cfg(test)]
pub use object::{Object, Part, cut_out};
use shop::Shop;
#[cfg(test)]
pub use surface::texture;
use training::Trainings;

const TICK: Duration = Duration::from_millis(100);
const BYTES_PER_SECOND: u64 = 600_000_000;
const VRAM_TOTAL: u64 = 16 << 30;
const VRAM_IDLE: u64 = 1_300_000_000;
const VRAM_LOADED: u64 = 12_900_000_000;

/// Step title, duration in ticks, and what it prints.
const SETUP: [(&str, u32, &[&str]); 6] = [
    ("Finding the graphics card", 3, &["Found gfx1101"]),
    ("Downloading the engine", 15, &["Engine at 7f9c8c80"]),
    ("Preparing Python", 10, &["Using CPython 3.13.11"]),
    (
        "Installing PyTorch for AMD (about 2.4 GB)",
        40,
        &[
            "Collecting rocm-sdk-core==10.2.0",
            "Downloading torch-2.16.0+rocm10.2",
            "Installed 31 packages",
        ],
    ),
    ("Installing engine packages", 20, &["Resolved 74 packages", "Installed 74 packages"]),
    ("Testing the graphics card", 12, &["AMD Radeon RX 7800 XT, 16.0 GiB"]),
];

macro_rules! templates {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("../../../workflows/", $name, ".json")))),*]
    };
}

/// The program can run without its project folder in demo mode.
const TEMPLATES: [(&str, &str); 29] = templates![
    "text_to_image",
    "text_to_image_qwen",
    "text_to_image_flux",
    "text_to_image_sdxl",
    "image_to_image",
    "image_to_image_sdxl",
    "inpaint",
    "edit_image_1",
    "edit_image_2",
    "edit_image_3",
    "edit_image_flux_1",
    "edit_image_flux_2",
    "edit_image_flux_3",
    "pose_to_image",
    "depth_to_image",
    "outline_to_image",
    "upscale",
    "cut_out",
    "image_to_3d_draft",
    "image_to_3d",
    "image_to_3d_pixal_draft",
    "image_to_3d_pixal",
    "text_to_texture",
    "photo_to_texture",
    "repair_texture",
    "texture_to_maps",
    "texture_to_maps_2k",
    "train_lora",
    "describe_pictures"
];

/// A temporary project folder with the real catalogue and workflow templates.
pub fn create_project() -> anyhow::Result<TempDir> {
    let folder = tempfile::Builder::new().prefix("localpipe-demo-").tempdir()?;
    let write = |name: &str, content: &str| {
        let path = folder.path().join(name);
        std::fs::write(&path, content).with_context(|| format!("cannot write {}", path.display()))
    };
    std::fs::create_dir(folder.path().join("workflows"))?;
    write("catalog.toml", include_str!("../../../catalog.toml"))?;
    write("presets.toml", include_str!("../../../presets.toml"))?;
    for (name, content) in TEMPLATES {
        write(&format!("workflows/{name}.json"), content)?;
    }
    Ok(folder)
}

pub async fn run(paths: ProjectPaths, catalog: Catalog, link: BackendLink) {
    let demo = Demo::new(paths, catalog, link.events);
    work(demo, link.commands, TICK).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
}

/// What is there from the start, in tests that only want to make things.
#[cfg(test)]
#[derive(Clone)]
pub struct Ready {
    /// Models that are not installed.
    pub missing: &'static [&'static str],
    pub tools: bool,
    /// Whether some pictures fail as in the demo.
    pub problems: bool,
    pub tick: Duration,
}

#[cfg(test)]
pub async fn run_ready(paths: ProjectPaths, catalog: Catalog, link: BackendLink, ready: Ready) {
    let mut demo = Demo::empty(paths, catalog, link.events);
    (demo.engine, demo.problems) = (EngineState::Ready, ready.problems);
    for (id, state) in &mut demo.models {
        if !ready.missing.contains(&id.as_str()) {
            *state = ModelState::Installed;
        }
    }
    demo.greet(ready.tools);
    work(demo, link.commands, ready.tick).await;
}

async fn work(mut demo: Demo, mut commands: UnboundedReceiver<Command>, tick: Duration) {
    let mut ticks = tokio::time::interval(tick);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Shutdown | Command::HandOver) => break,
                Some(command) => demo.handle(command),
            },
            _ = ticks.tick() => demo.tick(),
        }
    }
}

pub struct Demo {
    paths: ProjectPaths,
    catalog: Catalog,
    events: UnboundedSender<Event>,
    engine: EngineState,
    /// Ticks until a starting or stopping engine has changed its state.
    engine_delay: u32,
    setup: Option<(usize, u32)>,
    models: Vec<(String, ModelState)>,
    /// Bytes per model.
    downloaded: HashMap<String, u64>,
    jobs: Vec<Job>,
    next_id: JobId,
    /// Ticks since the running job started.
    job_ticks: u32,
    /// The same for the job that needs no engine.
    tool_ticks: u32,
    runs: u32,
    /// Two pictures fail, to show what that looks like.
    problems: bool,
    settings: Settings,
    shop: Shop,
    trainings: Trainings,
}

impl Demo {
    pub fn new(paths: ProjectPaths, catalog: Catalog, events: UnboundedSender<Event>) -> Self {
        let mut demo = Self::empty(paths, catalog, events);
        if let Err(error) = demo.add_example() {
            tracing::warn!("the demo has no example of a training: {error:#}");
        }
        demo.greet(false);
        demo
    }

    fn empty(paths: ProjectPaths, catalog: Catalog, events: UnboundedSender<Event>) -> Self {
        let models = catalog.models.iter().map(|m| (m.id.clone(), ModelState::Missing)).collect();
        let shop = Shop::new(&paths, events.clone());
        Self {
            paths,
            catalog,
            events,
            engine: EngineState::NotInstalled,
            engine_delay: 0,
            setup: None,
            models,
            downloaded: HashMap::new(),
            jobs: Vec::new(),
            next_id: 1,
            job_ticks: 0,
            tool_ticks: 0,
            runs: 0,
            problems: true,
            settings: Settings::default(),
            shop,
            trainings: Trainings::default(),
        }
    }

    fn greet(&self, tools: bool) {
        self.send(Event::Snapshot(Box::new(Snapshot {
            engine: self.engine.clone(),
            setup: SetupState::Idle,
            jobs: self.jobs.clone(),
            models: self.models.clone(),
            settings: self.settings.clone(),
            vram: None,
            addons: self.shop.addons.clone(),
            hosts: self.shop.hosts.clone(),
            trainings: self.trainings.list.clone(),
            tools,
        })));
    }

    /// Bytes to download for a model.
    #[cfg(test)]
    pub fn size(&self, id: &str) -> u64 {
        self.bytes(id).1
    }

    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub fn handle(&mut self, command: Command) {
        match command {
            Command::Enqueue(spec) => {
                self.enqueue(spec);
            }
            Command::Submit { specs, reply, .. } => {
                let ids = specs.into_iter().map(|spec| self.enqueue(spec)).collect();
                reply.send(Answer::Submitted(ids));
            }
            Command::Cancel(id) => self.finish(id, JobStatus::Cancelled, None, Vec::new()),
            Command::Retry { job: id, low_memory } => {
                let Some(at) = self.jobs.iter().position(|j| j.id == id) else { return };
                let mut job = self.jobs.remove(at);
                job.status = JobStatus::Queued;
                job.spec.low_memory |= low_memory;
                (job.started_at, job.finished_at, job.error) = (None, None, None);
                job.outputs.clear();
                self.send(Event::Job(job.clone()));
                self.jobs.push(job);
            }
            Command::Remove(id) => self.clear(|job| job.id == id),
            Command::ClearFinished => self.clear(|_| true),
            Command::DeleteResults(ids) => self.delete(&ids),
            Command::SetFavourite { job: id, favourite } => {
                if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
                    job.favourite = favourite;
                    let job = job.clone();
                    self.send(Event::Job(job));
                }
            }

            Command::StartEngine => self.set_engine(EngineState::Starting, 20),
            Command::StopEngine => {
                self.interrupt();
                self.set_engine(EngineState::Stopping, 8);
            }
            Command::RestartEngine => {
                self.interrupt();
                self.set_engine(EngineState::Starting, 25);
            }
            Command::FreeVram => self.send_vram(VRAM_IDLE),

            Command::RunSetup => self.start_setup_step(0),
            Command::CancelSetup => {
                self.setup = None;
                self.send(Event::Setup(SetupState::Idle));
            }

            Command::DownloadModel(id) => self.set_model(&id, ModelState::Waiting),
            Command::PauseDownload(id) => {
                let (done, total) = self.bytes(&id);
                self.set_model(&id, ModelState::Paused { done, total });
            }
            Command::DeleteModel(id) => {
                self.downloaded.remove(&id);
                self.set_model(&id, ModelState::Missing);
            }

            Command::UpdateSettings(settings) => {
                self.settings = settings.sanitized();
                self.shop.apply(&self.settings);
                self.send(Event::Settings(self.settings.clone()));
            }
            Command::Export { job, profile, folder, movements, replace } => {
                self.export(job, profile, folder, movements, replace);
            }
            Command::ExportForAgent { job, profile, folder, movements, replace, reply } => {
                reply.send(Answer::Exported(
                    self.write_export(job, profile, &folder, &movements, replace),
                ));
            }
            Command::SaveTraining(training) => self.save_training(training),
            Command::DeleteTraining(id) => self.delete_training(id),
            Command::KeepStage { training, stage, preview } => {
                self.keep_stage(training, stage, preview.as_deref());
            }
            Command::DeleteAddon { kind, file } => {
                self.forget_kept(kind, &file);
                self.shop.handle(Command::DeleteAddon { kind, file });
            }
            Command::Shutdown | Command::HandOver => {}
            other => self.shop.handle(other),
        }
    }

    fn enqueue(&mut self, spec: JobSpec) -> JobId {
        let job = Job {
            id: self.next_id,
            spec,
            status: JobStatus::Queued,
            created_at: now(),
            started_at: None,
            finished_at: None,
            error: None,
            outputs: Vec::new(),
            favourite: false,
            in_queue: true,
        };
        let id = job.id;
        self.next_id += 1;
        self.send(Event::Job(job.clone()));
        self.jobs.push(job);
        id
    }

    pub fn tick(&mut self) {
        self.tick_setup();
        self.tick_engine();
        self.tick_download();
        self.tick_job();
        self.tick_tool();
        self.shop.tick();
    }

    fn start_setup_step(&mut self, index: usize) {
        let (step, ..) = SETUP[index];
        self.setup = Some((index, 0));
        self.send(Event::Setup(SetupState::Running { step: step.into() }));
        self.send(Event::SetupLog(format!("==> {step}")));
    }

    fn tick_setup(&mut self) {
        let Some((index, ticks)) = &mut self.setup else { return };
        *ticks += 1;
        let (index, ticks) = (*index, *ticks);
        let (_, duration, lines) = SETUP[index];
        let every = duration / lines.len() as u32;
        if ticks % every == 0
            && let Some(line) = lines.get((ticks / every) as usize - 1)
        {
            self.send(Event::SetupLog((*line).into()));
        }
        if ticks < duration {
            return;
        }
        if index + 1 < SETUP.len() {
            self.start_setup_step(index + 1);
        } else {
            self.setup = None;
            self.send(Event::Setup(SetupState::Idle));
            self.send(Event::Tools(true));
            self.set_engine(EngineState::Starting, 20);
        }
    }

    fn set_engine(&mut self, engine: EngineState, delay: u32) {
        self.engine_delay = delay;
        self.send(Event::Engine(engine.clone()));
        self.engine = engine;
    }

    fn tick_engine(&mut self) {
        if self.engine_delay == 0 {
            return;
        }
        self.engine_delay -= 1;
        if self.engine_delay > 0 {
            return;
        }
        match self.engine {
            EngineState::Starting => {
                self.set_engine(EngineState::Ready, 0);
                self.send_vram(VRAM_IDLE);
            }
            EngineState::Stopping => self.set_engine(EngineState::Stopped, 0),
            _ => {}
        }
    }

    fn send_vram(&self, used: u64) {
        self.send(Event::Vram(VramUsage { used, total: VRAM_TOTAL }));
    }

    fn set_model(&mut self, id: &str, state: ModelState) {
        if let Some((_, current)) = self.models.iter_mut().find(|(known, _)| known == id) {
            *current = state.clone();
            self.send(Event::Model { id: id.into(), state });
        }
    }

    /// Downloaded and total size.
    fn bytes(&self, id: &str) -> (u64, u64) {
        let total = self.catalog.get(id).map_or(1, |model| model.total_size());
        (self.downloaded.get(id).copied().unwrap_or(0), total)
    }

    fn tick_download(&mut self) {
        let find = |matches: fn(&ModelState) -> bool| {
            self.models.iter().find(|(_, state)| matches(state)).map(|(id, _)| id.clone())
        };
        let next = find(|state| matches!(state, ModelState::Downloading { .. }))
            .or_else(|| find(|state| *state == ModelState::Waiting));
        let Some(id) = next else { return };
        let (done, total) = self.bytes(&id);
        let done = done + BYTES_PER_SECOND / 10;
        self.downloaded.insert(id.clone(), done);
        let gated = self.catalog.get(&id).is_some_and(|model| model.gated);
        if gated && !self.shop.has_key(CATALOG_HOST) {
            let message = "This model needs a Hugging Face key. Accept the licence on its page, \
                           then save a key in Settings.";
            self.set_model(&id, ModelState::Failed { message: message.into() });
            return;
        }
        let state = if done < total {
            ModelState::Downloading { done, total, bytes_per_second: BYTES_PER_SECOND }
        } else {
            ModelState::Installed
        };
        self.set_model(&id, state);
    }

    fn interrupt(&mut self) {
        let on_engine = |job: &&Job| !is_tool_job(&job.spec.workflow);
        let mut running = self.jobs.iter().filter(|job| job.status == JobStatus::Running);
        let running = running.find(on_engine);
        if let Some(id) = running.map(|job| job.id) {
            self.finish(id, JobStatus::Interrupted, None, Vec::new());
        }
    }

    /// Images stay in the library when their job leaves the queue.
    fn clear(&mut self, matches: impl Fn(&Job) -> bool) {
        let cleared = |job: &mut Job| job.status.is_finished() && matches(job);
        self.jobs.retain_mut(|job| {
            if !cleared(job) {
                return true;
            }
            // A run that was stopped is paused.
            let keep = job.status == JobStatus::Succeeded || is_run(job);
            job.in_queue = false;
            let event = if keep { Event::Job(job.clone()) } else { Event::JobRemoved(job.id) };
            let _ = self.events.send(event);
            keep
        });
    }

    fn delete(&mut self, ids: &[JobId]) {
        let library = self.paths.library();
        for job in self.jobs.extract_if(.., |j| j.status.is_finished() && ids.contains(&j.id)) {
            for output in &job.outputs {
                let _ = std::fs::remove_file(library.join(output));
            }
            let _ = self.events.send(Event::JobRemoved(job.id));
        }
    }

    fn finish(
        &mut self,
        id: JobId,
        status: JobStatus,
        error: Option<JobError>,
        outputs: Vec<PathBuf>,
    ) {
        let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) else { return };
        job.status = status;
        job.error = error;
        job.outputs = outputs;
        job.finished_at = Some(now());
        let job = job.clone();
        self.send(Event::Job(job.clone()));
        self.training_job_ended(&job);
    }

    fn tick_job(&mut self) {
        if self.engine != EngineState::Ready {
            return;
        }
        let on_engine =
            |job: &Job, status| job.status == status && !is_tool_job(&job.spec.workflow);
        let running = self.jobs.iter().find(|job| on_engine(job, JobStatus::Running)).cloned();
        let Some(job) = running else {
            let mut jobs = self.jobs.iter_mut();
            if let Some(job) = jobs.find(|job| on_engine(job, JobStatus::Queued)) {
                job.status = JobStatus::Running;
                job.started_at = Some(now());
                let job = job.clone();
                self.job_ticks = 0;
                // Only pictures count, so that the problems below come up as planned.
                self.runs += u32::from(!is_staged(&job) && job.spec.training.is_none());
                self.send(Event::Job(job));
            }
            return;
        };

        const LOAD: u32 = 12;
        const STEP: u32 = 5;
        self.job_ticks += 1;
        let ticks = self.job_ticks;
        if is_staged(&job) {
            self.tick_asset(&job, ticks);
            return;
        }
        if Self::is_training_work(&job) {
            self.tick_training(&job, ticks);
            return;
        }
        let progress = |stage: &str, step, nodes| {
            self.send(Event::Progress(Progress { job: job.id, stage: stage.into(), step, nodes }));
        };
        if ticks == 1 {
            progress("Load image model", None, (0, 10));
        }
        if ticks == LOAD {
            self.send_vram(VRAM_LOADED);
            progress("Read prompt", None, (3, 10));
        }
        // Each problem is shown once, so that the rest can be tried in peace.
        let failure = match self.runs {
            _ if !self.problems || job.spec.training.is_some() => None,
            3 if !job.spec.low_memory => Some(out_of_memory()),
            5 => Some(engine_crash()),
            _ => None,
        };
        let number = |name: &str| match job.spec.params.get(name) {
            Some(ParamValue::Int(value)) => *value as u32,
            _ => 8,
        };
        let steps = number("steps");
        let sampling = ticks.saturating_sub(LOAD);
        if sampling == 0 || sampling % STEP != 0 {
            return;
        }
        let step = sampling / STEP;
        if step == 3
            && let Some(error) = failure
        {
            self.finish(job.id, JobStatus::Failed, Some(error), Vec::new());
            return;
        }
        let (width, height, seed) = (number("width"), number("height"), number("seed"));
        if step <= steps {
            progress("Generate image", Some((step, steps)), (7, 10));
            if self.settings.live_preview {
                let noise = 1.0 - step as f32 / (steps + 1) as f32;
                let draft = self
                    .paint_test(&job, width / 4)
                    .unwrap_or_else(|| art::draft(&job, seed, (width / 4, height / 4), noise));
                match encode(&draft, ImageFormat::Jpeg) {
                    Ok(image) => self.send(Event::Preview { job: job.id, image: image.into() }),
                    Err(error) => tracing::warn!("demo preview: {error}"),
                }
            }
        } else if step == steps + 1 {
            progress("Decode image", None, (8, 10));
        } else {
            let saved = self.save(&job);
            self.finish_saved(job.id, saved);
        }
    }

    fn finish_saved(&mut self, id: JobId, saved: anyhow::Result<Vec<PathBuf>>) {
        match saved {
            Ok(outputs) => self.finish(id, JobStatus::Succeeded, None, outputs),
            Err(error) => {
                let text = format!("The result of the demo could not be saved: {error}");
                self.send(Event::Notice(Notice { level: NoticeLevel::Error, text }));
                self.finish(id, JobStatus::Cancelled, None, Vec::new());
            }
        }
    }

    /// Guides come first, as in the real engine.
    fn save(&self, job: &Job) -> anyhow::Result<Vec<PathBuf>> {
        let library = self.paths.library();
        std::fs::create_dir_all(library.join("images"))?;
        let painting = match self.paint_test(job, training::number(job, "width")) {
            Some(image) => art::Painting { image, guide: None },
            None => art::paint(job, &library)?,
        };
        let save = |image: &RgbImage, name: &str| -> anyhow::Result<PathBuf> {
            let output = PathBuf::from(format!("images/{}-{}-{name}.png", job.id, self.runs));
            std::fs::write(library.join(&output), encode(image, ImageFormat::Png)?)?;
            Ok(output)
        };
        let guide = painting.guide.as_ref().map(|guide| save(guide, "guide")).transpose()?;
        Ok(guide.into_iter().chain([save(&painting.image, "image")?]).collect())
    }
}

/// Jobs of the 3D and Materials pages have named stages instead of a picture that gets clearer.
fn is_staged(job: &Job) -> bool {
    Asset::of(job).is_some() || Item::of(job).is_some()
}

fn out_of_memory() -> JobError {
    JobError {
        kind: ErrorKind::OutOfMemory,
        message: "The graphics card ran out of memory. Close other programs that use it, or try \
                  again with less memory, which is slower."
            .into(),
        detail: Some(
            "torch.OutOfMemoryError: HIP out of memory. Tried to allocate 1.50 GiB. GPU 0 has a \
             total capacity of 15.98 GiB of which 812.00 MiB is free.\n  File \
             \"comfy/ldm/lumina/model.py\", line 512, in forward\n    x = layer(x, mask, \
             freqs_cis, adaln_input)\n  File \"comfy/ops.py\", line 164, in forward\n    return \
             super().forward(*args, **kwargs)"
                .into(),
        ),
    }
}

fn engine_crash() -> JobError {
    JobError {
        kind: ErrorKind::EngineCrashed,
        message: "The engine stopped while it was working on this image. Try again.".into(),
        detail: Some("Process exited with signal 6 (SIGABRT)".into()),
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
