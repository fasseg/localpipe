//! The event loop. Owns the database and all state; tasks report back through `inbox`.

mod addon_commands;
mod online_commands;
mod tool_commands;
pub mod training_commands;

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lp_core::agent::Answer;
use lp_core::api::{
    BackendLink, Command, EngineState, Event, Export, ModelState, Notice, NoticeLevel, Reply,
    SetupState, Snapshot,
};
use lp_core::online::CATALOG_HOST;
use lp_core::{
    Addon, Catalog, Dismissed, ExportProfile, HostSetting, Job, JobError, JobId, JobSpec,
    ProjectPaths, Settings, Store, Submitted, Training, TrainingId, asset,
};
use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::{AbortHandle, JoinHandle, JoinSet};
use tokio::time::{Instant, sleep_until};

use crate::Options;
use crate::addons::{self, Key, Scan};
use crate::client::Client;
use crate::download::{DownloadEvent, Downloader, Item, Request, resting_state};
use crate::errors;
use crate::gpu::Gpu;
use crate::hosts::{Host, Keys};
use crate::job::JobRunner;
use crate::outputs;
use crate::process::Log;
use crate::setup::{self, SetupEvent};
use crate::supervisor::{EngineEvent, Supervisor, clean_up_earlier_engine};
use crate::tools::{self, Tools};
use crate::web::Web;
use crate::workflow::Template;
use addon_commands::{AddonWork, Identified};
use online_commands::OnlineWork;
use training_commands::KeptStage;

enum Message {
    Engine(EngineEvent),
    Setup(SetupEvent),
    /// The first value tells runs of the same job apart.
    JobEnded(u64, Result<Vec<PathBuf>, JobError>),
    Download(DownloadEvent),
    Scanned(Scan),
    Hashed(Key, io::Result<Option<String>>),
    Imported(Result<Option<Addon>, String>),
    Identified(Box<Identified>),
    Kept(Box<KeptStage>),
    HostChecked(Host, Result<(), String>),
    Exported {
        job: JobId,
        profile: ExportProfile,
        folder: PathBuf,
        movements: Vec<String>,
        result: Export,
        /// Set if an agent asked for it.
        reply: Option<Reply>,
    },
}

/// A task that ends cleanly after `stop`.
struct Stoppable {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Stoppable {
    fn stop(&self) {
        self.stop.send_replace(true);
    }

    fn is_stopping(&self) -> bool {
        *self.stop.borrow()
    }

    async fn finish(self) {
        self.stop();
        let _ = self.task.await;
    }
}

struct RunningJob {
    run: u64,
    id: JobId,
    /// Set when the user cancelled. The job is already marked as cancelled then.
    cancelled: watch::Sender<bool>,
    task: JoinHandle<()>,
}

/// What to do once the engine process is gone.
#[derive(PartialEq)]
enum AfterStop {
    Nothing,
    StartEngine,
    RunSetup,
}

struct Backend {
    paths: ProjectPaths,
    options: Options,
    catalog: Arc<Catalog>,
    store: Store,
    settings: Settings,
    events: mpsc::UnboundedSender<Event>,
    inbox: mpsc::UnboundedSender<Message>,
    downloads: mpsc::UnboundedSender<Request>,
    web: Web,
    keys: Keys,

    engine_state: EngineState,
    engine: Option<Stoppable>,
    after_stop: AfterStop,
    /// Set while the engine is ready.
    client: Option<(Client, Log)>,

    setup_state: SetupState,
    setup: Option<Stoppable>,

    /// The job that uses the engine.
    running: Option<RunningJob>,
    /// The job that uses the tools. It never waits for the engine.
    running_tool: Option<RunningJob>,
    runs: u64,
    /// The models that may still be in VRAM.
    loaded_models: HashSet<String>,
    unload_at: Option<Instant>,

    addons: BTreeMap<Key, Addon>,
    addon_work: AddonWork,
    trainings: BTreeMap<TrainingId, Training>,
    online_work: OnlineWork,
    /// Short work that nobody waits for. Ends with the app.
    tasks: JoinSet<()>,
    /// Ends the blocking ones among them, which cannot be aborted.
    stop_tasks: watch::Sender<bool>,

    exports: JoinSet<()>,
    export_turn: Arc<Mutex<()>>,

    gpu_task: Option<JoinHandle<()>>,
    download_task: Option<JoinHandle<()>>,
}

/// What to do with the engine and the queue at the start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Launch {
    /// As the user has set it.
    App,
    /// The app took over from an MCP server, so the queue goes on in any case.
    AppContinues,
    /// For an MCP server: only starts the engine if there is work for it, and does nothing if the
    /// user does not want agents.
    Agents,
}

/// Stands in for a backend that cannot start. The message is a sentence for the user.
pub async fn fail(mut link: BackendLink, message: String) {
    let snapshot = Snapshot {
        engine: EngineState::Failed { message, log_tail: String::new() },
        setup: SetupState::Idle,
        jobs: vec![],
        models: vec![],
        settings: Settings::default(),
        vram: None,
        addons: vec![],
        hosts: vec![],
        trainings: vec![],
        tools: false,
    };
    let _ = link.events.send(Event::Snapshot(Box::new(snapshot)));
    while !matches!(link.commands.recv().await, None | Some(Command::Shutdown | Command::HandOver))
    {
    }
}

/// The caller must hold the lock of the library.
pub async fn run(paths: ProjectPaths, link: BackendLink, options: Options, launch: Launch) {
    let (store, catalog, web) = match open(&paths) {
        Ok(opened) => opened,
        Err(message) => return fail(link, message).await,
    };
    let BackendLink { mut commands, events } = link;
    clean_up_earlier_engine(&paths, options.stop_grace).await;

    let (inbox, mut messages) = mpsc::unbounded_channel();
    let (downloads, download_requests) = mpsc::unbounded_channel();
    let mut notices = vec![];
    if let Err(e) = store.recover_interrupted() {
        notices.push(format!("Interrupted jobs could not be updated: {e}"));
    }
    let settings = store.settings().unwrap_or_default();
    let (keys, problem) = Keys::load(paths.keys_file());
    notices.extend(problem);
    let addons = store.addons().unwrap_or_else(|e| {
        notices.push(format!("The details of LoRAs and checkpoints could not be read: {e}"));
        vec![]
    });
    addons::remove_leftovers(&paths.models());
    tools::remove_leftovers(&paths);
    let mut backend = Backend {
        engine_state: EngineState::Stopped,
        paths,
        options,
        catalog: Arc::new(catalog),
        store,
        settings,
        events,
        inbox,
        downloads,
        web,
        keys,
        engine: None,
        after_stop: AfterStop::Nothing,
        client: None,
        setup_state: SetupState::Idle,
        setup: None,
        running: None,
        running_tool: None,
        runs: 0,
        loaded_models: HashSet::new(),
        unload_at: None,
        addons: addons.into_iter().map(|addon| (addons::key(&addon), addon)).collect(),
        addon_work: AddonWork::default(),
        trainings: BTreeMap::new(),
        online_work: OnlineWork::default(),
        tasks: JoinSet::new(),
        stop_tasks: watch::Sender::new(false),
        exports: JoinSet::new(),
        export_turn: Arc::default(),
        gpu_task: None,
        download_task: None,
    };
    backend.start(download_requests, notices, launch);

    loop {
        let unload_at = backend.unload_at;
        tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Shutdown) => break,
                Some(Command::HandOver) => {
                    backend.stored(backend.store.requeue_running());
                    break;
                }
                Some(command) => backend.command(command),
            },
            Some(message) = messages.recv() => backend.message(message),
            () = sleep_until(unload_at.unwrap_or_else(Instant::now)), if unload_at.is_some() => {
                backend.free_vram();
            }
        }
        if launch != Launch::Agents || backend.settings.agents {
            backend.start_next_job();
            backend.start_next_tool_job();
        }
    }
    let library = backend.paths.library();
    backend.shutdown().await;
    // These jobs count as interrupted or run again, so nothing would ever show their files.
    while let Ok(message) = messages.try_recv() {
        match message {
            Message::JobEnded(_, Ok(outputs)) => outputs::discard(&library, &outputs),
            Message::Exported { result, reply: Some(reply), .. } => {
                reply.send(Answer::Exported(result));
            }
            _ => {}
        }
    }
}

fn open(paths: &ProjectPaths) -> Result<(Store, Catalog, Web), String> {
    let store = Store::open(&paths.database_file())
        .map_err(|e| format!("The job list could not be opened: {e}"))?;
    let catalog = Catalog::load(&paths.catalog_file())
        .map_err(|e| format!("The model list could not be read: {e}"))?;
    let web = Web::new().map_err(|e| format!("The network could not be used: {e}"))?;
    Ok((store, catalog, web))
}

impl Backend {
    /// Sends the snapshot and starts the background tasks.
    fn start(
        &mut self,
        download_requests: mpsc::UnboundedReceiver<Request>,
        notices: Vec<String>,
        launch: Launch,
    ) {
        self.engine_state = self.resting_engine_state();
        let models_dir = self.paths.models();
        let models: Vec<(String, ModelState)> = self
            .catalog
            .models
            .iter()
            .map(|model| (model.id.clone(), resting_state(model, &models_dir)))
            .collect();
        let gpu = Gpu::find();
        let vram = gpu.as_ref().and_then(Gpu::usage);
        let jobs = self.store.jobs();
        self.load_trainings(jobs.as_deref().unwrap_or_default());
        // Some may have been deleted just now.
        let jobs = if jobs.is_ok() { self.store.jobs() } else { jobs };
        self.send(Event::Snapshot(Box::new(Snapshot {
            engine: self.engine_state.clone(),
            setup: self.setup_state.clone(),
            jobs: jobs.as_ref().cloned().unwrap_or_default(),
            models,
            settings: self.settings.clone(),
            vram,
            addons: self.addons.values().cloned().collect(),
            hosts: self.host_infos(),
            trainings: self.trainings.values().rev().cloned().collect(),
            tools: Tools::are_installed(&self.paths),
        })));
        for text in notices {
            self.notice(NoticeLevel::Error, text);
        }
        self.stored(jobs);

        self.gpu_task = gpu.map(|gpu| tokio::spawn(gpu.watch(self.events.clone(), vram)));
        let inbox = self.inbox.clone();
        let downloader = Downloader::new(
            self.catalog.clone(),
            &self.paths,
            self.web.clone(),
            &self.options,
            move |event| {
                let _ = inbox.send(Message::Download(event));
            },
        );
        self.download_task = Some(tokio::spawn(downloader.run(download_requests)));
        self.rescan_addons(false);
        let has_work = self.stored(self.store.next_queued()).flatten().is_some();
        let wanted = match launch {
            Launch::App => self.settings.start_engine_on_launch,
            Launch::AppContinues => self.settings.start_engine_on_launch || has_work,
            Launch::Agents => self.settings.agents && has_work,
        };
        if wanted && self.is_installed() {
            self.start_engine();
        }
    }

    async fn shutdown(mut self) {
        self.stop_tasks.send_replace(true);
        // A job that is still running stays marked as such; the next start turns it into
        // "interrupted".
        if let Some(running) = self.running {
            running.task.abort();
            let _ = running.task.await;
        }
        if let Some(gpu) = self.gpu_task {
            gpu.abort();
            let _ = gpu.await;
        }
        let tool = async {
            if let Some(running) = self.running_tool {
                running.cancelled.send_replace(true);
                let _ = running.task.await;
            }
        };
        // They end by themselves, because `stop_tasks` is set.
        let exports = async { while self.exports.join_next().await.is_some() {} };
        drop(self.downloads);
        let finish = async |task: Option<Stoppable>| {
            if let Some(task) = task {
                task.finish().await;
            }
        };
        let download = async {
            if let Some(download) = self.download_task {
                let _ = download.await;
            }
        };
        tokio::join!(
            finish(self.engine),
            finish(self.setup),
            tool,
            exports,
            download,
            self.tasks.shutdown()
        );
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Enqueue(spec) => {
                let job = self.store.enqueue(&spec);
                self.queued(job);
            }
            Command::Retry { job, low_memory } => {
                let job = self.store.retry(job, low_memory);
                self.queued(job);
            }
            Command::Cancel(id) => self.cancel(id),
            Command::Remove(id) => {
                let dismissed = self.store.dismiss(id);
                self.dismissed(self.stored(dismissed));
            }
            Command::ClearFinished => {
                let dismissed = self.store.dismiss_finished();
                self.dismissed(self.stored(dismissed).into_iter().flatten());
            }
            Command::StartEngine => {
                if !self.is_installed() {
                    self.notice(NoticeLevel::Warning, "Run the setup first.");
                } else if self.setup.is_some() {
                    self.notice(NoticeLevel::Info, "The setup is still running.");
                } else {
                    self.start_engine();
                }
            }
            Command::StopEngine => self.stop_engine(AfterStop::Nothing),
            Command::RestartEngine => {
                self.stop_engine(AfterStop::StartEngine);
            }
            Command::FreeVram => self.free_vram(),
            Command::RunSetup => {
                if self.setup.is_none() {
                    self.stop_engine(AfterStop::RunSetup);
                }
            }
            Command::CancelSetup => {
                if self.after_stop == AfterStop::RunSetup {
                    self.after_stop = AfterStop::Nothing;
                }
                if let Some(setup) = &self.setup {
                    setup.stop();
                }
            }
            Command::SetFavourite { job, favourite } => {
                let job = self.store.set_favourite(job, favourite);
                self.finished(job);
            }
            Command::DeleteResults(jobs) => {
                for id in jobs {
                    self.delete_result(id);
                }
            }
            Command::Export { job, profile, folder, movements, replace } => {
                self.export(job, profile, folder, movements, replace, None);
            }
            Command::Submit { ticket, specs, reply } => self.submit(&ticket, &specs, &reply),
            Command::ExportForAgent { job, profile, folder, movements, replace, reply } => {
                self.export(job, profile, folder, movements, replace, Some(reply));
            }
            Command::DownloadModel(id) => {
                let gated = self.catalog.get(&id).is_some_and(|model| model.gated);
                let key = self.keys.get(CATALOG_HOST).filter(|_| gated).cloned();
                self.request_download(Request::Model { id, key });
            }
            Command::PauseDownload(id) => self.request_download(Request::Pause(Item::Model(id))),
            Command::DeleteModel(id) => self.request_download(Request::Delete(Item::Model(id))),
            Command::RescanAddons => self.rescan_addons(true),
            Command::ImportAddon { kind, source } => self.import_addon(kind, source),
            Command::IdentifyAddon { kind, file } => self.identify_addon((kind, file)),
            Command::UpdateAddon(addon) => self.update_addon(addon),
            Command::DeleteAddon { kind, file } => self.delete_addon((kind, file)),
            Command::SaveTraining(training) => self.save_training(training),
            Command::DeleteTraining(id) => self.delete_training(id),
            Command::KeepStage { training, stage, preview } => {
                self.keep_stage(training, stage, preview);
            }
            Command::SearchOnline { request, query, cursor } => {
                self.search_online(request, query, cursor);
            }
            Command::OpenLink { request, link } => self.open_link(request, &link),
            Command::LoadOnlineImage(url) => self.load_online_image(url),
            Command::DownloadAddon { model, version } => self.download_addon(*model, version),
            Command::PauseAddon(source) => self.pause_addon(source),
            Command::CancelAddon(source) => self.cancel_addon(source),
            Command::AddHost { host, key } => self.add_host(&host, key),
            Command::RemoveHost(host) => self.remove_host(&host),
            Command::SetHostKey { host, key } => self.set_host_key(&host, key),
            Command::UpdateSettings(settings) => self.update_settings(settings),
            Command::Shutdown | Command::HandOver => unreachable!("the event loop handles it"),
        }
    }

    fn message(&mut self, message: Message) {
        match message {
            Message::Engine(event) => self.engine_event(event),
            Message::Setup(event) => self.setup_event(event),
            Message::JobEnded(run, result) => self.job_ended(run, result),
            Message::Download(event) => self.download_event(event),
            Message::Scanned(scan) => self.scanned(scan),
            Message::Hashed(key, result) => self.hashed(key, result),
            Message::Imported(result) => self.imported(result),
            Message::Identified(answer) => self.identified(*answer),
            Message::Kept(answer) => self.stage_kept(*answer),
            Message::HostChecked(host, result) => self.host_checked(host, result),
            Message::Exported { result, reply: Some(reply), .. } => {
                reply.send(Answer::Exported(result));
            }
            Message::Exported { job, profile, folder, movements, result, reply: None } => {
                self.exported(job, profile, folder, movements, result);
            }
        }
    }

    // --- Queue ---

    fn queued(&mut self, job: lp_core::Result<Job>) {
        let Some(job) = self.stored(job) else { return };
        let needs_engine = !asset::is_tool_job(&job.spec.workflow);
        self.send(Event::Job(job));
        if needs_engine && self.setup.is_none() && self.is_installed() {
            self.start_engine();
        }
    }

    fn submit(&mut self, ticket: &str, specs: &[JobSpec], reply: &Reply) {
        let answer = match self.store.submit(ticket, specs) {
            Ok(Submitted::Known(ids)) => Answer::Submitted(ids),
            Ok(Submitted::New(jobs)) => {
                let ids = jobs.iter().map(|job| job.id).collect();
                for job in jobs {
                    self.queued(Ok(job));
                }
                Answer::Submitted(ids)
            }
            Err(e) => Answer::Refused(format!("The job list could not be used: {e}")),
        };
        reply.send(answer);
    }

    fn start_next_job(&mut self) {
        if self.running.is_some() || self.engine.as_ref().is_none_or(Stoppable::is_stopping) {
            return;
        }
        let Some((client, log)) = self.client.clone() else { return };
        let next = self.store.next_queued();
        let Some(job) = self.start_job(next) else { return };
        let models = models_of(&self.paths.workflows(), &job.spec);
        // The engine manages related models well by itself.
        let unrelated = !self.loaded_models.is_empty() && self.loaded_models.is_disjoint(&models);
        let free_first = job.spec.low_memory || unrelated;
        if free_first {
            self.loaded_models.clear();
        }
        self.loaded_models.extend(models);
        self.unload_at = None;
        self.running = Some(self.run_job(job.id, |backend, cancelled| {
            let runner = JobRunner {
                paths: backend.paths.clone(),
                catalog: backend.catalog.clone(),
                client,
                log,
                events: backend.events.clone(),
                free_first,
                job,
                cancelled,
                connection_grace: backend.options.connection_grace,
            };
            runner.run()
        }));
    }

    /// Marks the next job of a queue as running.
    fn start_job(&self, next: lp_core::Result<Option<Job>>) -> Option<Job> {
        let job = self.stored(next).flatten()?;
        let job = self.stored(self.store.start(job.id))?;
        self.send(Event::Job(job.clone()));
        Some(job)
    }

    fn run_job<W>(
        &mut self,
        id: JobId,
        work: impl FnOnce(&Self, watch::Receiver<bool>) -> W,
    ) -> RunningJob
    where
        W: Future<Output = Result<Vec<PathBuf>, JobError>> + Send + 'static,
    {
        let (cancelled, is_cancelled) = watch::channel(false);
        self.runs += 1;
        let (run, inbox) = (self.runs, self.inbox.clone());
        let work = work(self, is_cancelled);
        let task = tokio::spawn(async move {
            // A second task turns a panic into a failed job instead of a stuck queue.
            let result = AbortOnDrop(tokio::spawn(work)).join().await;
            let _ = inbox.send(Message::JobEnded(run, result));
        });
        RunningJob { run, id, cancelled, task }
    }

    fn cancel(&mut self, id: JobId) {
        let job = self.store.job(id);
        if self.stored(job).is_none_or(|job| job.status.is_finished()) {
            return;
        }
        // A job may need a while to stop. The next one waits for that.
        for running in [&self.running, &self.running_tool].into_iter().flatten() {
            if running.id == id {
                running.cancelled.send_replace(true);
            }
        }
        let cancelled = self.store.cancel(id);
        self.finished(cancelled);
    }

    fn job_ended(&mut self, run: u64, result: Result<Vec<PathBuf>, JobError>) {
        let of_engine = self.running.take_if(|running| running.run == run);
        let used_engine = of_engine.is_some();
        let of_tools = || self.running_tool.take_if(|running| running.run == run);
        let Some(running) = of_engine.or_else(of_tools) else { return };
        if *running.cancelled.borrow() {
            outputs::discard(&self.paths.library(), &result.unwrap_or_default());
        } else {
            let job = match result {
                Ok(outputs) => self.store.succeed(running.id, &outputs),
                Err(error) => self.store.fail(running.id, &error),
            };
            self.finished(job);
        }
        if used_engine {
            self.training_job_ended(running.id);
            self.schedule_unload();
        }
    }

    /// Ends the job that uses the engine because the engine is going away. A cancelled job stays cancelled.
    fn abandon_job(&mut self, error: Option<JobError>) {
        let Some(running) = self.running.take() else { return };
        running.task.abort();
        if !*running.cancelled.borrow() {
            let job = match error {
                Some(error) => self.store.fail(running.id, &error),
                None => self.store.cancel(running.id),
            };
            self.finished(job);
        }
        self.training_job_ended(running.id);
    }

    fn finished(&self, job: lp_core::Result<Job>) {
        if let Some(job) = self.stored(job) {
            self.send(Event::Job(job));
        }
    }

    /// Deletes a finished job and its files. If a file cannot be deleted, the job stays too.
    fn delete_result(&self, id: JobId) {
        let job = self.store.job(id);
        let Some(job) = self.stored(job).filter(|job| job.status.is_finished()) else { return };
        let library = self.paths.library();
        for output in &job.outputs {
            if let Err(e) = outputs::delete(&library, output) {
                let text = format!("{} could not be deleted: {e}", output.display());
                return self.notice(NoticeLevel::Error, text);
            }
        }
        if self.stored(self.store.delete(id)) == Some(true) {
            self.send(Event::JobRemoved(id));
        }
    }

    // --- Engine ---

    fn is_installed(&self) -> bool {
        self.paths.engine_marker().is_file() && self.paths.engine_python().is_file()
    }

    fn resting_engine_state(&self) -> EngineState {
        if self.is_installed() { EngineState::Stopped } else { EngineState::NotInstalled }
    }

    fn set_engine_state(&mut self, state: EngineState) {
        if self.engine_state != state {
            self.engine_state = state.clone();
            self.send(Event::Engine(state));
        }
    }

    /// Does nothing if the engine is already running or starting.
    fn start_engine(&mut self) {
        if let Some(engine) = &self.engine {
            if engine.is_stopping() && self.after_stop == AfterStop::Nothing {
                self.after_stop = AfterStop::StartEngine;
            }
            return;
        }
        let (stop, stopped) = watch::channel(false);
        let supervisor = Supervisor {
            paths: self.paths.clone(),
            settings: self.settings.clone(),
            options: self.options.clone(),
            stop: stopped,
        };
        let inbox = self.inbox.clone();
        let task = tokio::spawn(supervisor.run(move |event| {
            let _ = inbox.send(Message::Engine(event));
        }));
        self.engine = Some(Stoppable { stop, task });
        self.set_engine_state(EngineState::Starting);
    }

    fn stop_engine(&mut self, after: AfterStop) {
        // A setup that waits for the engine to stop is not forgotten because of another request.
        if self.after_stop != AfterStop::RunSetup {
            self.after_stop = after;
        }
        if let Some(engine) = &self.engine {
            engine.stop();
            self.client = None;
            self.abandon_job(None);
            self.set_engine_state(EngineState::Stopping);
        } else {
            self.engine_gone();
        }
    }

    fn engine_event(&mut self, event: EngineEvent) {
        let stopping = self.engine.as_ref().is_some_and(Stoppable::is_stopping);
        match event {
            EngineEvent::Ended => {
                self.engine = None;
                self.engine_gone();
            }
            // Only the end matters after a stop.
            _ if stopping => {}
            EngineEvent::Ready(client, log) => {
                self.client = Some((client, log));
                self.set_engine_state(EngineState::Ready);
            }
            EngineEvent::Crashed { attempt, log_tail } => {
                self.client = None;
                self.abandon_job(Some(errors::crashed(log_tail)));
                self.set_engine_state(EngineState::Restarting { attempt });
            }
            EngineEvent::GaveUp { message, log_tail } => {
                self.client = None;
                self.abandon_job(Some(errors::crashed(log_tail.clone())));
                self.set_engine_state(EngineState::Failed { message, log_tail });
            }
        }
    }

    /// Runs when no engine process exists any more.
    fn engine_gone(&mut self) {
        self.client = None;
        self.loaded_models.clear();
        self.unload_at = None;
        let after = std::mem::replace(&mut self.after_stop, AfterStop::Nothing);
        if !matches!(self.engine_state, EngineState::Failed { .. }) || after != AfterStop::Nothing {
            self.set_engine_state(self.resting_engine_state());
        }
        match after {
            AfterStop::Nothing => {}
            AfterStop::StartEngine if self.setup.is_none() && self.is_installed() => {
                self.start_engine();
            }
            AfterStop::StartEngine => {}
            AfterStop::RunSetup => self.start_setup(),
        }
    }

    // --- Memory ---

    /// The engine unloads its models as soon as the current job is done.
    fn free_vram(&mut self) {
        self.unload_at = None;
        self.loaded_models.clear();
        let Some((client, _)) = self.client.clone() else { return };
        let events = self.events.clone();
        self.spawn(async move {
            if let Err(e) = client.free().await {
                tracing::warn!("unloading failed: {e}");
                let text = "The graphics memory could not be freed.".to_owned();
                let _ = events.send(Event::Notice(Notice { level: NoticeLevel::Warning, text }));
            }
        });
    }

    fn schedule_unload(&mut self) {
        let minutes = self.settings.unload_after_minutes;
        let wanted = minutes > 0 && self.running.is_none() && !self.loaded_models.is_empty();
        let delay: Duration = self.options.idle_minute * minutes;
        self.unload_at = wanted.then(|| Instant::now() + delay);
    }

    // --- Setup ---

    fn start_setup(&mut self) {
        let (stop, stopped) = watch::channel(false);
        let inbox = self.inbox.clone();
        let report = move |event| {
            let _ = inbox.send(Message::Setup(event));
        };
        let grace = self.options.stop_grace;
        let task = tokio::spawn(setup::run(self.paths.clone(), grace, stopped, report));
        self.setup = Some(Stoppable { stop, task });
        self.set_setup_state(SetupState::Running { step: "Starting".into() });
    }

    fn setup_event(&mut self, event: SetupEvent) {
        let (state, succeeded) = match event {
            SetupEvent::Line(line) => return self.send(Event::SetupLog(line)),
            SetupEvent::Step(step) => return self.set_setup_state(SetupState::Running { step }),
            SetupEvent::Finished(Ok(())) if !self.is_installed() => {
                let message = "Setup ended, but the engine is still incomplete.".into();
                (SetupState::Failed { message }, false)
            }
            SetupEvent::Finished(Ok(())) if !Tools::are_installed(&self.paths) => {
                let message = "Setup ended, but the tools for 3D models are still incomplete.";
                (SetupState::Failed { message: message.into() }, false)
            }
            SetupEvent::Finished(Ok(())) => (SetupState::Idle, true),
            SetupEvent::Finished(Err(message)) => (SetupState::Failed { message }, false),
            SetupEvent::Cancelled => (SetupState::Idle, false),
        };
        self.setup = None;
        self.send(Event::Tools(Tools::are_installed(&self.paths)));
        self.set_setup_state(state);
        self.set_engine_state(self.resting_engine_state());
        let has_work = matches!(self.store.next_queued(), Ok(Some(_)));
        if succeeded && (self.settings.start_engine_on_launch || has_work) {
            self.start_engine();
        }
    }

    fn set_setup_state(&mut self, state: SetupState) {
        self.setup_state = state.clone();
        self.send(Event::Setup(state));
    }

    // --- Settings ---

    fn update_settings(&mut self, mut settings: Settings) {
        // Hosts are added and removed with their own commands.
        let is_enabled = |known: &HostSetting| {
            let change = settings.hosts.iter().find(|host| host.host == known.host);
            change.map_or(known.enabled, |host| host.enabled)
        };
        let known = self.settings.hosts.iter();
        settings.hosts = known
            .map(|known| HostSetting { enabled: is_enabled(known), ..known.clone() })
            .collect();
        let hosts_changed = settings.hosts != self.settings.hosts;
        self.save_settings(settings.sanitized());
        if hosts_changed {
            self.send(Event::Hosts(self.host_infos()));
        }
        if self.unload_at.is_some() {
            self.schedule_unload();
        }
    }

    fn save_settings(&mut self, settings: Settings) {
        let saved = self.store.save_settings(&settings);
        if self.stored(saved).is_some() {
            self.settings = settings;
        }
        self.send(Event::Settings(self.settings.clone()));
    }

    // --- Helpers ---

    fn spawn(&mut self, work: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        while self.tasks.try_join_next().is_some() {}
        self.tasks.spawn(work)
    }

    fn request_download(&self, request: Request) {
        let _ = self.downloads.send(request);
    }

    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn notice(&self, level: NoticeLevel, text: impl Into<String>) {
        self.send(Event::Notice(Notice { level, text: text.into() }));
    }

    fn dismissed(&self, jobs: impl IntoIterator<Item = Dismissed>) {
        for job in jobs {
            match job {
                Dismissed::StillActive => {}
                Dismissed::Deleted(id) => self.send(Event::JobRemoved(id)),
                Dismissed::Kept(job) => self.send(Event::Job(job)),
            }
        }
    }

    /// Unwraps a database result and tells the user about a failure.
    fn stored<T>(&self, result: lp_core::Result<T>) -> Option<T> {
        result
            .inspect_err(|e| {
                tracing::error!("database: {e}");
                self.notice(NoticeLevel::Error, format!("The job list could not be used: {e}"));
            })
            .ok()
    }
}

/// Names of the models that a job loads: those of its workflow and its checkpoint.
fn models_of(workflows: &Path, spec: &JobSpec) -> HashSet<String> {
    // A template that cannot be read makes the job fail later, with an explanation.
    let Ok(template) = Template::load(workflows, &spec.workflow) else { return HashSet::new() };
    let checkpoint = template.checkpoint(spec).map(|file| format!("checkpoint {file}"));
    template.models.iter().cloned().chain(checkpoint).collect()
}

struct AbortOnDrop(JoinHandle<Result<Vec<PathBuf>, JobError>>);

impl AbortOnDrop {
    async fn join(mut self) -> Result<Vec<PathBuf>, JobError> {
        (&mut self.0).await.unwrap_or_else(|e| {
            Err(errors::other("The job failed because of an error in the app.", e))
        })
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
