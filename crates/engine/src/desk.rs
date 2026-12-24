//! Answers the questions of agents. Follows the events of the backend, so that it knows what is
//! asked for, and leaves everything that changes something to the backend.

use std::cmp::Reverse;
use std::collections::HashMap;

use lp_core::agent::{Answer, Ask, Overview, Question, Seen};
use lp_core::api::{
    Command, EngineState, Event, ModelState, Pending, Progress, Reply, SetupState, Snapshot,
};
use lp_core::asset::is_tool_job;
use lp_core::{Addon, Job, JobId, JobStatus};
use tokio::sync::mpsc;

use crate::socket::Incoming;

pub const ALREADY_RUNNING: &str = "localpipe is already running. Close the other window first.";
const SWITCHED_OFF: &str = "Agents may not use localpipe at the moment. The user can allow it on \
                            the Settings page of localpipe, under \"Agents\".";

pub struct Desk {
    /// The backend's.
    pub commands: mpsc::UnboundedSender<Command>,
    is_app: bool,
    /// Questions that came before the snapshot. None once it is there.
    early: Option<Vec<Incoming>>,
    /// Why the library could not be opened.
    broken: Option<String>,
    allowed: bool,
    jobs: HashMap<JobId, Job>,
    /// Waiting jobs in the order in which they will run.
    queue: Vec<JobId>,
    progress: HashMap<JobId, Progress>,
    engine: EngineState,
    setup: SetupState,
    models: Vec<(String, ModelState)>,
    tools: bool,
    addons: Vec<Addon>,
    /// Answered as soon as the job has ended.
    cancels: Vec<(JobId, Reply)>,
    exports: Vec<Pending>,
}

impl Desk {
    pub fn new(commands: mpsc::UnboundedSender<Command>, is_app: bool) -> Self {
        Self {
            commands,
            is_app,
            early: Some(vec![]),
            broken: None,
            allowed: true,
            jobs: HashMap::new(),
            queue: vec![],
            progress: HashMap::new(),
            engine: EngineState::Stopped,
            setup: SetupState::Idle,
            models: vec![],
            tools: false,
            addons: vec![],
            cancels: vec![],
            exports: vec![],
        }
    }

    // --- What happens ---

    pub fn event(&mut self, event: &Event) {
        match event {
            Event::Snapshot(snapshot) => self.restore(snapshot),
            Event::Engine(state) => self.engine = state.clone(),
            Event::Setup(state) => self.setup = state.clone(),
            Event::Job(job) => self.job_changed(job),
            Event::JobRemoved(id) => {
                self.jobs.remove(id);
                self.ended(*id);
            }
            Event::Progress(progress) => {
                self.progress.insert(progress.job, progress.clone());
            }
            Event::Model { id, state } => {
                match self.models.iter_mut().find(|(known, _)| known == id) {
                    Some((_, current)) => *current = state.clone(),
                    None => self.models.push((id.clone(), state.clone())),
                }
            }
            Event::Tools(installed) => self.tools = *installed,
            Event::Settings(settings) => self.allowed = settings.agents,
            Event::Addon(addon) => {
                let is_same =
                    |known: &&mut Addon| (known.kind, &known.file) == (addon.kind, &addon.file);
                match self.addons.iter_mut().find(is_same) {
                    Some(known) => *known = addon.clone(),
                    None => self.addons.push(addon.clone()),
                }
            }
            Event::AddonRemoved { kind, file } => {
                self.addons.retain(|addon| (addon.kind, &addon.file) != (*kind, file));
            }
            _ => {}
        }
    }

    fn restore(&mut self, snapshot: &Snapshot) {
        // An engine cannot have failed before it was started.
        if let EngineState::Failed { message, .. } = &snapshot.engine {
            self.broken = Some(message.clone());
        }
        self.allowed = snapshot.settings.agents;
        self.engine = snapshot.engine.clone();
        self.setup = snapshot.setup.clone();
        self.models = snapshot.models.clone();
        self.tools = snapshot.tools;
        self.addons = snapshot.addons.clone();
        for job in &snapshot.jobs {
            self.job_changed(job);
        }
        for incoming in self.early.take().into_iter().flatten() {
            self.ask(incoming);
        }
    }

    fn job_changed(&mut self, job: &Job) {
        let id = job.id;
        if job.status != JobStatus::Queued {
            self.queue.retain(|queued| *queued != id);
        } else if !self.queue.contains(&id) {
            // New ones and repeated ones go to the end.
            self.queue.push(id);
        }
        if job.status != JobStatus::Running {
            self.progress.remove(&id);
        }
        self.jobs.insert(id, job.clone());
        if job.status.is_finished() {
            self.ended(id);
        }
    }

    fn ended(&mut self, id: JobId) {
        self.progress.remove(&id);
        self.queue.retain(|queued| *queued != id);
        for (_, reply) in self.cancels.extract_if(.., |(job, _)| *job == id) {
            reply.send(Answer::Done);
        }
    }

    // --- Whether it is still needed ---

    /// Something is going on, or will go on without anybody doing anything.
    pub fn is_busy(&mut self) -> bool {
        let has_engine = !matches!(
            self.engine,
            EngineState::NotInstalled | EngineState::Stopped | EngineState::Failed { .. }
        );
        self.exports.retain(Pending::is_open);
        self.early.is_some()
            || !self.exports.is_empty()
            || (has_engine && !self.queue.is_empty())
            || self.jobs.values().any(|job| job.status == JobStatus::Running)
    }

    /// Every question would be refused.
    pub fn is_useless(&self) -> bool {
        self.broken.is_some() || !self.allowed
    }

    // --- Questions ---

    pub fn ask(&mut self, incoming: Incoming) {
        if let Some(early) = &mut self.early {
            early.push(incoming);
            return;
        }
        let Incoming { question: Question { ticket, ask }, reply } = incoming;
        let refusal = match &self.broken {
            Some(message) => Some(message.as_str()),
            None => (!self.allowed).then_some(SWITCHED_OFF),
        };
        if let Some(refusal) = refusal {
            return reply.send(Answer::Refused(refusal.into()));
        }
        match ask {
            Ask::Overview => reply.send(Answer::Overview(self.overview())),
            Ask::Submit(specs) => self.command(Command::Submit { ticket, specs, reply }),
            Ask::Look(ids) => {
                let jobs = ids.iter().filter_map(|id| self.jobs.get(id));
                reply.send(Answer::Jobs(jobs.map(|job| self.seen(job)).collect()));
            }
            Ask::Results { limit } => reply.send(Answer::Jobs(self.results(limit))),
            Ask::Cancel(id) => {
                if self.jobs.get(&id).is_none_or(|job| job.status.is_finished()) {
                    return reply.send(Answer::Done);
                }
                self.cancels.push((id, reply));
                self.command(Command::Cancel(id));
            }
            Ask::Export { folder, .. } if !folder.is_absolute() => {
                let folder = folder.display();
                reply.send(Answer::Refused(format!("{folder} is not a complete path.")));
            }
            Ask::Export { job, profile, folder, movements, replace } => {
                self.exports.push(reply.pending());
                self.command(Command::ExportForAgent {
                    job,
                    profile,
                    folder,
                    movements,
                    replace,
                    reply,
                });
            }
            // The host decides about this before it comes here.
            Ask::GiveWay => reply.send(Answer::Refused(ALREADY_RUNNING.into())),
        }
    }

    fn command(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn overview(&self) -> Overview {
        let engine_problem = match (&self.engine, &self.setup) {
            (EngineState::Failed { message, .. }, _) => Some(message.clone()),
            (_, SetupState::Running { .. }) => {
                Some("The setup of localpipe is still running. Try again when it has ended.".into())
            }
            _ => None,
        };
        let is_ready = |(_, state): &&(String, ModelState)| *state == ModelState::Installed;
        let mut running: Vec<&Job> =
            self.jobs.values().filter(|job| job.status == JobStatus::Running).collect();
        running.sort_by_key(|job| (job.started_at, job.id));
        let queued = self.queue.iter().filter_map(|id| self.jobs.get(id));
        Overview {
            app_is_open: self.is_app,
            engine_installed: self.engine != EngineState::NotInstalled,
            tools_installed: self.tools,
            engine_problem,
            models: self.models.iter().filter(is_ready).map(|(id, _)| id.clone()).collect(),
            addons: self.addons.clone(),
            active: running.into_iter().chain(queued).map(|job| self.seen(job)).collect(),
        }
    }

    fn results(&self, limit: usize) -> Vec<Seen> {
        let has_result = |job: &&Job| job.status == JobStatus::Succeeded && !job.outputs.is_empty();
        let mut results: Vec<&Job> = self.jobs.values().filter(has_result).collect();
        results.sort_by_key(|job| Reverse((job.finished_at, job.id)));
        results.into_iter().take(limit).map(|job| self.seen(job)).collect()
    }

    fn seen(&self, job: &Job) -> Seen {
        let ahead = if job.status == JobStatus::Queued { self.ahead(job) } else { 0 };
        Seen { job: job.clone(), progress: self.progress.get(&job.id).cloned(), ahead }
    }

    fn ahead(&self, job: &Job) -> usize {
        let is_tool = is_tool_job(&job.spec.workflow);
        let is_rival = |other: &&Job| is_tool_job(&other.spec.workflow) == is_tool;
        let running = self.jobs.values().filter(|job| job.status == JobStatus::Running);
        let before = self.queue.iter().take_while(|id| **id != job.id);
        running.chain(before.filter_map(|id| self.jobs.get(id))).filter(is_rival).count()
    }
}
