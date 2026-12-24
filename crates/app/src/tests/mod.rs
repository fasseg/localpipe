//! Drives the real views and update logic together, without a window or a GPU.

mod behaviour;
mod demo;
mod features;
mod focus;
mod live;
mod materials;
mod materials_screens;
mod screens;
mod skeleton;
mod skeleton_screens;
mod studio;
mod studio_screens;
mod training;
mod training_screens;

use std::path::Path;
use std::sync::Once;
use std::time::Instant;

use iced::{Size, window};
use iced_test::Simulator;
use iced_test::selector::Candidate;
use lp_core::api::{Command, EngineState, Event, ModelState, SetupState, Snapshot, VramUsage};
use lp_core::{
    Addon, Catalog, ErrorKind, Job, JobError, JobId, JobSpec, JobStatus, Preset, ProjectPaths,
    Settings,
};

use crate::demo::training::{example_picture, test_picture};
use crate::demo::{Thing, cut_out, scene, shop};
use crate::effects::to_handle;
use crate::state::create::Known;
use crate::state::images::{Key, Picture, Quality};
use crate::state::made::Made;
use crate::state::materials::item::Item;
use crate::state::materials::{self as materials_page, texture};
use crate::state::studio::asset::Asset;
use crate::state::studio::prepare::Kind;
use crate::state::workflow::Templates;
use crate::state::{Effect, Message, State};
use crate::view;

pub const NOW: i64 = 1_766_430_000;
const WINDOW: Size = Size::new(1440.0, 900.0);

pub struct Ui {
    pub state: State,
    /// Holds real files, which are then shown instead of generated pictures.
    pub folder: Option<tempfile::TempDir>,
}

impl Ui {
    /// Before the backend has sent anything.
    pub fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let catalog = Catalog::load(&root.join("catalog.toml")).unwrap();
        let paths = ProjectPaths::new("/home/me/localpipe");
        let templates = Templates::load(&root.join("workflows")).unwrap();
        let presets = Preset::load_all(&root.join("presets.toml"));
        let mut state = State::new(paths, catalog, templates, presets);
        state.now = NOW;
        Self { state, folder: None }
    }

    pub fn with(engine: EngineState, image_model: ModelState, jobs: Vec<Job>) -> Self {
        let mut ui = Self::new();
        let mut models: Vec<_> =
            ui.state.catalog.models.iter().map(|m| (m.id.clone(), ModelState::Missing)).collect();
        models[0].1 = image_model;
        ui.event(Event::Snapshot(Box::new(snapshot(engine, models, jobs, Vec::new()))));
        ui
    }

    /// Every model of the catalogue and some add-ons are installed.
    pub fn complete(jobs: Vec<Job>) -> Self {
        let mut ui = Self::new();
        let models = ui.state.catalog.models.iter();
        let models = models.map(|m| (m.id.clone(), ModelState::Installed)).collect();
        let snapshot = snapshot(EngineState::Ready, models, jobs, addons());
        ui.event(Event::Snapshot(Box::new(snapshot)));
        ui
    }

    /// The usual situation: everything is installed and running.
    pub fn ready(jobs: Vec<Job>) -> Self {
        Self::with(EngineState::Ready, ModelState::Installed, jobs)
    }

    pub fn event(&mut self, event: Event) -> Vec<Effect> {
        self.send(Message::Backend(vec![event]))
    }

    /// Image effects are answered with generated pictures, all others are returned.
    pub fn send(&mut self, message: Message) -> Vec<Effect> {
        let mut rest = Vec::new();
        for effect in self.state.update(message) {
            let answer = match effect {
                Effect::LoadImage(key) => {
                    let picture = self.answer(&key);
                    Message::ImageLoaded(key, Some(picture))
                }
                Effect::Send(Command::LoadOnlineImage(url)) => {
                    let picture = invented(&url);
                    Message::ImageLoaded(Key::Web(url), Some(picture))
                }
                Effect::LoadSolid(solid) if self.folder.is_some() => {
                    let loaded = crate::effects::surface::load(&solid);
                    Message::Materials(materials_page::Message::Loaded(solid, loaded))
                }
                other => {
                    rest.push(other);
                    continue;
                }
            };
            rest.extend(self.send(answer));
        }
        rest
    }

    fn answer(&self, key: &Key) -> Picture {
        if self.folder.is_some()
            && let Ok(image) = crate::effects::read(key)
        {
            return Picture { handle: to_handle(image), _allocation: None };
        }
        let (path, quality) = match key {
            Key::Ball { surface, .. } => (&surface.base_color, Quality::Thumbnail),
            Key::Repeated { file, .. } => (file, Quality::Full),
            Key::File(path, quality) => (path, *quality),
            Key::Cover { model, .. } => (model, Quality::Thumbnail),
            Key::Web(_) => panic!("{key:?} is not a file"),
        };
        let side = if quality == Quality::Full { 1024 } else { 200 };
        let file = path.strip_prefix(self.state.paths.library()).unwrap_or(path);
        if let Some(picture) = example_picture(&file.to_string_lossy(), side) {
            return Picture { handle: to_handle(picture.into()), _allocation: None };
        }
        let mut jobs = self.state.jobs.iter();
        let made = |job: &&Job| job.outputs.iter().any(|file| self.state.absolute(file) == *path);
        match jobs.find(made) {
            Some(job) if Item::of(job).is_some() => {
                let texture = crate::demo::texture(texture::Kind::of_job(job), job.id as u32);
                Picture { handle: to_handle(texture.into()), _allocation: None }
            }
            Some(job) if Asset::of(job).is_some() => {
                let side = if quality == Quality::Full { 1024 } else { 256 };
                let kind = Kind::of_preset(job.spec.preset.as_deref());
                let thing = Thing::new(kind, object_seed(&self.state, job));
                let image = cut_out(&thing.picture(side, side, 0.0));
                Picture { handle: to_handle(image.into()), _allocation: None }
            }
            Some(job) if job.spec.training.is_some() => {
                let training = job.spec.training.and_then(|id| self.state.training.get(id));
                let picture = test_picture(training.unwrap(), job, side);
                Picture { handle: to_handle(picture.into()), _allocation: None }
            }
            Some(job) => picture(job, quality, 0.0),
            None => invented(&path.to_string_lossy()),
        }
    }

    pub fn simulator(&self, size: Size) -> Simulator<'_, Message> {
        static SOFTWARE_RENDERER: Once = Once::new();
        SOFTWARE_RENDERER.call_once(|| {
            if std::env::var_os("ICED_TEST_BACKEND").is_none() {
                // SAFETY: runs once, before any renderer exists. No other code here changes it.
                unsafe { std::env::set_var("ICED_TEST_BACKEND", "tiny-skia") }
            }
        });
        Simulator::with_size(crate::settings(), size, view::root(&self.state))
    }

    /// Tells the lists how much room they have in a window of this size, like the first frame does.
    pub fn settle(&mut self, size: Size) {
        for _ in 0..2 {
            let mut simulator = self.simulator(size);
            let frame = window::Event::RedrawRequested(Instant::now());
            let _ = simulator.simulate([iced::Event::Window(frame)]);
            let messages: Vec<Message> = simulator.into_messages().collect();
            messages.into_iter().for_each(|message| drop(self.send(message)));
        }
    }

    fn interact(&mut self, act: impl FnOnce(&mut Simulator<'_, Message>)) -> Vec<Effect> {
        let mut simulator = self.simulator(WINDOW);
        act(&mut simulator);
        let messages: Vec<Message> = simulator.into_messages().collect();
        messages.into_iter().flat_map(|message| self.send(message)).collect()
    }

    /// Clicks the element that shows exactly `text`.
    pub fn click(&mut self, text: &str) -> Vec<Effect> {
        self.interact(|ui| {
            ui.click(text).unwrap_or_else(|error| panic!("{text}: {error}"));
        })
    }

    pub fn shows(&self, text: &str) -> bool {
        let text = text.to_owned();
        let find = move |candidate: Candidate<'_>| match candidate {
            Candidate::Text { content, .. } if content.contains(&text) => Some(()),
            _ => None,
        };
        self.simulator(WINDOW).find(find).is_ok()
    }

    pub fn write_prompt(&mut self, text: &'static str) {
        self.send(Message::Create(crate::state::create::Message::Example(text)));
    }
}

pub fn commands(effects: Vec<Effect>) -> Vec<Command> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send(command) => Some(command),
            _ => None,
        })
        .collect()
}

pub fn enqueued(effects: Vec<Effect>) -> Vec<JobSpec> {
    commands(effects)
        .into_iter()
        .filter_map(|command| match command {
            Command::Enqueue(spec) => Some(spec),
            _ => None,
        })
        .collect()
}

pub fn spec(prompt: &str, size: (u32, u32), seed: i64) -> JobSpec {
    use iced::widget::text_editor::Content;
    let form = crate::state::create::Create {
        prompt: Content::with_text(prompt),
        size,
        seed: seed.to_string(),
        ..Default::default()
    };
    form.specs(Known { presets: &[], addons: &[] }).unwrap().remove(0)
}

fn snapshot(
    engine: EngineState,
    models: Vec<(String, ModelState)>,
    jobs: Vec<Job>,
    addons: Vec<Addon>,
) -> Snapshot {
    let vram = (engine == EngineState::Ready)
        .then_some(VramUsage { used: 11_400_000_000, total: 16 << 30 });
    let (setup, settings) = (SetupState::Idle, Settings::default());
    let hosts = shop::hosts();
    Snapshot {
        engine,
        setup,
        jobs,
        models,
        settings,
        vram,
        addons,
        hosts,
        trainings: vec![],
        tools: true,
    }
}

pub fn addons() -> Vec<Addon> {
    let mut addons = shop::installed();
    for addon in addons.iter_mut().filter(|addon| addon.family.is_some()) {
        addon.preview =
            Some(format!("/home/me/localpipe/models/previews/{}.jpg", addon.name).into());
    }
    addons
}

/// The seed of the picture that the 3D object was made from.
pub fn object_seed(state: &State, job: &Job) -> u32 {
    let input = Asset::of(job).map_or("", |asset| asset.input());
    let maker = state.jobs.maker(Path::new(input));
    match maker {
        Some(maker) if Asset::of(maker).is_some() => object_seed(state, maker),
        Some(maker) => Made::of(maker).map_or(1, |made| made.seed() as u32),
        None => 1,
    }
}

/// Some landscape that is always the same for this name.
fn invented(name: &str) -> Picture {
    let seed = name.bytes().fold(7_u32, |hash, byte| hash.wrapping_mul(31) ^ u32::from(byte));
    Picture { handle: to_handle(scene(seed, 224, 288, 0.0).into()), _allocation: None }
}

pub fn job(id: JobId, status: JobStatus, spec: JobSpec) -> Job {
    let started = status != JobStatus::Queued;
    let finished = status.is_finished();
    Job {
        id,
        spec,
        status,
        created_at: NOW - 100,
        started_at: started.then_some(NOW - 12),
        finished_at: finished.then_some(NOW - id % 5),
        error: None,
        outputs: (status == JobStatus::Succeeded)
            .then(|| format!("images/{id}.png").into())
            .into_iter()
            .collect(),
        favourite: false,
        in_queue: true,
    }
}

pub fn failed(id: JobId, kind: ErrorKind, spec: JobSpec) -> Job {
    let message = match kind {
        ErrorKind::OutOfMemory if spec.workflow.starts_with("image_to_3d") => {
            "The graphics card ran out of memory. Close other programs that use it, such as \
             games, and try again. If that does not help, make a draft instead, which needs less \
             memory."
        }
        ErrorKind::OutOfMemory => {
            "The graphics card ran out of memory. Close other programs that use it, or try again \
             with less memory, which is slower."
        }
        _ => "The engine stopped while it was working on this image. Try again.",
    };
    let detail = "torch.OutOfMemoryError: HIP out of memory. Tried to allocate 1.50 GiB.\n  File \
                  \"comfy/ldm/lumina/model.py\", line 512, in forward\n    x = layer(x, mask)";
    let error = JobError { kind, message: message.into(), detail: Some(detail.into()) };
    Job { error: Some(error), ..job(id, JobStatus::Failed, spec) }
}

pub fn picture(job: &Job, quality: Quality, noise: f32) -> Picture {
    let made = Made::of(job).unwrap();
    let (width, height) = made.size();
    let divisor = if quality == Quality::Full { 1 } else { 5 };
    let (seed, width, height) = (made.seed() as u32, width / divisor, height / divisor);
    let image = match Kind::of_preset(job.spec.preset.as_deref()) {
        Some(kind) => Thing::new(Some(kind), seed).picture(width, height, noise),
        None => scene(seed, width, height, noise),
    };
    Picture { handle: to_handle(image.into()), _allocation: None }
}
