//! Downloads catalogue models and add-ons, one at a time.

use std::collections::{HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lp_core::api::ModelState;
use lp_core::{Addon, AddonKind, AddonSource, Catalog, Model, ProjectPaths, Secret};
use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, CONTENT_TYPE};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::Options;
use crate::addons;
use crate::files::{self, length};
use crate::hosts::Host;
use crate::online::needs_key;
use crate::process::stop_requested;
use crate::safetensors::Header;
use crate::web::{Web, WebError};

const HUB: &str = "https://huggingface.co";
const MAX_ATTEMPTS: u32 = 6;
const REPORT_INTERVAL: Duration = Duration::from_millis(250);
const SPEED_WINDOW: Duration = Duration::from_secs(3);
/// Kept free so that a download does not fill the disk completely.
pub const SPARE_BYTES: u64 = 1 << 30;

/// Something that can be downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Item {
    /// Id in the catalogue.
    Model(String),
    Addon(AddonSource),
}

#[derive(Debug)]
pub enum Request {
    Model {
        id: String,
        /// For models behind a login.
        key: Option<Secret>,
    },
    Addon(Box<AddonOrder>),
    Pause(Item),
    /// Deletes the model, or the partial file of an add-on.
    Delete(Item),
}

/// An add-on that the user wants from a host.
#[derive(Debug, Clone)]
pub struct AddonOrder {
    pub host: Host,
    pub source: AddonSource,
    /// Everything known about it. Its file name follows after the download.
    pub addon: Addon,
    pub sha256: String,
    /// Suggested by the host.
    pub file_name: String,
    pub picture: Option<String>,
}

#[derive(Debug)]
pub enum DownloadEvent {
    State(Item, ModelState),
    /// Sent before the state becomes `Installed`.
    Addon(Box<Addon>),
}

/// What a waiting or active download needs besides the catalogue.
#[derive(Debug, Clone)]
enum Order {
    Model(Option<Secret>),
    Addon(Box<AddonOrder>),
}

pub struct Downloader<R> {
    catalog: Arc<Catalog>,
    models: PathBuf,
    previews: PathBuf,
    web: Web,
    hub_url: String,
    retry_delay: Duration,
    report: R,
    queue: VecDeque<(Item, Order)>,
    /// What the UI was last told.
    states: HashMap<Item, ModelState>,
}

enum Failure {
    Stopped,
    /// Worth another attempt.
    Temporary(String),
    Permanent(String),
}

impl From<WebError> for Failure {
    fn from(e: WebError) -> Self {
        match e {
            WebError::Network(reason) => Self::Temporary(reason),
            WebError::Refused(reason) => Self::Permanent(format!("The download failed: {reason}.")),
        }
    }
}

/// The state of a model that is not being worked on.
pub fn resting_state(model: &Model, models: &Path) -> ModelState {
    if model.is_installed(models) {
        return ModelState::Installed;
    }
    match model.bytes_present(models) {
        0 => ModelState::Missing,
        done => ModelState::Paused { done, total: model.total_size() },
    }
}

impl<R: Fn(DownloadEvent)> Downloader<R> {
    pub fn new(
        catalog: Arc<Catalog>,
        paths: &ProjectPaths,
        web: Web,
        options: &Options,
        report: R,
    ) -> Self {
        let (models, previews) = (paths.models(), paths.addon_previews());
        let states = catalog.models.iter();
        let states =
            states.map(|m| (Item::Model(m.id.clone()), resting_state(m, &models))).collect();
        Self {
            catalog,
            models,
            previews,
            web,
            hub_url: options.hub_url.clone(),
            retry_delay: options.download_retry_delay,
            report,
            queue: VecDeque::new(),
            states,
        }
    }

    /// Runs until the other end of `requests` is dropped.
    pub async fn run(mut self, mut requests: mpsc::UnboundedReceiver<Request>) {
        loop {
            let Some((item, order)) = self.queue.pop_front() else {
                match requests.recv().await {
                    Some(request) => self.handle(request),
                    None => return,
                }
                continue;
            };
            let Some((sources, addon)) = self.sources(&item, &order) else { continue };
            let (stop, stopped) = watch::channel(false);
            let (progress, mut updates) = mpsc::unbounded_channel();
            let transfer = Transfer {
                web: self.web.clone(),
                retry_delay: self.retry_delay,
                catalog: self.catalog.clone(),
                models: self.models.clone(),
                previews: self.previews.clone(),
                sources,
                addon,
                progress,
                stopped,
                speed: Speed::default(),
                last_report: None,
            };
            let mut work = tokio::spawn(transfer.run());
            let mut delete = false;
            // Set when the user continues a download that is just being paused.
            let mut again = None;
            let result = loop {
                tokio::select! {
                    biased;
                    Some(state) = updates.recv() => self.set_state(&item, state),
                    result = &mut work => break result,
                    request = requests.recv() => match request {
                        Some(Request::Pause(other)) if other == item => {
                            again = None;
                            stop.send_replace(true);
                        }
                        Some(Request::Delete(other)) if other == item => {
                            again = None;
                            delete = true;
                            stop.send_replace(true);
                        }
                        Some(request) if request.item() == item => {
                            again = stop.borrow().then_some(request);
                        }
                        Some(request) => self.handle(request),
                        None => {
                            stop.send_replace(true);
                            let _ = work.await;
                            return;
                        }
                    },
                }
            };
            match result {
                Ok(Ok(Some(addon))) => {
                    // Too late to cancel it. The user can delete it like any other.
                    delete = false;
                    (self.report)(DownloadEvent::Addon(Box::new(addon)));
                    self.set_state(&item, ModelState::Installed);
                }
                Ok(Err(Failure::Temporary(message) | Failure::Permanent(message))) => {
                    self.set_state(&item, ModelState::Failed { message });
                }
                Ok(Ok(None) | Err(Failure::Stopped)) => self.settle(&item, &order),
                Err(e) => {
                    let message = format!("The download stopped unexpectedly: {e}");
                    self.set_state(&item, ModelState::Failed { message });
                }
            }
            if delete {
                self.delete(&item);
            }
            self.refresh_shared();
            if let Some(request) = again {
                self.handle(request);
            }
        }
    }

    /// Handles a request that does not concern the active download.
    fn handle(&mut self, request: Request) {
        let item = request.item();
        let order = match request {
            Request::Model { key, .. } => Order::Model(key),
            Request::Addon(order) => Order::Addon(order),
            Request::Pause(item) => {
                if let Some(order) = self.unqueue(&item) {
                    self.settle(&item, &order);
                }
                return;
            }
            Request::Delete(item) => {
                self.unqueue(&item);
                self.delete(&item);
                self.refresh_shared();
                return;
            }
        };
        let known = !matches!(&item, Item::Model(id) if self.catalog.get(id).is_none());
        if known && !self.is_active(&item) {
            self.set_state(&item, ModelState::Waiting);
            self.queue.push_back((item, order));
        }
    }

    fn unqueue(&mut self, item: &Item) -> Option<Order> {
        let position = self.queue.iter().position(|(queued, _)| queued == item)?;
        self.queue.remove(position).map(|(_, order)| order)
    }

    fn sources(&self, item: &Item, order: &Order) -> Option<(Vec<Source>, Option<AddonOrder>)> {
        match (item, order) {
            (Item::Addon(_), Order::Addon(order)) => {
                Some((vec![Source::of_addon(order, &self.models)], Some((**order).clone())))
            }
            (Item::Model(id), Order::Model(key)) => {
                let model = self.catalog.get(id)?;
                Some((Source::of_model(model, key.as_ref(), &self.models, &self.hub_url), None))
            }
            _ => None,
        }
    }

    fn delete(&mut self, item: &Item) {
        match item {
            Item::Model(id) => self.delete_model(id),
            Item::Addon(source) => {
                let deleted = [AddonKind::Lora, AddonKind::Checkpoint]
                    .map(|kind| files::remove(&partial_addon(source, kind, &self.models)));
                let state = match deleted.into_iter().find_map(Result::err) {
                    Some(e) => {
                        ModelState::Failed { message: format!("It could not be deleted: {e}") }
                    }
                    None => ModelState::Missing,
                };
                self.set_state(item, state);
            }
        }
    }

    /// Deletes the model's files, except those another installed or active model uses.
    fn delete_model(&mut self, id: &str) {
        let Some(model) = self.catalog.get(id) else { return };
        let is_active = |id: &str| self.is_active(&Item::Model(id.to_owned()));
        let needed: Vec<&Path> = self
            .catalog
            .models
            .iter()
            .filter(|m| m.id != id && (m.is_installed(&self.models) || is_active(&m.id)))
            .flat_map(|m| m.files.iter().map(|f| f.dest.as_path()))
            .collect();
        let mut failure = None;
        for file in model.files.iter().filter(|f| !needed.contains(&f.dest.as_path())) {
            for path in [file.full_path(&self.models), file.partial_path(&self.models)] {
                if let Err(e) = files::remove(&path) {
                    failure = Some(format!("{} could not be deleted: {e}", path.display()));
                }
            }
        }
        match failure {
            Some(message) => {
                self.set_state(&Item::Model(id.to_owned()), ModelState::Failed { message });
            }
            // Even if shared files remain, this model is gone for the user.
            None => self.settle_model(id),
        }
    }

    fn is_active(&self, item: &Item) -> bool {
        matches!(
            self.states.get(item),
            Some(ModelState::Downloading { .. } | ModelState::Verifying | ModelState::Waiting)
        )
    }

    /// Reports the state of an item that is not being worked on any more.
    fn settle(&mut self, item: &Item, order: &Order) {
        match (item, order) {
            (Item::Addon(source), Order::Addon(order)) => {
                let done = length(&partial_addon(source, order.addon.kind, &self.models));
                let paused = ModelState::Paused { done, total: order.addon.size };
                self.set_state(item, if done == 0 { ModelState::Missing } else { paused });
            }
            (Item::Model(id), _) => self.settle_model(id),
            _ => {}
        }
    }

    fn settle_model(&mut self, id: &str) {
        if let Some(model) = self.catalog.get(id) {
            let state = resting_state(model, &self.models);
            self.set_state(&Item::Model(id.to_owned()), state);
        }
    }

    /// A finished or deleted file may belong to several models.
    fn refresh_shared(&mut self) {
        let catalog = self.catalog.clone();
        for model in &catalog.models {
            let item = Item::Model(model.id.clone());
            let failed = matches!(self.states.get(&item), Some(ModelState::Failed { .. }));
            if !failed && !self.is_active(&item) {
                self.settle_model(&model.id);
            }
        }
    }

    fn set_state(&mut self, item: &Item, state: ModelState) {
        if self.states.get(item) != Some(&state) {
            self.states.insert(item.clone(), state.clone());
            (self.report)(DownloadEvent::State(item.clone(), state));
        }
    }
}

impl Request {
    fn item(&self) -> Item {
        match self {
            Self::Model { id, .. } => Item::Model(id.clone()),
            Self::Addon(order) => Item::Addon(order.source.clone()),
            Self::Pause(item) | Self::Delete(item) => item.clone(),
        }
    }
}

/// One file on a server.
#[derive(Debug, Clone)]
struct Source {
    /// For messages.
    name: String,
    url: String,
    access: Access,
    partial: PathBuf,
    /// Where a catalogue file belongs. Add-ons find their name after the download.
    target: Option<PathBuf>,
    size: u64,
    sha256: String,
}

#[derive(Debug, Clone)]
enum Access {
    /// No key is sent.
    Open,
    /// A catalogue model whose licence must be accepted first.
    Gated(Option<Secret>),
    Host(Host),
}

impl Access {
    fn key(&self) -> Option<&Secret> {
        match self {
            Self::Open => None,
            Self::Gated(key) => key.as_ref(),
            Self::Host(host) => host.key.as_ref(),
        }
    }

    /// Tells the user how to get access after an answer with this status.
    fn advice(&self, status: StatusCode) -> Option<String> {
        match (self, status) {
            (Self::Gated(_), StatusCode::UNAUTHORIZED) => Some(
                "This model needs a Hugging Face key. Accept the licence on its page, then save a \
                 key in Settings."
                    .into(),
            ),
            (Self::Gated(_), StatusCode::FORBIDDEN) => Some(
                "Hugging Face knows your key but does not give access to this model yet. Accept \
                 the licence on the model's page with the same account. If you already did, create \
                 a key that may read gated models and save it in Settings."
                    .into(),
            ),
            (Self::Host(host), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
                Some(needs_key(host))
            }
            _ => None,
        }
    }
}

impl Source {
    fn of_model(model: &Model, key: Option<&Secret>, models: &Path, hub_url: &str) -> Vec<Self> {
        let access = if model.gated { Access::Gated(key.cloned()) } else { Access::Open };
        let source = |file: &lp_core::ModelFile| Self {
            name: file.path.clone(),
            url: model.url(file).replacen(HUB, hub_url, 1),
            access: access.clone(),
            partial: file.partial_path(models),
            target: Some(file.full_path(models)),
            size: file.size,
            sha256: file.sha256.clone(),
        };
        model.files.iter().map(source).collect()
    }

    fn of_addon(order: &AddonOrder, models: &Path) -> Self {
        Self {
            name: order.addon.name.clone(),
            url: order.host.url(&format!("/api/download/models/{}", order.source.version)),
            access: Access::Host(order.host.clone()),
            partial: partial_addon(&order.source, order.addon.kind, models),
            target: None,
            size: order.addon.size,
            sha256: order.sha256.clone(),
        }
    }

    fn is_installed(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| std::fs::metadata(target).is_ok_and(|m| m.len() == self.size))
    }

    fn bytes_present(&self) -> u64 {
        if self.is_installed() { self.size } else { length(&self.partial).min(self.size) }
    }

    fn wrong_content(&self) -> Failure {
        Failure::Permanent(format!(
            "{} was damaged on the way and has been deleted. Download it again.",
            self.name
        ))
    }
}

/// The name depends only on the source, so that a download can be continued or deleted after a
/// restart of the app.
fn partial_addon(source: &AddonSource, kind: AddonKind, models: &Path) -> PathBuf {
    let host = source.host.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "_");
    let name = format!("{host}-{}-{}.part", source.model, source.version);
    models.join(kind.folder()).join(name)
}

/// The download of one item.
struct Transfer {
    web: Web,
    retry_delay: Duration,
    catalog: Arc<Catalog>,
    models: PathBuf,
    previews: PathBuf,
    sources: Vec<Source>,
    addon: Option<AddonOrder>,
    progress: mpsc::UnboundedSender<ModelState>,
    stopped: watch::Receiver<bool>,
    speed: Speed,
    last_report: Option<Instant>,
}

impl Transfer {
    /// Returns the finished add-on if it is one.
    async fn run(mut self) -> Result<Option<Addon>, Failure> {
        self.check_space()?;
        for source in self.sources.clone() {
            if source.is_installed() {
                continue;
            }
            self.fetch(&source).await?;
            self.verify(&source).await?;
            if let Some(target) = &source.target {
                std::fs::rename(&source.partial, target).map_err(disk_error)?;
            } else if let Some(order) = self.addon.take() {
                return self.install_addon(order, &source.partial).await.map(Some);
            }
        }
        Ok(None)
    }

    fn check_space(&self) -> Result<(), Failure> {
        std::fs::create_dir_all(&self.models)
            .map_err(|e| Failure::Permanent(format!("The models folder is not usable: {e}")))?;
        let missing = self.total() - self.present();
        check_space(&self.models, missing).map_err(Failure::Permanent)
    }

    fn total(&self) -> u64 {
        self.sources.iter().map(|source| source.size).sum()
    }

    fn present(&self) -> u64 {
        self.sources.iter().map(Source::bytes_present).sum()
    }

    /// Completes the partial file. Attempts are only counted while nothing arrives.
    async fn fetch(&mut self, source: &Source) -> Result<(), Failure> {
        let partial = &source.partial;
        let folder = partial.parent().expect("the path has a folder");
        std::fs::create_dir_all(folder).map_err(disk_error)?;
        let mut attempt = 0;
        while length(partial) != source.size {
            let before = length(partial);
            match self.attempt(source).await {
                Err(Failure::Temporary(reason)) => {
                    attempt = if length(partial) > before { 1 } else { attempt + 1 };
                    if attempt >= MAX_ATTEMPTS {
                        return Err(Failure::Permanent(format!(
                            "The download failed: {reason}. Try again later; it continues where \
                             it stopped."
                        )));
                    }
                    tracing::warn!("download attempt failed: {reason}");
                    let delay = self.retry_delay * 2u32.pow(attempt - 1);
                    tokio::select! {
                        () = tokio::time::sleep(delay) => {}
                        () = stop_requested(&mut self.stopped) => return Err(Failure::Stopped),
                    }
                }
                result => result?,
            }
        }
        Ok(())
    }

    /// Always starts at the original address, because the one it redirects to can expire.
    async fn attempt(&mut self, source: &Source) -> Result<(), Failure> {
        let partial = &source.partial;
        let mut have = length(partial);
        if have > source.size {
            files::remove(partial).map_err(disk_error)?;
            have = 0;
        }
        self.report(source, have, true);
        let mut stopped = self.stopped.clone();
        let from = (have > 0).then_some(have);
        let mut answer = tokio::select! {
            answer = self.web.get(&source.url, source.access.key(), from) => answer?,
            () = stop_requested(&mut stopped) => return Err(Failure::Stopped),
        };
        let is_storage =
            reqwest::Url::parse(&source.url).is_ok_and(|url| url.origin() != answer.url().origin());
        match answer.status() {
            // Some hosts show their login page instead of an error.
            StatusCode::OK if matches!(source.access, Access::Host(_)) && is_web_page(&answer) => {
                let advice = source.access.advice(StatusCode::UNAUTHORIZED);
                return Err(Failure::Permanent(advice.unwrap_or_default()));
            }
            StatusCode::PARTIAL_CONTENT if range_start(&answer) == Some(have) => {}
            // The server sends the whole file.
            StatusCode::OK => have = 0,
            // The partial file does not fit the file on the server, so start again.
            StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE => {
                files::remove(partial).map_err(disk_error)?;
                return Err(Failure::Temporary("the server could not resume the file".into()));
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if is_storage => {
                return Err(Failure::Temporary("the download link has expired".into()));
            }
            status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
                return Err(Failure::Temporary(format!("the server answered {status}")));
            }
            status => {
                let name = &source.name;
                return Err(Failure::Permanent(
                    source
                        .access
                        .advice(status)
                        .unwrap_or_else(|| format!("The server refused to send {name}: {status}.")),
                ));
            }
        }
        let mut output =
            OpenOptions::new().create(true).append(true).open(partial).map_err(disk_error)?;
        output.set_len(have).map_err(disk_error)?;
        loop {
            let chunk = tokio::select! {
                chunk = answer.chunk() => chunk.map_err(WebError::from)?,
                () = stop_requested(&mut stopped) => return Err(Failure::Stopped),
            };
            let Some(chunk) = chunk else { break };
            have += chunk.len() as u64;
            if have > source.size {
                drop(output);
                files::remove(partial).map_err(disk_error)?;
                return Err(source.wrong_content());
            }
            // Chunks are small and go to the page cache, so this does not hold up other tasks.
            output.write_all(&chunk).map_err(disk_error)?;
            self.speed.add(Instant::now(), chunk.len() as u64);
            self.report(source, have, false);
        }
        if have < source.size {
            return Err(Failure::Temporary("the connection ended early".into()));
        }
        Ok(())
    }

    /// Checks the finished partial file.
    async fn verify(&mut self, source: &Source) -> Result<(), Failure> {
        let _ = self.progress.send(ModelState::Verifying);
        let (path, stopped) = (source.partial.clone(), self.stopped.clone());
        let hash = tokio::task::spawn_blocking(move || files::sha256(&path, &stopped))
            .await
            .map_err(|e| Failure::Permanent(e.to_string()))?
            .map_err(disk_error)?
            .ok_or(Failure::Stopped)?;
        if !hash.eq_ignore_ascii_case(&source.sha256) {
            files::remove(&source.partial).map_err(disk_error)?;
            return Err(source.wrong_content());
        }
        Ok(())
    }

    /// Gives a checked add-on its final name and picture.
    async fn install_addon(&self, order: AddonOrder, partial: &Path) -> Result<Addon, Failure> {
        let AddonOrder { mut addon, sha256, file_name, picture, .. } = order;
        if let Err(e) = Header::read(partial) {
            tracing::warn!("{}: {e}", addon.name);
            files::remove(partial).map_err(disk_error)?;
            let message = format!("{} is not a usable model file and was deleted.", addon.name);
            return Err(Failure::Permanent(message));
        }
        let mut stopped = self.stopped.clone();
        addon.preview = tokio::select! {
            preview = addons::save_preview(&self.web, &self.previews, picture, &sha256) => preview,
            () = stop_requested(&mut stopped) => None,
        };
        addon.file = addons::place(partial, addon.kind, &file_name, &self.models, &self.catalog)
            .map_err(disk_error)?;
        addon.sha256 = Some(sha256);
        Ok(addon)
    }

    fn report(&mut self, source: &Source, file_done: u64, now_please: bool) {
        let now = Instant::now();
        if !now_please && self.last_report.is_some_and(|last| now < last + REPORT_INTERVAL) {
            return;
        }
        self.last_report = Some(now);
        let others = self.present() - source.bytes_present();
        let _ = self.progress.send(ModelState::Downloading {
            done: others + file_done,
            total: self.total(),
            bytes_per_second: self.speed.per_second(now),
        });
    }
}

/// Fails if `bytes` more would fill the disk.
pub fn check_space(folder: &Path, bytes: u64) -> Result<(), String> {
    let needed = bytes.saturating_add(SPARE_BYTES);
    match files::free_bytes(folder) {
        Some(free) if free < needed => Err(format!(
            "Not enough disk space: {:.1} GB needed, {:.1} GB free.",
            needed as f64 / 1e9,
            free as f64 / 1e9
        )),
        _ => Ok(()),
    }
}

fn disk_error(e: std::io::Error) -> Failure {
    Failure::Permanent(format!("The file could not be written: {e}"))
}

/// First byte of "bytes 100-199/200".
fn range_start(answer: &reqwest::Response) -> Option<u64> {
    let range = answer.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    range.strip_prefix("bytes ")?.split('-').next()?.parse().ok()
}

fn is_web_page(answer: &reqwest::Response) -> bool {
    let kind = answer.headers().get(CONTENT_TYPE).and_then(|kind| kind.to_str().ok());
    kind.is_some_and(|kind| kind.starts_with("text/html"))
}

/// Average speed over the last seconds.
#[derive(Default)]
struct Speed {
    samples: VecDeque<(Instant, u64)>,
}

impl Speed {
    fn add(&mut self, now: Instant, bytes: u64) {
        self.samples.push_back((now, bytes));
    }

    fn per_second(&mut self, now: Instant) -> u64 {
        while self.samples.front().is_some_and(|(at, _)| now - *at > SPEED_WINDOW) {
            self.samples.pop_front();
        }
        let Some((first, _)) = self.samples.front() else { return 0 };
        let bytes: u64 = self.samples.iter().map(|(_, bytes)| bytes).sum();
        // The first moments would otherwise give absurd values.
        (bytes as f64 / (now - *first).as_secs_f64().max(0.5)) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_an_average_of_recent_chunks() {
        let start = Instant::now();
        let mut speed = Speed::default();
        assert_eq!(speed.per_second(start), 0);
        for second in 0..10 {
            speed.add(start + Duration::from_secs(second), 1000);
        }
        let rate = speed.per_second(start + Duration::from_secs(9));
        assert!((1000..1400).contains(&rate), "{rate}");
        assert_eq!(speed.per_second(start + Duration::from_secs(60)), 0);
    }
}
