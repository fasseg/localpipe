//! Runs one job from its settings to files in the library.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs::DirEntry;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lp_core::api::{Event, Notice, NoticeLevel, Progress};
use lp_core::training::TEST;
use lp_core::{
    AddonKind, Catalog, ErrorKind, Job, JobError, JobSpec, LoraUse, ParamValue, ProjectPaths,
    TrainingId, asset, material, training,
};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};

use crate::addons;
use crate::backend::training_commands::{entries, job_folder as job_folder_of};
use crate::client::{Client, ClientError, EngineMessage};
use crate::download::check_space;
use crate::errors::{self, error, invalid, other};
use crate::files;
use crate::outputs;
use crate::process::Log;
use crate::progress::{Throttle, Tracker};
use crate::safetensors::Header;
use crate::upright;
use crate::workflow::{Template, Workflow, check_checkpoint, check_lora};

/// Name of the output that is shown for a job.
const MAIN_OUTPUT: &str = "image";
/// Name of the output of workflows that make a 3D model.
const MODEL_OUTPUT: &str = "model";
/// The workflows that also exist as a draft.
const FULL_MODELS: [&str; 2] = ["image_to_3d", "image_to_3d_pixal"];
/// Folder for the images of all jobs inside the engine's input folder.
const SHARED_INPUTS: &str = "localpipe";
/// More than any job uses, because the newest ones may belong to the running job.
const KEPT_INPUTS: usize = 32;
/// Size of a LoRA for Z-Image, for each unit of its rank.
const BYTES_PER_RANK: u64 = 3_900_000;
const QUEUE_CHECK: Duration = Duration::from_secs(2);

pub struct JobRunner {
    pub paths: ProjectPaths,
    pub catalog: Arc<Catalog>,
    pub client: Client,
    pub log: Log,
    pub events: mpsc::UnboundedSender<Event>,
    pub job: Job,
    /// Unload everything before the job starts.
    pub free_first: bool,
    /// Becomes true when the user cancels. The result no longer matters then, but the runner still
    /// waits until the engine is free again.
    pub cancelled: watch::Receiver<bool>,
    pub connection_grace: Duration,
}

impl JobRunner {
    /// Returns the outputs relative to the library.
    pub async fn run(mut self) -> Result<Vec<PathBuf>, JobError> {
        let result = self.run_steps().await;
        remove_leftovers(&self.paths, &job_folder(&self.job));
        result
    }

    async fn run_steps(&mut self) -> Result<Vec<PathBuf>, JobError> {
        let workflow = self.prepare()?;
        let record = match self.execute(&workflow).await {
            Ok(record) => record,
            Err(cause) => return Err(self.engine_error(cause).await),
        };
        if *self.cancelled.borrow() {
            return Ok(vec![]);
        }
        self.report_unsuitable_loras();
        self.check(&record, &workflow)?;
        if self.job.spec.training.is_some() && self.job.spec.workflow != TEST {
            // The nodes have written everything to the folder of the training.
            return Ok(vec![]);
        }
        let (paths, job) = (self.paths.clone(), self.job.id);
        let leans = asset::CAMERA_POSE.contains(&self.job.spec.workflow.as_str());
        tokio::task::spawn_blocking(move || {
            collect(&paths, job, &workflow, &record["outputs"], leans)
        })
        .await
        .map_err(|e| other("The result could not be saved.", e))?
    }

    fn prepare(&self) -> Result<Workflow, JobError> {
        let spec = &self.job.spec;
        let models = self.paths.models();
        let template = Template::load(&self.paths.workflows(), &spec.workflow)?;
        for id in &template.models {
            let model = self
                .catalog
                .get(id)
                .ok_or_else(|| invalid(format!("The model \"{id}\" is not in the catalogue.")))?;
            if !model.is_installed(&models) {
                let message = format!("The model {} is missing. Download it first.", model.name);
                return Err(error(ErrorKind::ModelMissing, message, None));
            }
        }
        if let Some(checkpoint) = template.checkpoint(spec) {
            check_checkpoint(&models, checkpoint)?;
        }
        for lora in &spec.loras {
            check_lora(&models, lora)?;
        }
        let mut workflow = match spec.training {
            Some(training) if spec.workflow != TEST => {
                template.fill(&self.with_folders(training)?)?
            }
            _ => template.fill(spec)?,
        };
        let folder = job_folder(&self.job);
        remove_leftovers(&self.paths, &folder);
        workflow.save_into(&folder);
        self.stage_images(&mut workflow)?;
        Ok(workflow)
    }

    /// The nodes for trainings read and write the library themselves.
    fn with_folders(&self, training: TrainingId) -> Result<JobSpec, JobError> {
        let mut spec = self.job.spec.clone();
        let library = self.paths.library();
        for entry in entries(&spec) {
            outputs::file_inside(&library, Path::new(&entry.file)).map_err(|e| {
                let message = "One of the pictures of this training is missing. Remove it from the \
                               training and add it again.";
                error(ErrorKind::InvalidWorkflow, message, Some(format!("{}: {e}", entry.file)))
            })?;
        }
        let folder = job_folder_of(&self.paths, training, self.job.id);
        std::fs::create_dir_all(&folder).map_err(errors::not_saved)?;
        if let Some(ParamValue::Int(rank)) = spec.params.get("rank") {
            // The stages and twice the same for the state, which is saved next to the old one.
            let bytes = rank.unsigned_abs() * BYTES_PER_RANK * 10;
            check_space(&folder, bytes).map_err(invalid)?;
        }
        for (name, path) in [("library", &library), ("folder", &folder)] {
            let path = path.to_str().ok_or_else(|| {
                invalid("The folder of the library has a name that the engine cannot use.")
            })?;
            spec.params.insert(name.into(), ParamValue::Text(path.into()));
        }
        Ok(spec)
    }

    fn memory_advice(&self, workflow: &Workflow) -> &'static str {
        let spec = &self.job.spec;
        if training::is_run(&self.job) {
            return errors::TRAINING_MEMORY_ADVICE;
        }
        if let Some(size) = material::MAPS.iter().position(|name| *name == spec.workflow) {
            // The second one doubles the size of the texture.
            return errors::maps_memory_advice(size == 1);
        }
        if !workflow.outputs.contains_key(MODEL_OUTPUT) {
            return errors::picture_memory_advice(spec.low_memory);
        }
        errors::model_memory_advice(FULL_MODELS.contains(&spec.workflow.as_str()))
    }

    /// The engine only loads images from its input folder. They are named after their content, so
    /// that the engine can reuse its earlier steps for another job with the same image.
    fn stage_images(&self, workflow: &mut Workflow) -> Result<(), JobError> {
        let folder = self.paths.engine_base().join("input").join(SHARED_INPUTS);
        for (_, image) in workflow.input_images() {
            let chosen = image.as_str().unwrap_or_default();
            if chosen.is_empty() {
                return Err(invalid("Choose an image first."));
            }
            // Absolute paths stay as they are; others are outputs of earlier jobs.
            let source = self.paths.library().join(chosen);
            let name = stage_image(&source, &folder, &self.cancelled).map_err(|e| {
                let message = "The chosen image could not be read. Choose another one.";
                let detail = format!("{}: {e}", source.display());
                error(ErrorKind::InvalidWorkflow, message, Some(detail))
            })?;
            // A cancelled job is not sent to the engine.
            let Some(name) = name else { return Ok(()) };
            *image = format!("{SHARED_INPUTS}/{name}").into();
        }
        remove_old_inputs(&folder);
        Ok(())
    }

    /// Submits the graph and follows it to its end. Returns the engine's record of the job.
    async fn execute(&mut self, workflow: &Workflow) -> Result<Value, ClientError> {
        if self.free_first {
            self.client.free_and_wait().await?;
        }
        if *self.cancelled.borrow() {
            return Ok(Value::Null);
        }
        self.log.take_unused_lora_keys();
        let client_id = job_folder(&self.job);
        let mut socket = self.client.connect(&client_id).await?;
        let prompt = self.client.submit(&client_id, &workflow.graph).await?;

        let mut tracker = Tracker::new(self.job.id, workflow.titles());
        let mut reporter = Reporter::new(self.events.clone(), self.cancelled.clone(), self.job.id);
        let mut queue_check = interval(QUEUE_CHECK);
        queue_check.set_missed_tick_behavior(MissedTickBehavior::Delay);
        queue_check.tick().await;
        let mut cancel_sent = false;
        loop {
            let due = reporter.due();
            tokio::select! {
                message = socket.next(&prompt) => match message {
                    Some(EngineMessage::Cached(nodes)) => tracker.cached(nodes),
                    Some(EngineMessage::Progress(nodes)) => {
                        if let Some(progress) = tracker.update(&nodes) {
                            reporter.progress(progress);
                        }
                    }
                    Some(EngineMessage::Preview(image)) => reporter.preview(image),
                    Some(EngineMessage::Ended) => break,
                    None => return Err(ClientError::Disconnected),
                },
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    reporter.flush();
                }
                changed = self.cancelled.changed(), if !cancel_sent => {
                    cancel_sent = true;
                    if changed.is_ok() {
                        self.client.cancel(&prompt).await?;
                    }
                }
                // Covers a job that was cancelled before it ran, because no message is sent then.
                _ = queue_check.tick() => {
                    if !self.client.is_active(&prompt).await? {
                        break;
                    }
                }
            }
        }
        reporter.flush();
        Ok(self.client.history(&prompt).await?.unwrap_or(Value::Null))
    }

    /// The engine only writes to its log when a LoRA was made for another model.
    fn report_unsuitable_loras(&self) {
        let unused: HashSet<String> = self.log.take_unused_lora_keys().into_iter().collect();
        if unused.is_empty() {
            return;
        }
        let loras = &self.job.spec.loras;
        let models = self.paths.models();
        let is_unsuitable = |lora: &&LoraUse| {
            let path = addons::path(&models, AddonKind::Lora, &lora.file);
            let Ok(header) = Header::read(&path) else { return false };
            // The engine renames the parts of some formats, so with one LoRA all lines count.
            let count = match loras.len() {
                1 => unused.len(),
                _ => header.names().filter(|name| unused.contains(*name)).count(),
            };
            // A few unused parts are normal.
            count * 2 > header.names().len()
        };
        let names: Vec<String> = loras
            .iter()
            .filter(is_unsuitable)
            .map(|lora| format!("\"{}\"", addons::name_from_file(&lora.file)))
            .collect();
        if names.is_empty() {
            return;
        }
        let text = format!(
            "The LoRA {} does not match this model and had little or no effect. Choose one that \
             was made for this model.",
            names.join(" and ")
        );
        let _ = self.events.send(Event::Notice(Notice { level: NoticeLevel::Warning, text }));
    }

    /// A failed connection usually means that the engine process has died. The backend notices
    /// that itself and ends this task while it waits here.
    async fn engine_error(&self, cause: ClientError) -> JobError {
        if let ClientError::Rejected(answer) = cause {
            return errors::rejected(&answer);
        }
        tokio::time::sleep(self.connection_grace).await;
        other("The connection to the engine was lost. Restart the engine and try again.", cause)
    }

    fn check(&self, record: &Value, workflow: &Workflow) -> Result<(), JobError> {
        if record["status"]["completed"] == true {
            return Ok(());
        }
        let failure = record["status"]["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|message| message[0] == "execution_error")
            .map(|message| &message[1]);
        let Some(failure) = failure else {
            return Err(other("The engine ended this job early. Try again.", &record["status"]));
        };
        let titles = workflow.titles();
        let node = failure["node_id"].as_str().unwrap_or_default();
        let stage = titles.get(node).map_or("unknown", String::as_str);
        Err(errors::execution(failure, stage, self.memory_advice(workflow)))
    }
}

/// Copies every output of the job into the library, the main image first. A job that did not make
/// all of them has failed. A model that `leans` is straightened before.
fn collect(
    paths: &ProjectPaths,
    job: i64,
    workflow: &Workflow,
    saved: &Value,
    leans: bool,
) -> Result<Vec<PathBuf>, JobError> {
    let output_folder = paths.engine_base().join("output");
    let mut outputs: Vec<(&String, &String)> = workflow.outputs.iter().collect();
    outputs.sort_by_key(|(name, _)| *name != MAIN_OUTPUT);
    let incomplete =
        |detail: String| other("The engine finished without a complete result. Try again.", detail);
    let mut files = vec![];
    for (name, node) in outputs {
        let of_node =
            outputs::saved_files(saved, node, &output_folder).map_err(errors::not_saved)?;
        if of_node.is_empty() {
            return Err(incomplete(format!("nothing was saved for \"{name}\": {saved}")));
        }
        if leans && name == MODEL_OUTPUT {
            of_node.iter().for_each(|file| upright::straighten(file));
        }
        files.extend(of_node.into_iter().map(|file| (name.as_str(), file)));
    }
    if files.is_empty() {
        return Err(incomplete("the workflow has no outputs".into()));
    }
    outputs::add_all_to_library(&paths.library(), job, files).map_err(errors::not_saved)
}

/// Copies an image to `<sha256>.<extension>` and returns that name, or None if it was stopped. The
/// file always ends up as the newest one in the folder.
fn stage_image(
    source: &Path,
    folder: &Path,
    stopped: &watch::Receiver<bool>,
) -> io::Result<Option<String>> {
    std::fs::create_dir_all(folder)?;
    let temporary = folder.join("next.part");
    let Some(hash) = files::copy(source, &temporary, stopped)? else { return Ok(None) };
    let name = match source.extension() {
        Some(extension) => format!("{hash}.{}", extension.to_string_lossy()),
        None => hash,
    };
    std::fs::rename(&temporary, folder.join(&name))?;
    Ok(Some(name))
}

/// Keeps the newest images.
fn remove_old_inputs(folder: &Path) {
    let changed = |file: &DirEntry| file.metadata().and_then(|data| data.modified()).ok();
    let mut files: Vec<DirEntry> =
        std::fs::read_dir(folder).into_iter().flatten().flatten().collect();
    files.sort_by_cached_key(|file| Reverse(changed(file)));
    for file in files.iter().skip(KEPT_INPUTS) {
        let _ = std::fs::remove_file(file.path());
    }
}

/// Name of the job's own folder inside the engine's output folder.
fn job_folder(job: &Job) -> String {
    format!("job-{}", job.id)
}

fn remove_leftovers(paths: &ProjectPaths, folder: &str) {
    let _ = std::fs::remove_dir_all(paths.engine_base().join("output").join(folder));
}

/// Sends progress and previews to the UI at a limited rate, but always the last of each stage.
struct Reporter {
    events: mpsc::UnboundedSender<Event>,
    cancelled: watch::Receiver<bool>,
    job: i64,
    stage: String,
    progress: Throttle<Progress>,
    preview: Throttle<Arc<[u8]>>,
}

impl Reporter {
    fn new(
        events: mpsc::UnboundedSender<Event>,
        cancelled: watch::Receiver<bool>,
        job: i64,
    ) -> Self {
        let (progress, preview) = (Throttle::new(), Throttle::new());
        Self { events, cancelled, job, stage: String::new(), progress, preview }
    }

    fn progress(&mut self, progress: Progress) {
        if progress.stage != self.stage {
            self.flush();
            self.stage.clone_from(&progress.stage);
        }
        if let Some(progress) = self.progress.offer(progress, Instant::now()) {
            self.send(Event::Progress(progress));
        }
    }

    fn preview(&mut self, image: Arc<[u8]>) {
        if let Some(image) = self.preview.offer(image, Instant::now()) {
            self.send(Event::Preview { job: self.job, image });
        }
    }

    fn due(&self) -> Option<Instant> {
        [self.progress.due(), self.preview.due()].into_iter().flatten().min()
    }

    fn flush(&mut self) {
        let now = Instant::now();
        if let Some(progress) = self.progress.flush(now) {
            self.send(Event::Progress(progress));
        }
        if let Some(image) = self.preview.flush(now) {
            self.send(Event::Preview { job: self.job, image });
        }
    }

    fn send(&self, event: Event) {
        if !*self.cancelled.borrow() {
            let _ = self.events.send(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn images_are_staged_by_content_and_old_ones_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let (source, folder) = (dir.path().join("a.png"), dir.path().join("input"));
        let (_stop, stopped) = watch::channel(false);
        let stage = |content: &str| {
            std::fs::write(&source, content).unwrap();
            stage_image(&source, &folder, &stopped).unwrap().unwrap()
        };
        let first = stage("first");
        for number in 0..KEPT_INPUTS + 3 {
            stage(&number.to_string());
        }
        assert_eq!(stage("first"), first, "the same image has the same name");
        remove_old_inputs(&folder);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), KEPT_INPUTS);
        assert_eq!(std::fs::read_to_string(folder.join(first)).unwrap(), "first");
    }

    #[test]
    fn only_leaning_models_are_straightened() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ProjectPaths::new(dir.path());
        let output = paths.engine_base().join("output");
        std::fs::create_dir_all(&output).unwrap();
        let glb = upright::tests::leaning_glb();
        let outputs = [(MODEL_OUTPUT.to_owned(), "save".to_owned())].into();
        let workflow = Workflow { graph: serde_json::Map::new(), outputs };
        let entry = json!({"filename": "a.glb", "subfolder": "", "type": "output"});
        let saved = json!({"save": {"3d": [entry]}});
        for leans in [false, true] {
            std::fs::write(output.join("a.glb"), &glb).unwrap();
            let files = collect(&paths, 1, &workflow, &saved, leans).unwrap();
            let kept = std::fs::read(paths.library().join(&files[0])).unwrap() == glb;
            assert_eq!(kept, !leans);
        }
    }
}
