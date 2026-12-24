//! Everything the UI knows, and how it changes. Nothing here needs a window or a renderer:
//! [`State::update`] returns [`Effect`]s for `effects` to carry out.

pub mod actions;
pub mod addons;
pub mod compare;
pub mod create;
pub mod export;
pub mod grid;
pub mod hosts;
pub mod images;
pub mod jobs;
pub mod library;
pub mod made;
pub mod mask;
pub mod materials;
pub mod number;
pub mod online;
pub mod remote_agents;
pub mod studio;
pub mod training;
pub mod workflow;
pub mod zoom;

pub mod load;
mod perform;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::keyboard::Modifiers;
use image::GrayImage;
use lp_core::api::{
    Command, EngineState, Event, ModelState, NoticeLevel, Progress, SetupState, Snapshot, VramUsage,
};
use lp_core::online::CATALOG_HOST;
use lp_core::{
    AddonKind, Catalog, Family, Job, JobId, JobStatus, Model, Preset, ProjectPaths, Settings,
    TrainingId,
};

use actions::On;
use addons::Addons;
use compare::Compare;
use create::{Blocked, Create, Known, Shown, Source};
use export::Exports;
use hosts::Hosts;
use images::{Images, Key, Picture};
use jobs::Jobs;
use library::Library;
use made::{Made, file_of};
use materials::Materials;
use materials::item::{Item, Surface};
use studio::Studio;
use studio::asset::Asset;
use studio::skeleton::Loaded;
use training::Trainings;
use workflow::{Base, Templates};
use zoom::Zoom;

const LOG_LINES: usize = 500;
/// Longer lists would make every frame slower without helping anyone.
pub const LISTED_JOBS: usize = 100;
pub const RECENT_RESULTS: usize = 40;
/// Pictures offered in the menu for a starting picture.
pub const OFFERED_RESULTS: usize = 8;
const INFO_SECONDS: i64 = 8;
/// Warnings explain something, so they need time to be read.
const WARNING_SECONDS: i64 = 30;
const MAX_NOTICES: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Create,
    /// Makes 3D models.
    Studio,
    /// Makes materials and building pieces.
    Materials,
    Library,
    Addons,
    Models,
    Settings,
}

impl Page {
    /// Navigation order, which is also the order of the Ctrl+number shortcuts.
    pub const ALL: [Self; 7] = [
        Self::Create,
        Self::Studio,
        Self::Materials,
        Self::Library,
        Self::Addons,
        Self::Models,
        Self::Settings,
    ];
}

/// What fills the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Connecting,
    /// First run: installs the engine.
    Setup,
    /// First run: offers the models that Create needs.
    FirstModels,
    Main,
    Fatal(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    DeleteModel(String),
    DeleteResults(Vec<JobId>),
    DeleteAddon(addons::Id),
    DeleteTraining(TrainingId),
    /// Every picture of the open training has a description already.
    DescribeAgain,
    /// Which LoRA these pictures of the library are for.
    ForTraining(Vec<JobId>),
    RemoveHost(String),
    /// An action needs models that are not installed. Holds the workflow.
    NeedsModels(&'static str),
    /// There is an earlier export in this folder.
    ReplaceExport(PathBuf),
    /// Installing the missing tools stops the engine.
    RunSetup,
    StopEngine,
    RestartEngine,
    EngineFailure,
}

/// A small list or panel that belongs to a button. Only one is open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Model,
    Preset,
    /// The image model for the first step to a 3D model.
    StudioModel,
    Shading,
    /// One map of a material alone.
    Map,
    Side,
    Light,
    /// Choosing the starting picture with this index.
    Picture(usize),
    Lora,
    Sampler,
    Scheduler,
    /// More actions for a picture.
    More,
    LibraryModel,
    ImportAddon,
    AddonFamily,
    OnlineFamily,
    OnlineSort,
    OnlineHost,
    OnlineVersion,
    /// Which run of a training is compared.
    TrainingRun,
}

/// Keys whose meaning depends on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Left,
    Right,
    Up,
    Down,
    Delete,
    SelectAll,
    Undo,
    Redo,
    Smaller,
    Larger,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    /// Turns a 3D model by steps to the right and down.
    Turn(i8, i8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub level: NoticeLevel,
    pub text: String,
    /// Errors stay until they are closed.
    expires: Option<i64>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Backend(Vec<Event>),
    BackendClosed,
    /// Unix seconds.
    Tick(i64),
    Modifiers(Modifiers),
    Press(Press),

    Go(Page),
    OpenMenu(Menu),
    CloseMenu,
    /// Closes the menu and continues with the message of the chosen entry.
    Choose(Box<Message>),

    Create(create::Message),
    Generate,
    PickPicture(usize),
    PicturePath(String),
    ImportPath(usize),
    /// Prepares any picture file as the starting picture with this index.
    Import(usize, PathBuf),
    Imported(usize, Result<Source, String>),
    /// Takes the picture of an earlier job.
    TakeResult(usize, JobId),
    Measured(String, Option<(u32, u32)>),
    Dropped(PathBuf),
    Mask(mask::Message),
    MaskSaved(u64, Result<PathBuf, String>),
    MaskLoaded(String, Option<Arc<GrayImage>>),
    Zoom(Zoom),
    ZoomStep(bool),
    ZoomFit,

    Studio(studio::Message),
    /// Leads to the 3D page with this model or cut-out.
    OpenIn3d(JobId),
    Materials(materials::Message),
    /// Leads to the Materials page with the result of this job.
    OpenInMaterials(JobId),
    Training(training::Message),
    /// Teaches a LoRA with these pictures of the library.
    UseForTraining(Vec<JobId>),
    Export(export::Message),
    /// Installs the tools for 3D models and materials.
    RunSetup,
    OpenFolder(PathBuf),

    Act(On),
    ShowResult(JobId),
    /// Shows a picture in the library, for example where another one came from.
    Locate(JobId),
    Compare(compare::Message),
    Library(library::Message),
    DeleteSelected,
    FavouriteSelected(bool),

    Addons(addons::Message),
    PickAddon(AddonKind),
    ImportAddon(AddonKind, PathBuf),
    /// Opens the LoRAs page with a search for add-ons of this kind.
    FindOnline(AddonKind),
    DownloadOpen,

    Hosts(hosts::Message),
    ToggleHost(String),
    /// Leads to the key field of a host and back once a key is saved.
    EnterKey(String),
    OpenPage(String),

    /// For buttons that map directly to a backend command.
    Send(Command),
    StopEngine,
    RestartEngine,
    DownloadMissing,

    RemoteAgents(remote_agents::Message),

    /// While a control is being dragged: shown, but not saved yet.
    EditSettings(Settings),
    SaveSettings(Settings),
    CommitSettings,

    Open(Dialog),
    /// Carries out what the open dialog asks about.
    Confirm,
    CloseDialog,
    Escape,

    ToggleQueue,
    ToggleDetail(JobId),
    ToggleSetupLog,
    FinishFirstRun,
    CloseToast(u64),
    Copy(String),
    MoveFocus {
        backwards: bool,
    },

    ImageLoaded(Key, Option<Picture>),
    PreviewDecoded(JobId, Option<Picture>),

    /// Something the UI itself tried to do did not work.
    Problem(String),
    CloseRequested,
    CloseNow,
}

/// Parts of the window that effects refer to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The safe choice of a dialog, so that Enter answers with it.
    Dialog,
    Menu,
    /// The button that opened a menu.
    MenuButton(Menu),
    KeyField,
}

/// Lists that can be scrolled from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    Library,
    Addons,
    Online,
    Steps,
    MaterialSteps,
    TrainingSteps,
    TrainingPictures,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Send(Command),
    LoadImage(Key),
    DecodePreview(JobId, Arc<[u8]>),
    DecodeWeb(String, Arc<[u8]>),
    PickPicture(usize),
    PickAddon(AddonKind),
    Import(usize, PathBuf),
    /// Chooses a picture for a 3D model.
    PickObject,
    /// Like `Import`, but keeps a transparent background.
    ImportObject(PathBuf),
    /// Finds out whether a picture can become a 3D model.
    Inspect(String),
    LoadModel(PathBuf),
    /// Looks for the joints of a character.
    GuessJoints(Loaded),
    /// Chooses a photo of a surface.
    PickPhoto,
    ImportPhoto(PathBuf),
    LoadSolid(materials::Solid),
    DeleteCover(PathBuf),
    /// Chooses several pictures to learn from.
    PickTrainingPictures,
    /// Copies pictures into the library, for this visit of a training.
    ImportForTraining(u64, Vec<PathBuf>),
    /// Saves the open training soon, unless there is another change until then.
    SaveTrainingLater(u64),
    /// Something that took long is done.
    RequestAttention,
    /// Chooses where exports go, starting in this folder.
    PickFolder(Option<PathBuf>),
    /// Chooses the folder for agents on other computers, starting in this one.
    PickAgentsFolder(Option<PathBuf>),
    Measure(String),
    SaveMask(u64, mask::Snapshot),
    LoadMask(String),
    OpenFolder(PathBuf),
    OpenPage(String),
    Copy(String),
    MoveFocus {
        backwards: bool,
    },
    Focus(Target),
    ScrollTo(List, f32),
    /// Ends the app if the backend takes too long to stop.
    StartExitTimer,
    Exit,
}

pub struct State {
    pub paths: ProjectPaths,
    pub catalog: Catalog,
    pub templates: Templates,
    pub presets: Vec<Preset>,

    pub screen: Screen,
    pub page: Page,
    pub menu: Option<Menu>,
    /// Whether the keyboard has moved into the open menu.
    in_menu: bool,
    pub dialog: Option<Dialog>,
    pub toasts: Vec<Toast>,
    next_toast: u64,
    pub closing: bool,
    pub now: i64,
    modifiers: Modifiers,

    pub engine: EngineState,
    pub vram: Option<VramUsage>,
    pub setup: SetupState,
    /// Every step seen so far; the last one is running.
    pub setup_steps: Vec<String>,
    pub setup_log: VecDeque<String>,
    pub setup_log_open: bool,

    pub jobs: Jobs,
    /// Of every running job.
    pub progress: HashMap<JobId, Progress>,
    pub queue_open: bool,
    /// Jobs whose technical error detail is unfolded.
    pub details: HashSet<JobId>,

    pub models: Vec<(String, ModelState)>,
    /// Whether the tools for 3D models are installed.
    pub tools: bool,
    pub settings: Settings,
    /// Settings the running engine was started with.
    engine_settings: Settings,

    pub create: Create,
    pub studio: Studio,
    pub materials: Materials,
    pub training: Trainings,
    pub exports: Exports,
    /// The path that is being typed for a starting picture.
    pub picture_path: String,
    /// Zoom of the result on the canvas, and which job it belongs to.
    pub zoom: Zoom,
    zoomed_job: Option<JobId>,
    pub compare: Option<Compare>,
    pub library: Library,
    pub addons: Addons,
    pub hosts: Hosts,
    pub remote_agents: remote_agents::Form,
    /// Where to go back to after a key was entered.
    key_wanted_on: Option<Page>,

    pub images: Images,
    /// The newest preview and the job it belongs to.
    pub preview: Option<(JobId, Picture)>,
    decoding_preview: bool,
    next_preview: Option<(JobId, Arc<[u8]>)>,
}

impl State {
    pub fn new(
        paths: ProjectPaths,
        catalog: Catalog,
        templates: Templates,
        presets: lp_core::Result<Vec<Preset>>,
    ) -> Self {
        let mut state = Self {
            paths,
            catalog,
            templates,
            presets: Vec::new(),
            screen: Screen::Connecting,
            page: Page::Create,
            menu: None,
            in_menu: false,
            dialog: None,
            toasts: Vec::new(),
            next_toast: 0,
            closing: false,
            now: 0,
            modifiers: Modifiers::empty(),
            engine: EngineState::Stopped,
            vram: None,
            setup: SetupState::Idle,
            setup_steps: Vec::new(),
            setup_log: VecDeque::new(),
            setup_log_open: false,
            jobs: Jobs::default(),
            progress: HashMap::new(),
            queue_open: false,
            details: HashSet::new(),
            models: Vec::new(),
            tools: false,
            settings: Settings::default(),
            engine_settings: Settings::default(),
            create: Create::default(),
            studio: Studio::default(),
            materials: Materials::default(),
            training: Trainings::default(),
            exports: Exports::default(),
            picture_path: String::new(),
            zoom: Zoom::default(),
            zoomed_job: None,
            compare: None,
            library: Library::default(),
            addons: Addons::default(),
            hosts: Hosts::default(),
            remote_agents: remote_agents::Form::default(),
            key_wanted_on: None,
            images: Images::default(),
            preview: None,
            decoding_preview: false,
            next_preview: None,
        };
        match presets {
            Ok(presets) => state.presets = presets,
            Err(error) => state.notify(
                NoticeLevel::Error,
                format!("Presets are not available until presets.toml is repaired. {error}"),
            ),
        }
        state
    }

    pub fn update(&mut self, message: Message) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.handle(message, &mut effects);

        if !self.decoding_preview
            && let Some((job, bytes)) = self.next_preview.take()
        {
            self.decoding_preview = true;
            effects.push(Effect::DecodePreview(job, bytes));
        }
        let shown = self.shown_job().map(|job| job.id);
        if shown != self.zoomed_job {
            (self.zoomed_job, self.zoom) = (shown, Zoom::default());
        }
        self.see_training();
        effects.extend(self.load_models());
        effects.extend(self.guess_joints());
        effects.extend(self.load_solids());
        effects.extend(self.load_images());
        effects
    }

    fn handle(&mut self, message: Message, effects: &mut Vec<Effect>) {
        match message {
            Message::Backend(events) => {
                let mut jobs_changed = false;
                for event in events {
                    jobs_changed |=
                        matches!(event, Event::Job(_) | Event::JobRemoved(_) | Event::Snapshot(_));
                    self.apply(event, effects);
                }
                if jobs_changed {
                    self.library.refresh(&self.jobs);
                }
            }
            Message::BackendClosed if self.closing => effects.push(Effect::Exit),
            Message::BackendClosed if matches!(self.screen, Screen::Fatal(_)) => {}
            Message::BackendClosed => {
                self.screen = Screen::Fatal(
                    "The part of localpipe that runs the engine stopped unexpectedly. \
                     Close localpipe and start it again. Your images are safe."
                        .into(),
                );
            }
            Message::Tick(now) => {
                self.now = now;
                self.toasts.retain(|toast| toast.expires.is_none_or(|at| now < at));
            }
            Message::Modifiers(modifiers) => self.modifiers = modifiers,
            Message::Press(press) => self.press(press, effects),

            Message::Go(page) => {
                if self.screen == Screen::Main && self.dialog.is_none() {
                    self.go(page, effects);
                }
            }
            Message::OpenMenu(menu) => {
                self.in_menu = false;
                self.menu = if self.menu == Some(menu) { None } else { Some(menu) };
                self.picture_path.clear();
            }
            Message::CloseMenu => self.menu = None,
            Message::Choose(message) => {
                self.leave_menu(effects);
                self.handle(*message, effects);
            }

            Message::Create(message) => {
                let known = Known { presets: &self.presets, addons: &self.addons.list };
                self.create.update(message, known);
            }
            Message::Generate => self.generate(effects),
            Message::PickPicture(index) => effects.push(Effect::PickPicture(index)),
            Message::PicturePath(path) => self.picture_path = path,
            Message::ImportPath(index) => {
                if let Some(path) = self.typed_path() {
                    self.menu = None;
                    self.import(index, path, effects);
                }
            }
            Message::Import(index, path) => self.import(index, path, effects),
            Message::Imported(index, result) => {
                self.create.importing = None;
                match result {
                    Ok(source) => self.create.set_source(index, source),
                    Err(problem) => self.notify(NoticeLevel::Error, problem),
                }
            }
            Message::TakeResult(index, job) => {
                if let Some(source) = self.jobs.get(job).and_then(result_source) {
                    self.create.set_source(index, source);
                }
            }
            Message::Measured(path, size) => {
                self.materials.form.measured(&path, size);
                self.create.measured(&path, size);
            }
            Message::Dropped(path) => self.dropped(path, effects),
            Message::Mask(message) => {
                if let Some(mask) = &mut self.create.mask {
                    mask.update(message);
                }
            }
            Message::MaskSaved(revision, result) => self.mask_saved(revision, result, effects),
            Message::MaskLoaded(file, image) => self.create.mask_loaded(&file, image.as_deref()),
            Message::Zoom(zoom) => self.zoom = zoom,
            Message::ZoomStep(inwards) => self.zoom = self.zoom.stepped(inwards),
            Message::ZoomFit => self.zoom = Zoom::default(),

            Message::Studio(message) => self.update_studio(message, effects),
            Message::OpenIn3d(id) => {
                self.go(Page::Studio, effects);
                self.open_in_studio(id, effects);
            }
            Message::Materials(message) => self.update_materials(message, effects),
            Message::OpenInMaterials(id) => {
                self.go(Page::Materials, effects);
                self.open_in_materials(id, effects);
            }
            Message::Training(message) => self.update_training(message, effects),
            Message::UseForTraining(jobs) => self.use_for_training(&jobs, effects),
            Message::Export(message) => self.update_exports(message, effects),
            Message::RunSetup => {
                self.setup_steps.clear();
                self.setup_log.clear();
                self.ask_if_busy(Dialog::RunSetup, Command::RunSetup, effects);
            }

            Message::Act(on) => self.act(on, effects),
            Message::ShowResult(id) => {
                self.create.shown = Shown::Job(id);
                self.go(Page::Create, effects);
            }
            Message::Locate(id) => self.locate(id, effects),
            Message::Compare(compare::Message::Close) => self.compare = None,
            Message::Compare(message) => {
                if let Some(compare) = &mut self.compare {
                    compare.update(message);
                }
            }
            Message::Library(message) => {
                if self.library.update(message, self.modifiers, &self.jobs) {
                    effects.push(Effect::ScrollTo(List::Library, 0.0));
                }
            }
            Message::DeleteSelected => {
                if !self.library.selected.is_empty() {
                    self.ask(Dialog::DeleteResults(self.library.selected.clone()), effects);
                }
            }
            Message::FavouriteSelected(favourite) => {
                let selected = self.library.selected.iter().filter_map(|id| self.jobs.get(*id));
                let changed = selected.filter(|job| job.favourite != favourite);
                effects.extend(
                    changed
                        .map(|job| Effect::Send(Command::SetFavourite { job: job.id, favourite })),
                );
            }

            Message::Addons(message) => self.update_addons(message, effects),
            Message::PickAddon(kind) => effects.push(Effect::PickAddon(kind)),
            Message::ImportAddon(kind, source) => self.import_addon(kind, source, effects),
            Message::FindOnline(kind) => {
                self.go(Page::Addons, effects);
                self.update_addons(addons::Message::Tab(addons::Tab::Online), effects);
                self.update_addons(addons::Message::Online(online::Message::Kind(kind)), effects);
            }
            Message::DownloadOpen => {
                if let Some((model, version)) = self.addons.online.open()
                    && (!version.paid || self.hosts.has_key(&model.host))
                {
                    let (model, version) = (Box::new(model.clone()), version.id);
                    effects.push(Effect::Send(Command::DownloadAddon { model, version }));
                }
            }

            Message::Hosts(message) => {
                let saved = matches!(message, hosts::Message::SaveKey);
                if let Some(command) = self.hosts.update(message) {
                    effects.push(Effect::Send(command));
                    if saved && let Some(page) = self.key_wanted_on.take() {
                        self.go(page, effects);
                    }
                }
            }
            Message::ToggleHost(host) => {
                let mut settings = self.settings.clone();
                if let Some(setting) = settings.hosts.iter_mut().find(|h| h.host == host) {
                    setting.enabled = !setting.enabled;
                    if let Some(info) = self.hosts.list.iter_mut().find(|h| h.host == host) {
                        info.enabled = setting.enabled;
                    }
                    self.settings = settings;
                    effects.push(Effect::Send(Command::UpdateSettings(self.settings.clone())));
                }
            }
            Message::EnterKey(host) => {
                let from = self.page;
                self.dialog = None;
                self.go(Page::Settings, effects);
                self.key_wanted_on = Some(from);
                self.hosts.update(hosts::Message::EditKey(Some(host)));
                effects.push(Effect::Focus(Target::KeyField));
            }
            Message::OpenFolder(folder) => effects.push(Effect::OpenFolder(folder)),
            Message::OpenPage(url) => effects.push(Effect::OpenPage(url)),

            Message::Send(command) => {
                match &command {
                    Command::RunSetup => {
                        self.setup_steps.clear();
                        self.setup_log.clear();
                    }
                    // The user wants to see the new attempt. Those of trainings are not shown there.
                    Command::Retry { job, .. } => {
                        let job = self.jobs.get(*job);
                        if job.is_none_or(|job| job.spec.training.is_none()) {
                            self.create.shown = Shown::Latest;
                        }
                    }
                    _ => {}
                }
                effects.push(Effect::Send(command));
            }
            Message::StopEngine => {
                self.ask_if_busy(Dialog::StopEngine, Command::StopEngine, effects);
            }
            Message::RestartEngine => {
                self.ask_if_busy(Dialog::RestartEngine, Command::RestartEngine, effects);
            }
            Message::DownloadMissing => {
                let needed = self.needed_here();
                self.download(&needed, effects);
            }

            Message::RemoteAgents(message) => self.update_remote_agents(message, effects),
            Message::EditSettings(settings) => self.settings = settings.sanitized(),
            Message::SaveSettings(settings) => {
                self.settings = settings.sanitized();
                effects.push(Effect::Send(Command::UpdateSettings(self.settings.clone())));
            }
            Message::CommitSettings => {
                effects.push(Effect::Send(Command::UpdateSettings(self.settings.clone())));
            }

            Message::Open(dialog) => self.ask(dialog, effects),
            Message::Confirm => self.confirm(effects),
            Message::CloseDialog => self.dialog = None,
            Message::Escape => self.escape(effects),

            Message::ToggleQueue => self.queue_open = !self.queue_open,
            Message::ToggleDetail(id) => {
                if !self.details.remove(&id) {
                    self.details.insert(id);
                }
            }
            Message::ToggleSetupLog => self.setup_log_open = !self.setup_log_open,
            Message::FinishFirstRun => self.screen = Screen::Main,
            Message::CloseToast(id) => self.toasts.retain(|toast| toast.id != id),
            Message::Copy(text) => effects.push(Effect::Copy(text)),
            Message::MoveFocus { backwards } => self.move_focus(backwards, effects),

            Message::ImageLoaded(key, picture) => self.images.loaded(&key, picture),
            Message::PreviewDecoded(job, picture) => {
                self.decoding_preview = false;
                if let Some(picture) = picture
                    && self.jobs.get(job).is_some_and(|j| j.status == JobStatus::Running)
                {
                    self.preview = Some((job, picture));
                }
            }

            Message::Problem(text) => self.notify(NoticeLevel::Error, text),
            Message::CloseRequested if self.closing => effects.push(Effect::Exit),
            Message::CloseRequested => {
                // While the backend still listens.
                self.save_training(effects);
                self.closing = true;
                (self.dialog, self.menu) = (None, None);
                if matches!(self.screen, Screen::Fatal(_)) {
                    effects.push(Effect::Exit);
                } else {
                    effects.extend([Effect::Send(Command::Shutdown), Effect::StartExitTimer]);
                }
            }
            Message::CloseNow => effects.push(Effect::Exit),
        }
    }

    fn apply(&mut self, event: Event, effects: &mut Vec<Effect>) {
        match event {
            Event::Snapshot(snapshot) => {
                let mut snapshot = *snapshot;
                self.restore_trainings(std::mem::take(&mut snapshot.trainings));
                self.restore(snapshot);
                self.restore_exports();
                self.restore_studio(effects);
                self.restore_materials(effects);
            }
            Event::Engine(engine) => self.set_engine(engine),
            Event::Setup(setup) => {
                match &setup {
                    SetupState::Running { step } if self.setup_steps.last() != Some(step) => {
                        self.setup_steps.push(step.clone());
                    }
                    SetupState::Failed { .. } => self.setup_log_open = true,
                    _ => {}
                }
                self.setup = setup;
            }
            Event::SetupLog(line) => {
                if self.setup_log.len() == LOG_LINES {
                    self.setup_log.pop_front();
                }
                self.setup_log.push_back(line);
            }
            Event::Job(job) => {
                if job.status != JobStatus::Running {
                    self.progress.remove(&job.id);
                    // A finished job keeps its last preview until the full image is loaded.
                    let stale =
                        |(id, _): &(JobId, _)| *id == job.id && job.status != JobStatus::Succeeded;
                    if self.preview.as_ref().is_some_and(stale) {
                        self.preview = None;
                    }
                }
                let id = job.id;
                let succeeded = |job: &Job| job.status == JobStatus::Succeeded;
                let known = self.jobs.get(id);
                let added = known.is_none();
                let before = known.map(|job| job.status);
                let finished = succeeded(&job) && !known.is_some_and(succeeded);
                self.jobs.put(job);
                self.studio_job_changed(id, added, finished, effects);
                self.materials_job_changed(id, added, finished, effects);
                self.training_job_changed(id, before, effects);
            }
            Event::JobRemoved(id) => self.forget_job(id, effects),
            Event::Progress(progress) => {
                self.training_progress(&progress);
                self.progress.insert(progress.job, progress);
            }
            // Replaces a preview that is still waiting: only the newest one matters.
            Event::Preview { job, image } => self.next_preview = Some((job, image)),
            Event::Model { id, state } => {
                match self.models.iter_mut().find(|(known, _)| *known == id) {
                    Some((_, current)) => *current = state,
                    None => self.models.push((id, state)),
                }
                self.choose_editor();
            }
            Event::Vram(vram) => self.vram = Some(vram),
            Event::Settings(settings) => self.settings = settings,
            Event::Training(training) => self.training_changed(training, effects),
            Event::TrainingRemoved(id) => self.training_removed(id),
            Event::Addon(addon) => self.addons.put(addon),
            Event::AddonRemoved { kind, file } => self.addons.remove(&addons::Id { kind, file }),
            Event::AddonDownload { source, state: ModelState::Missing } => {
                self.addons.downloads.remove(&source);
            }
            Event::AddonDownload { source, state } => {
                self.addons.downloads.insert(source, state);
            }
            Event::Online { request, result } => {
                effects.extend(self.addons.online.answered(request, result).map(Effect::Send));
            }
            Event::OnlineImage { url, image: Some(bytes) } => {
                effects.push(Effect::DecodeWeb(url, bytes));
            }
            Event::OnlineImage { url, image: None } => self.images.loaded(&Key::Web(url), None),
            Event::Hosts(hosts) => self.hosts.list = hosts,
            Event::HostChecked { result, .. } => self.hosts.checked(result),
            Event::Tools(installed) => self.tools = installed,
            Event::Exported { job, profile, result } => {
                self.exported(job, profile, result, effects);
            }
            Event::Notice(notice) => {
                self.addons.import_ended();
                self.studio_refused();
                self.materials_refused();
                self.training.refused();
                self.notify(notice.level, notice.text);
            }
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        let Snapshot {
            engine,
            setup,
            jobs,
            models,
            settings,
            vram,
            addons,
            hosts,
            tools,
            trainings: _,
        } = snapshot;
        self.tools = tools;
        self.screen =
            if engine == EngineState::NotInstalled { Screen::Setup } else { Screen::Main };
        if let SetupState::Running { step } = &setup {
            self.setup_steps = vec![step.clone()];
        }
        self.engine = engine;
        self.setup = setup;
        self.jobs = Jobs::new(jobs);
        self.models = models;
        self.engine_settings = settings.clone();
        self.settings = settings;
        self.vram = vram;
        self.addons.list = addons;
        self.hosts.list = hosts;
        self.choose_editor();
    }

    fn set_engine(&mut self, engine: EngineState) {
        match &engine {
            EngineState::NotInstalled => self.screen = Screen::Setup,
            EngineState::Starting | EngineState::Restarting { .. } => {
                self.engine_settings = self.settings.clone();
            }
            EngineState::Stopped | EngineState::Failed { .. } => self.vram = None,
            _ => {}
        }
        self.engine = engine;
        if self.screen == Screen::Setup && self.engine != EngineState::NotInstalled {
            let complete = self.missing(self.first_models()).next().is_none();
            self.screen = if complete { Screen::Main } else { Screen::FirstModels };
        }
    }

    /// FLUX edits as well as Qwen in half the time, but not everyone can download it.
    fn choose_editor(&mut self) {
        let flux = self.is_ready(&Base::Flux);
        self.create.editor = if flux { Base::Flux } else { Base::Qwen };
    }

    pub fn cover_file(&self, job: &Job) -> Option<PathBuf> {
        made::cover_file(job, &self.paths)
    }

    fn forget_job(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        self.details.remove(&id);
        if self.create.shown == Shown::Job(id) {
            self.create.shown = Shown::Latest;
        }
        self.progress.remove(&id);
        self.training_forget(id);
        let Some(job) = self.jobs.remove(id) else { return };
        self.studio_forget(&job, effects);
        self.materials_forget(&job, effects);
        let Some(picture) = file_of(&job) else { return };
        let path = picture.to_string_lossy();
        if self.compare.as_ref().is_some_and(|c| c.before.path == path || c.after.path == path) {
            self.compare = None;
        }
        self.images.forget(&job.outputs.iter().map(|file| self.absolute(file)).collect());
        self.create.measured(&path, None);
    }

    fn notify(&mut self, level: NoticeLevel, text: String) {
        self.toasts.retain(|toast| toast.text != text);
        let expires = match level {
            NoticeLevel::Info => Some(self.now + INFO_SECONDS),
            NoticeLevel::Warning => Some(self.now + WARNING_SECONDS),
            NoticeLevel::Error => None,
        };
        self.toasts.push(Toast { id: self.next_toast, level, text, expires });
        self.next_toast += 1;
        if self.toasts.len() > MAX_NOTICES {
            self.toasts.remove(0);
        }
    }

    pub fn known(&self) -> Known<'_> {
        Known { presets: &self.presets, addons: &self.addons.list }
    }

    /// The jobs Generate would add, or why it cannot.
    pub fn specs(&self) -> Result<Vec<lp_core::JobSpec>, Blocked> {
        self.specs_of(&self.create)
    }

    fn specs_of(&self, form: &Create) -> Result<Vec<lp_core::JobSpec>, Blocked> {
        let base = form.base();
        if let Base::Checkpoint(file) = &base
            && !self.is_ready(&base)
            && self.catalog_checkpoint(file).is_none()
        {
            return Err(Blocked::CheckpointMissing);
        }
        let needed = self.needed_models(&base, form.workflow());
        if let Some((id, _)) = self.missing(&needed).next() {
            return Err(Blocked::ModelMissing(id.to_owned()));
        }
        form.specs(self.known())
    }

    /// Finished images, newest first.
    pub fn recent(&self) -> impl Iterator<Item = &Job> {
        self.jobs.results()
    }

    /// The job on the canvas.
    pub fn shown_job(&self) -> Option<&Job> {
        match self.create.shown {
            Shown::Mask => return None,
            Shown::Job(id) => {
                if let Some(job) = self.jobs.get(id) {
                    return Some(job);
                }
            }
            Shown::Latest => {}
        }
        // The list starts with running and waiting jobs, then the newest finished one.
        self.jobs.iter().find(|job| {
            Made::of(job).is_some()
                && !matches!(job.status, JobStatus::Cancelled | JobStatus::Interrupted)
        })
    }

    pub fn progress_of(&self, job: &Job) -> Option<&Progress> {
        self.progress.get(&job.id).filter(|_| job.status == JobStatus::Running)
    }

    /// Full path of a file in the library.
    pub fn absolute(&self, path: impl AsRef<Path>) -> PathBuf {
        self.paths.library().join(path)
    }

    /// The path that the user typed or pasted for a starting picture.
    fn typed_path(&self) -> Option<PathBuf> {
        let path = self.picture_path.trim().trim_matches(['"', '\'']);
        let path = path.strip_prefix("file://").unwrap_or(path);
        (!path.is_empty()).then(|| path.into())
    }

    /// The pictures of a job that made maps or a material.
    pub fn surface_of(&self, job: &Job) -> Option<Surface> {
        Surface::of(job, &self.paths.library())
    }

    /// Full path of the file that stands for the result of the job.
    pub fn output(&self, job: &Job) -> Option<PathBuf> {
        file_of(job).map(|file| self.absolute(file))
    }

    pub fn model(&self, id: &str) -> Option<&Model> {
        self.catalog.get(id)
    }

    pub fn model_state(&self, id: &str) -> &ModelState {
        self.models.iter().find(|(known, _)| known == id).map_or(&ModelState::Missing, |(_, s)| s)
    }

    /// Models that the first run offers.
    pub fn first_models(&self) -> &[String] {
        self.templates.models("text_to_image")
    }

    pub fn missing<'a>(
        &'a self,
        needed: &'a [String],
    ) -> impl Iterator<Item = (&'a str, &'a ModelState)> {
        let states = needed.iter().map(|id| (id.as_str(), self.model_state(id)));
        states.filter(|(_, state)| **state != ModelState::Installed)
    }

    /// Catalogue models that a workflow needs with this model.
    pub fn needed_models(&self, base: &Base, workflow: &str) -> Vec<String> {
        let mut needed = self.templates.models(workflow).to_vec();
        if let Base::Checkpoint(file) = base
            && let Some(model) = self.catalog_checkpoint(file)
        {
            needed.push(model.id.clone());
        }
        needed
    }

    /// The catalogue model that brings this checkpoint.
    fn catalog_checkpoint(&self, file: &str) -> Option<&Model> {
        let path = Path::new(AddonKind::Checkpoint.folder()).join(file);
        self.catalog.models.iter().find(|model| model.files.iter().any(|f| f.dest == path))
    }

    /// The catalogue entry of a model that makes images.
    pub fn base_model(&self, base: &Base) -> Option<&Model> {
        let workflow = match base {
            Base::ZImage => "text_to_image",
            Base::Qwen => "text_to_image_qwen",
            Base::Flux => "text_to_image_flux",
            Base::Checkpoint(file) => return self.catalog_checkpoint(file),
        };
        self.templates.models(workflow).first().and_then(|id| self.model(id))
    }

    pub fn is_ready(&self, base: &Base) -> bool {
        let installed = |model: &Model| *self.model_state(&model.id) == ModelState::Installed;
        match base {
            Base::Checkpoint(file) => {
                self.known().addon(AddonKind::Checkpoint, file).is_some()
                    || self.base_model(base).is_some_and(installed)
            }
            _ => self.base_model(base).is_some_and(installed),
        }
    }

    pub fn base_name<'a>(&'a self, base: &'a Base) -> &'a str {
        if let Base::Checkpoint(file) = base {
            if let Some(addon) = self.known().addon(AddonKind::Checkpoint, file) {
                return &addon.name;
            }
            if self.base_model(base).is_none() {
                let name = Path::new(file).file_stem().and_then(|name| name.to_str());
                return name.unwrap_or(file);
            }
        }
        self.base_model(base).map_or("Image model", |model| &model.name)
    }

    /// Every model that can be picked on the Create page, including ones to download.
    pub fn bases(&self) -> Vec<Base> {
        let mut bases = vec![Base::ZImage, Base::Qwen, Base::Flux];
        let is_sdxl = |family: &Option<Family>| family.as_ref().is_some_and(Family::is_sdxl);
        let checkpoints = self
            .addons
            .list
            .iter()
            .filter(|addon| addon.kind == AddonKind::Checkpoint && is_sdxl(&addon.family));
        bases.extend(checkpoints.map(|addon| Base::Checkpoint(addon.file.clone())));
        for model in self.catalog.models.iter().filter(|model| is_sdxl(&model.family)) {
            let folder = AddonKind::Checkpoint.folder();
            let files = model.files.iter().filter_map(|f| f.dest.strip_prefix(folder).ok());
            for file in files {
                let base = Base::Checkpoint(file.to_string_lossy().into_owned());
                if !bases.contains(&base) {
                    bases.push(base);
                }
            }
        }
        bases
    }

    /// Family of the model on the Create page, which LoRAs have to fit.
    pub fn current_family(&self) -> Family {
        self.known().family(&self.create.base())
    }

    /// The model can only be downloaded with a key, and there is none yet.
    pub fn lacks_key(&self, model: &Model) -> bool {
        model.gated && !self.hosts.has_key(CATALOG_HOST)
    }

    pub fn needs_restart(&self) -> bool {
        let running = matches!(
            self.engine,
            EngineState::Ready | EngineState::Starting | EngineState::Restarting { .. }
        );
        let (now, then) = (&self.settings, &self.engine_settings);
        running
            && (now.reserve_vram_gb != then.reserve_vram_gb
                || now.live_preview != then.live_preview)
    }

    /// True while something on screen counts seconds.
    pub fn needs_clock(&self) -> bool {
        self.jobs.running().next().is_some()
            || self.toasts.iter().any(|toast| toast.expires.is_some())
    }

    pub fn elapsed(&self, job: &Job) -> Option<i64> {
        Some(job.finished_at.unwrap_or(self.now) - job.started_at?)
    }
}

/// The picture of a finished job as a starting picture.
fn result_source(job: &Job) -> Option<Source> {
    let (width, height) = Made::of(job)?.size();
    let path = file_of(job)?.to_string_lossy().into_owned();
    Some(Source { path, size: create::Measured::Known(width, height) })
}

pub fn can_download(state: &ModelState) -> bool {
    matches!(state, ModelState::Missing | ModelState::Paused { .. } | ModelState::Failed { .. })
}

/// "1024 × 1024 · seed 42 · 8 steps"
pub fn summary(job: &Job) -> String {
    if let Some(made) = Made::of(job) {
        return made.summary();
    }
    if let Some(text) = training::summary(job) {
        return text;
    }
    let asset = Asset::of(job).map(|asset| asset.summary());
    asset.or_else(|| Item::of(job).map(|item| item.summary())).unwrap_or_default()
}
