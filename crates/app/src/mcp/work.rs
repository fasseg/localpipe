//! A piece of work for an agent: a row of steps, each of which puts jobs into the queue and hands
//! their results to the next one. It goes on while nobody waits for it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use lp_core::agent::{Answer, Ask, Seen};
use lp_core::api::Export;
use lp_core::asset::is_tool_job;
use lp_core::training::is_run;
use lp_core::{ErrorKind, ExportProfile, Job, JobId, JobSpec, JobStatus, ParamValue};
use rmcp::model::{ProgressNotificationParam, ProgressToken};
use rmcp::{Peer, RoleServer};
use serde::Serialize;
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout_at};

use super::answer::Entry;
use super::shop::{Shop, Told, slowly};
use crate::state::create::random_seed;
use crate::state::made::Made;
use crate::state::materials::Detail;

/// How often the jobs are looked at.
const PAUSE: Duration = Duration::from_millis(250);
/// More would only fill the queue of the user.
const MOST: usize = 20;
/// Ended works that can still be asked about.
const KEPT: usize = 100;
/// How often a job is put into the queue again after its host went away.
const AGAIN: u32 = 2;
/// How often the host may fail to answer in a row, about a second apart.
const PATIENCE: u32 = 15;
/// The longest that a call may wait. Claude Code gives up a little later.
const LONGEST: u64 = 110;
const USUAL: u64 = 100;
/// Looks at the jobs between two looks for a training of the user.
const LOOKS: u32 = 8;
const BEHIND_TRAINING: &str = "waiting, because the user is training a LoRA in localpipe, which \
                               takes a while and which only the user can pause";

/// The settings of a job.
pub type Settings = BTreeMap<String, ParamValue>;

/// Who asks.
#[derive(Clone, Default)]
pub struct Caller {
    /// Shown to the user next to the jobs.
    pub agent: Option<String>,
    /// Only if the client wants to hear how far it is.
    pub progress: Option<(Peer<RoleServer>, ProgressToken)>,
}

/// Why a work ends early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Failed(String),
    Cancelled(String),
}

impl From<String> for Stop {
    fn from(problem: String) -> Self {
        Self::Failed(problem)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Files {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
}

#[derive(Default)]
struct Progress {
    /// Counts from 1.
    step: usize,
    name: &'static str,
    seen: Vec<Seen>,
    /// The user trains a LoRA, so the jobs wait longer than usual.
    behind_training: bool,
    results: Vec<Entry>,
    exported: Option<Files>,
    warnings: Vec<String>,
    /// What the agent can do when it is finished.
    next: Option<String>,
    end: Option<Result<(), Stop>>,
}

pub struct Work {
    pub id: String,
    title: String,
    steps: usize,
    agent: Option<String>,
    progress: Mutex<Progress>,
    changed: watch::Sender<()>,
    stopped: watch::Sender<bool>,
}

/// What an agent is told about a work.
#[derive(Debug, Serialize)]
pub struct Report {
    /// `finished`, `working`, `failed` or `cancelled`.
    pub status: &'static str,
    /// Only as long as there is something to wait for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    /// Jobs of the user and of others that come first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs_waiting_before: Option<usize>,
    pub results: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported: Option<Files>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

fn open<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    // Everything in it is complete after every single change.
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Work {
    fn change(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut open(&self.progress));
        self.changed.send_replace(());
    }

    fn has_ended(&self) -> bool {
        open(&self.progress).end.is_some()
    }

    fn is_stopped(&self) -> bool {
        *self.stopped.borrow()
    }

    /// Returns at once. The jobs are cancelled a moment later.
    pub fn stop(&self) {
        self.stopped.send_replace(true);
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn report(&self) -> Report {
        let progress = open(&self.progress);
        let (status, problem) = match &progress.end {
            None => ("working", None),
            Some(Ok(())) => ("finished", None),
            Some(Err(Stop::Failed(problem))) => ("failed", Some(problem.clone())),
            Some(Err(Stop::Cancelled(why))) => ("cancelled", Some(why.clone())),
        };
        let working = progress.end.is_none();
        let step = format!("{} of {}: {}", progress.step.max(1), self.steps, progress.name);
        let next = if working {
            Some(format!("Call `wait` with work {} to go on waiting.", self.id))
        } else if problem.is_some() && !progress.results.is_empty() {
            Some("The results above are finished. Go on from them with the single steps.".into())
        } else {
            progress.next.clone().filter(|_| problem.is_none())
        };
        Report {
            status,
            work: working.then(|| self.id.clone()),
            problem,
            step: (progress.end != Some(Ok(()))).then_some(step),
            progress: working.then(|| progress.in_words()).flatten(),
            jobs_waiting_before: working.then(|| progress.ahead()).flatten(),
            results: progress.results.clone(),
            exported: progress.exported.clone(),
            warnings: progress.warnings.clone(),
            next,
        }
    }

    /// Between 0 and the number of steps.
    fn done(&self) -> f64 {
        let progress = open(&self.progress);
        if progress.end == Some(Ok(())) {
            return self.steps as f64;
        }
        let count = progress.seen.len().max(1) as f64;
        let share: f64 = progress.seen.iter().map(share).sum::<f64>() / count;
        progress.step.saturating_sub(1) as f64 + share.min(1.0)
    }

    /// Ends when the work does or when the time is over.
    pub async fn wait(&self, seconds: Option<u64>, caller: &Caller) {
        let end = Instant::now() + Duration::from_secs(seconds.unwrap_or(USUAL).min(LONGEST));
        let mut changed = self.changed.subscribe();
        // Numbers have to grow, and the first one tells the client that something happens.
        let mut told = -1.0;
        while !self.has_ended() {
            self.tell(caller, &mut told).await;
            if timeout_at(end, changed.changed()).await.is_err() {
                return;
            }
        }
    }

    async fn tell(&self, caller: &Caller, told: &mut f64) {
        let Some((peer, token)) = &caller.progress else { return };
        let done = self.done();
        if done <= *told {
            return;
        }
        *told = done;
        let report = self.report();
        let words = report.step.into_iter().chain(report.progress).collect::<Vec<_>>().join(" · ");
        let progress = ProgressNotificationParam::new(token.clone(), done)
            .with_total(self.steps as f64)
            .with_message(words);
        // The client finds out in the answer if this one is lost.
        let _ = peer.notify_progress(progress).await;
    }
}

/// Of a job, between 0 and 1.
fn share(seen: &Seen) -> f64 {
    match &seen.progress {
        _ if seen.job.status.is_finished() => 1.0,
        Some(progress) if progress.nodes.1 > 0 => {
            let inside = progress
                .step
                .map_or(0.0, |(step, of)| f64::from(step.saturating_sub(1)) / f64::from(of.max(1)));
            ((f64::from(progress.nodes.0) + inside) / f64::from(progress.nodes.1)).min(1.0)
        }
        _ => 0.0,
    }
}

impl Progress {
    /// "Generate image, 3 of 8 · 2 of 4 pictures finished"
    fn in_words(&self) -> Option<String> {
        let running = self.seen.iter().find_map(|seen| seen.progress.as_ref());
        let stage = running.map(|progress| match progress.step {
            Some((step, of)) => format!("{}, {step} of {of}", progress.stage),
            None => progress.stage.clone(),
        });
        let finished = self.seen.iter().filter(|seen| seen.job.status.is_finished()).count();
        let count = self.seen.len();
        let count = (count > 1).then(|| format!("{finished} of {count} finished"));
        let words: Vec<String> = stage.into_iter().chain(count).collect();
        if !words.is_empty() {
            return Some(words.join(" · "));
        }
        let is_waiting = self.seen.iter().any(|seen| seen.job.status == JobStatus::Queued);
        let why = if self.behind_training { BEHIND_TRAINING } else { "waiting" };
        is_waiting.then(|| why.into())
    }

    fn ahead(&self) -> Option<usize> {
        let is_running = |seen: &Seen| seen.job.status == JobStatus::Running;
        if self.seen.iter().any(is_running) {
            return None;
        }
        let waiting = self.seen.iter().filter(|seen| seen.job.status == JobStatus::Queued);
        waiting.map(|seen| seen.ahead).min().filter(|ahead| *ahead > 0)
    }
}

/// All works of this server. They are forgotten when it ends; their results are not.
pub struct Works {
    /// Tells works of this server from those of an earlier one.
    name: String,
    list: Mutex<Vec<Arc<Work>>>,
    count: Mutex<u32>,
}

impl Default for Works {
    fn default() -> Self {
        let name = format!("w{:03x}", random_seed().rem_euclid(0x1000));
        Self { name, list: Mutex::default(), count: Mutex::default() }
    }
}

impl Works {
    pub fn get(&self, id: &str) -> Told<Arc<Work>> {
        let list = open(&self.list);
        let found = list.iter().find(|work| work.id == id.trim()).cloned();
        found.ok_or_else(|| {
            let working: Vec<&str> =
                list.iter().filter(|work| !work.has_ended()).map(|work| work.id.as_str()).collect();
            let working = match working.as_slice() {
                [] => "Nothing is being made right now.".to_owned(),
                ids => format!("Being made right now: {}.", ids.join(", ")),
            };
            format!(
                "There is no work {id}. Works are forgotten when the MCP server is started again, \
                 but results are not: `list_results` shows them. {working}"
            )
        })
    }

    pub fn unfinished(&self) -> Vec<Arc<Work>> {
        open(&self.list).iter().filter(|work| !work.has_ended()).cloned().collect()
    }

    /// `run` gets what it needs to make its steps.
    pub fn start<F>(
        shop: &Arc<Shop>,
        caller: &Caller,
        title: &str,
        steps: usize,
        run: impl FnOnce(Maker) -> F,
    ) -> Told<Arc<Work>>
    where
        F: Future<Output = Result<(), Stop>> + Send + 'static,
    {
        let works = &shop.works;
        let mut list = open(&works.list);
        if list.iter().filter(|work| !work.has_ended()).count() >= MOST {
            return Err(format!(
                "{MOST} works are unfinished, and there can be no more at once. Wait for one with \
                 `wait` or stop one with `cancel`."
            ));
        }
        let mut count = open(&works.count);
        *count += 1;
        let work = Arc::new(Work {
            id: format!("{}-{count}", works.name),
            title: title.into(),
            steps,
            agent: caller.agent.clone(),
            progress: Mutex::default(),
            changed: watch::Sender::default(),
            stopped: watch::Sender::default(),
        });
        list.push(work.clone());
        let ended = list.iter().filter(|work| work.has_ended()).count();
        if ended > KEPT {
            let oldest = list.iter().position(|work| work.has_ended());
            oldest.map(|at| list.remove(at));
        }

        // On its own task, so that a mistake in it still ends the work.
        let task = tokio::spawn(run(Maker { shop: shop.clone(), work: work.clone() }));
        let ending = work.clone();
        tokio::spawn(async move {
            let end = task.await.unwrap_or_else(|error| {
                tracing::error!("a work broke off: {error}");
                Err(Stop::Failed("Something went wrong inside localpipe. Try it again.".into()))
            });
            ending.change(|progress| progress.end = Some(end));
        });
        Ok(work)
    }
}

/// Makes the steps of one work.
#[derive(Clone)]
pub struct Maker {
    pub shop: Arc<Shop>,
    work: Arc<Work>,
}

/// One place in a step. The job in it changes when it has to be made again.
struct Place {
    id: JobId,
    spec: JobSpec,
    again: u32,
    job: Option<Job>,
}

impl Maker {
    pub fn warn(&self, warning: impl Into<String>) {
        self.work.change(|progress| progress.warnings.push(warning.into()));
    }

    /// What the agent can do with the result.
    pub fn suggest(&self, next: impl Into<String>) {
        self.work.change(|progress| progress.next = Some(next.into()));
    }

    fn begin(&self, name: &'static str) -> Result<(), Stop> {
        if self.work.is_stopped() {
            return Err(cancelled());
        }
        self.work.change(|progress| {
            progress.step += 1;
            progress.name = name;
            progress.seen.clear();
        });
        Ok(())
    }

    /// A step with one job.
    pub async fn make(&self, name: &'static str, spec: JobSpec) -> Result<Job, Stop> {
        let mut jobs = self.make_all(name, vec![spec]).await?;
        jobs.pop().ok_or_else(|| Stop::Failed("There is no result.".into()))
    }

    /// Goes on with those that worked if some of them did not.
    pub async fn make_all(
        &self,
        name: &'static str,
        mut specs: Vec<JobSpec>,
    ) -> Result<Vec<Job>, Stop> {
        self.begin(name)?;
        for spec in &mut specs {
            spec.agent = self.work.agent.clone();
        }
        let ids = self.shop.submit(specs.clone()).await?;
        let place = |(id, spec)| Place { id, spec, again: 0, job: None };
        let mut places: Vec<Place> = ids.into_iter().zip(specs).map(place).collect();
        if let Err(stop) = self.watch(&mut places).await {
            self.give_up(&places).await;
            return Err(stop);
        }
        self.outcome(places)
    }

    async fn watch(&self, places: &mut [Place]) -> Result<(), Stop> {
        let mut stopped = self.work.stopped.subscribe();
        let (mut failures, mut looks) = (0, 0_u32);
        loop {
            let ids = places.iter().filter(|place| place.job.is_none()).map(|place| place.id);
            let ids: Vec<JobId> = ids.collect();
            if ids.is_empty() {
                return Ok(());
            }
            let pause = match self.shop.look(Ask::Look(ids)).await {
                Ok(seen) => {
                    failures = 0;
                    if looks.is_multiple_of(LOOKS) {
                        self.look_for_training(&seen).await;
                    }
                    looks += 1;
                    self.compare(places, seen).await?;
                    PAUSE
                }
                // The app may just be opening the library.
                Err(problem) => {
                    failures += 1;
                    if failures > PATIENCE {
                        return Err(Stop::Failed(problem));
                    }
                    PAUSE * 4
                }
            };
            tokio::select! {
                () = sleep(pause) => {}
                // The sender lives as long as this work.
                _ = stopped.wait_for(|stopped| *stopped) => return Err(cancelled()),
            }
        }
    }

    /// Finds out whether jobs that wait do so for a training.
    async fn look_for_training(&self, seen: &[Seen]) {
        let on_engine = seen.iter().filter(|seen| !is_tool_job(&seen.job.spec.workflow));
        let ahead = on_engine.map(|seen| seen.ahead).max().unwrap_or(0);
        let is_before = |other: &Seen| is_run(&other.job) && other.ahead < ahead;
        let is_behind = ahead > 0
            && self.shop.stock().await.is_ok_and(|stock| stock.active.iter().any(is_before));
        self.work.change(|progress| progress.behind_training = is_behind);
    }

    async fn compare(&self, places: &mut [Place], seen: Vec<Seen>) -> Result<(), Stop> {
        for place in places.iter_mut().filter(|place| place.job.is_none()) {
            let Some(now) = seen.iter().find(|seen| seen.job.id == place.id) else {
                return Err(Stop::Cancelled(
                    "The user has removed the job from the queue of localpipe.".into(),
                ));
            };
            if !now.job.status.is_finished() {
                continue;
            }
            if self.make_again(place, &now.job).await? {
                continue;
            }
            if now.job.status == JobStatus::Succeeded {
                self.finished(&now.job).await?;
            }
            place.job = Some(now.job.clone());
        }
        let all = |place: &Place| match &place.job {
            Some(job) => Some(Seen { job: job.clone(), progress: None, ahead: 0 }),
            None => seen.iter().find(|seen| seen.job.id == place.id).cloned(),
        };
        self.work.change(|progress| progress.seen = places.iter().filter_map(all).collect());
        Ok(())
    }

    /// Whether the job got another try.
    async fn make_again(&self, place: &mut Place, job: &Job) -> Result<bool, Stop> {
        let needs_less = job.error.as_ref().is_some_and(|e| e.kind == ErrorKind::OutOfMemory)
            && Made::of(job).is_some()
            && !place.spec.low_memory;
        if needs_less {
            // Only slower. The user gets a button for the same.
            place.spec.low_memory = true;
        } else if job.status == JobStatus::Interrupted && place.again < AGAIN {
            place.again += 1;
        } else {
            return Ok(false);
        }
        let ids = self.shop.submit(vec![place.spec.clone()]).await?;
        place.id = ids.into_iter().next().unwrap_or(place.id);
        Ok(true)
    }

    async fn finished(&self, job: &Job) -> Result<(), Stop> {
        let Some(entry) = Entry::of(job, &self.shop.paths.library()) else { return Ok(()) };
        let entry = slowly(move || entry.measured()).await?;
        self.work.change(|progress| progress.results.push(entry));
        Ok(())
    }

    fn outcome(&self, places: Vec<Place>) -> Result<Vec<Job>, Stop> {
        let jobs = places.into_iter().filter_map(|place| place.job);
        let (good, bad): (Vec<Job>, Vec<Job>) =
            jobs.partition(|job| job.status == JobStatus::Succeeded);
        if !good.is_empty() {
            for job in &bad {
                self.warn(format!("One of them was not made. {}", problem(job)));
            }
            return Ok(good);
        }
        Err(match bad.first() {
            Some(job) if job.status == JobStatus::Cancelled => {
                Stop::Cancelled("The user has cancelled the job in localpipe.".into())
            }
            Some(job) => Stop::Failed(problem(job)),
            None => Stop::Failed("There is no result.".into()),
        })
    }

    /// Takes what is unfinished out of the queue.
    async fn give_up(&self, places: &[Place]) {
        for place in places.iter().filter(|place| place.job.is_none()) {
            if let Err(problem) = self.shop.ask(Ask::Cancel(place.id)).await {
                tracing::warn!("job {} was not cancelled: {problem}", place.id);
            }
        }
    }

    pub async fn export(&self, job: &Job, to: &Destination) -> Result<(), Stop> {
        self.begin("Export")?;
        let files = to.export(&self.shop, job.id).await?;
        self.work.change(|progress| progress.exported = Some(files));
        Ok(())
    }
}

fn cancelled() -> Stop {
    Stop::Cancelled("It was cancelled.".into())
}

fn problem(job: &Job) -> String {
    let Some(error) = &job.error else {
        return "The job was interrupted. Try it again.".into();
    };
    let smaller = match job.spec.workflow.as_str() {
        _ if error.kind != ErrorKind::OutOfMemory || Made::of(job).is_some() => "",
        name if name == Detail::Double.workflow() => " Try the resolution `1k`.",
        _ => " Try the quality `draft`.",
    };
    format!("{}{smaller}", error.message)
}

/// Where in the project the files go.
#[derive(Debug, Clone)]
pub struct Destination {
    pub profile: ExportProfile,
    pub folder: PathBuf,
    /// Ids of what a character can do.
    pub movements: Vec<String>,
    pub replace: bool,
}

impl Destination {
    pub async fn export(&self, shop: &Shop, job: JobId) -> Told<Files> {
        let Self { profile, folder, movements, replace } = self.clone();
        std::fs::create_dir_all(&folder).map_err(|error| {
            format!("The folder {} could not be made: {error}. Choose another.", folder.display())
        })?;
        match shop.ask(Ask::Export { job, profile, folder, movements, replace }).await? {
            Answer::Exported(Export::Done { folder, files }) => Ok(Files { folder, files }),
            Answer::Exported(Export::Exists(folder)) => Err(exists(&folder)),
            Answer::Exported(Export::Failed(problem)) => Err(problem),
            other => {
                tracing::error!("unexpected answer to an export: {other:?}");
                Err("The export did not work. Try `export_asset` once more.".into())
            }
        }
    }
}

pub fn exists(path: &std::path::Path) -> String {
    format!(
        "There is an earlier export in {}. Use another `name`, or `replace`: true to replace it.",
        path.display()
    )
}
