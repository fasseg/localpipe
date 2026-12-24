//! LoRAs that the user makes: their data, the stages of each run, test pictures and keeping one.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use lp_core::api::{Event, NoticeLevel};
use lp_core::training::{self, DESCRIBE, Entry, Kept, Stage, TEXTS_FILE, run_folder};
use lp_core::{
    Addon, AddonKind, Family, Job, JobId, JobSpec, JobStatus, ParamValue, ProjectPaths, Training,
    TrainingId,
};

use super::{Backend, Message};
use crate::addons::{self, Key};
use crate::files;
use crate::outputs;

/// Marks the folder of a training that was deleted while the engine still wrote into it.
const DELETED: &str = ".deleted";

/// The answer to `KeepStage`.
pub struct KeptStage {
    training: TrainingId,
    stage: Stage,
    preview: Option<PathBuf>,
    result: Result<Option<Addon>, String>,
}

pub fn folder(paths: &ProjectPaths, training: TrainingId) -> PathBuf {
    paths.trainings().join(training.to_string())
}

/// What a job of a training writes.
pub fn job_folder(paths: &ProjectPaths, training: TrainingId, job: JobId) -> PathBuf {
    folder(paths, training).join(run_folder(job))
}

impl Backend {
    /// Reads the trainings, and finishes deleting those that the app was closed over.
    pub(super) fn load_trainings(&mut self, jobs: &[Job]) {
        for training in self.stored(self.store.trainings()).unwrap_or_default() {
            let stages = find_stages(&folder(&self.paths, training.id));
            self.trainings.insert(training.id, Training { stages, ..training });
        }
        let of_jobs = jobs.iter().filter_map(|job| job.spec.training);
        let marked = std::fs::read_dir(self.paths.trainings()).into_iter().flatten().flatten();
        let marked = marked
            .filter(|entry| entry.path().join(DELETED).is_file())
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok());
        let candidates: BTreeSet<TrainingId> = of_jobs.chain(marked).collect();
        for id in candidates {
            // One that is in the database but cannot be read is not lost.
            if self.stored(self.store.has_training(id)) == Some(false) {
                self.clear_training(id);
            }
        }
    }

    pub(super) fn save_training(&mut self, changed: Training) {
        let known = self.trainings.get(&changed.id);
        if known.is_none() && changed.id != 0 {
            // It was deleted.
            return;
        }
        let (kept, stages) =
            known.map(|known| (known.kept.clone(), known.stages.clone())).unwrap_or_default();
        self.keep_training(Training { kept, stages, ..changed });
    }

    /// Saves it as it is.
    fn keep_training(&mut self, training: Training) {
        let Some(Some(id)) = self.stored(self.store.save_training(&training)) else { return };
        let training = Training { id, ..training };
        self.trainings.insert(id, training.clone());
        self.send(Event::Training(training));
    }

    pub(super) fn delete_training(&mut self, id: TrainingId) {
        if self.trainings.remove(&id).is_none() {
            return;
        }
        let folder = folder(&self.paths, id);
        if folder.is_dir()
            && let Err(e) = std::fs::write(folder.join(DELETED), "")
        {
            tracing::warn!("{}: {e}", folder.display());
        }
        self.stored(self.store.delete_training(id));
        self.send(Event::TrainingRemoved(id));
        self.clear_training(id);
    }

    /// Deletes the jobs and files of a training that is gone. While the engine still works on one
    /// of them, the rest waits for its end.
    fn clear_training(&mut self, id: TrainingId) {
        let jobs = self.stored(self.store.jobs()).unwrap_or_default();
        let jobs: Vec<Job> = jobs.into_iter().filter(|j| j.spec.training == Some(id)).collect();
        for job in jobs.iter().filter(|job| !job.status.is_finished()) {
            self.cancel(job.id);
        }
        let running = self.running.as_ref().map(|running| running.id);
        for job in jobs.iter().filter(|job| Some(job.id) != running) {
            self.delete_result(job.id);
        }
        if jobs.iter().any(|job| Some(job.id) == running) {
            return;
        }
        if let Err(e) = std::fs::remove_dir_all(folder(&self.paths, id))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            self.notice(NoticeLevel::Error, format!("The training could not be deleted: {e}"));
        }
    }

    /// Call when the engine is done with a job, whatever became of it.
    pub(super) fn training_job_ended(&mut self, id: JobId) {
        let Ok(job) = self.store.job(id) else { return };
        let Some(owner) = job.spec.training else { return };
        let Some(training) = self.trainings.get(&owner).cloned() else {
            // It may only be unreadable.
            if self.stored(self.store.has_training(owner)) == Some(false) {
                self.clear_training(owner);
            }
            return;
        };
        if job.spec.workflow == DESCRIBE {
            self.take_texts(training, &job);
        } else if training::is_run(&job) {
            let stages = find_stages(&folder(&self.paths, owner));
            let training = Training { stages, ..training };
            self.trainings.insert(owner, training.clone());
            self.send(Event::Training(training.clone()));
            if job.status == JobStatus::Succeeded {
                for spec in training.tests(id) {
                    self.queued(self.store.enqueue(&spec));
                }
            }
        }
    }

    /// Also after a job that was stopped: the pictures that it had finished count.
    fn take_texts(&mut self, mut training: Training, job: &Job) {
        let folder = job_folder(&self.paths, training.id, job.id);
        let answers: Vec<Entry> = std::fs::read(folder.join(TEXTS_FILE))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        if training.take_texts(&entries(&job.spec), &answers) {
            self.keep_training(training);
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    pub(super) fn keep_stage(&mut self, id: TrainingId, stage: Stage, preview: Option<PathBuf>) {
        let Some(training) = self.trainings.get(&id) else { return };
        if training.kept.iter().any(|kept| kept.stage == stage) {
            return self.notice(NoticeLevel::Info, "This one is already among your LoRAs.");
        }
        // The first one gets the plain name, because usually it stays the only one.
        let name = match training.kept.is_empty() {
            true => training.name.clone(),
            false => format!("{} {}", training.name, stage.step),
        };
        let source = job_folder(&self.paths, id, stage.run).join(stage.file_name());
        let (paths, catalog) = (self.paths.clone(), self.catalog.clone());
        let (stopped, inbox) = (self.stop_tasks.subscribe(), self.inbox.clone());
        self.tasks.spawn_blocking(move || {
            let kind = AddonKind::Lora;
            let result = addons::import(&paths, &catalog, kind, &source, Some(&name), &stopped);
            let result = result.map(|addon| addon.map(|addon| Addon { name, ..addon }));
            let hash = result.as_ref().ok().and_then(|addon| addon.as_ref()?.sha256.clone());
            let preview = preview.zip(hash).and_then(|(file, hash)| {
                save_preview(&paths, &file, &hash)
                    .inspect_err(|e| tracing::warn!("{}: {e}", file.display()))
                    .ok()
            });
            let answer = KeptStage { training: id, stage, preview, result };
            let _ = inbox.send(Message::Kept(Box::new(answer)));
        });
    }

    pub(super) fn stage_kept(&mut self, answer: KeptStage) {
        let KeptStage { training: id, stage, preview, result } = answer;
        let addon = match result {
            Ok(Some(addon)) => addon,
            Ok(None) => return,
            Err(message) => return self.notice(NoticeLevel::Error, message),
        };
        let training = self.trainings.get(&id).cloned();
        let trigger = training.as_ref().map_or("", |training| training.trigger.trim());
        let trigger_words = if trigger.is_empty() { vec![] } else { vec![trigger.to_owned()] };
        let (file, name) = (addon.file.clone(), addon.name.clone());
        self.keep_addon(Addon {
            // It learns with Z-Image and is used with Z-Image-Turbo, which are one family.
            family: Some(Family::ZImage),
            version: format!("{} steps", stage.step),
            trigger_words,
            preview,
            ..addon
        });
        if let Some(mut training) = training {
            training.kept.push(Kept { stage, file });
            self.keep_training(training);
        }
        self.notice(NoticeLevel::Info, format!("\"{name}\" is now among your LoRAs."));
    }

    /// The user deleted a LoRA, which can then be kept again.
    pub(super) fn forget_kept(&mut self, (kind, file): &Key) {
        let is_it = |kept: &Kept| *kind == AddonKind::Lora && kept.file == *file;
        let concerned = |training: &&Training| training.kept.iter().any(is_it);
        let changed: Vec<Training> = self.trainings.values().filter(concerned).cloned().collect();
        for mut training in changed {
            training.kept.retain(|kept| !is_it(kept));
            self.keep_training(training);
        }
    }
}

/// The pictures that a job was ordered for.
pub fn entries(spec: &JobSpec) -> Vec<Entry> {
    match spec.params.get("pictures") {
        Some(ParamValue::Text(text)) => serde_json::from_str(text).unwrap_or_default(),
        _ => vec![],
    }
}

/// All stages on disk, by run and step.
fn find_stages(folder: &Path) -> Vec<Stage> {
    let names = |folder: &Path| {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries.filter_map(|entry| entry.file_name().into_string().ok()).collect::<Vec<_>>()
    };
    let runs = names(folder).into_iter();
    let runs = runs.filter_map(|name| name.strip_prefix("run-")?.parse::<JobId>().ok());
    let mut stages: Vec<Stage> = runs
        .flat_map(|run| {
            let files = names(&folder.join(run_folder(run))).into_iter();
            files.filter_map(move |name| Some(Stage { run, step: Stage::step_of(&name)? }))
        })
        .collect();
    stages.sort_unstable();
    stages
}

/// A copy of a test picture that stays when the training is deleted.
fn save_preview(paths: &ProjectPaths, file: &Path, sha256: &str) -> std::io::Result<PathBuf> {
    let source = outputs::file_inside(&paths.library(), file)?;
    let extension = file.extension().unwrap_or_default().to_string_lossy();
    let target = paths.addon_previews().join(format!("{sha256}.{extension}"));
    files::write(&target, &std::fs::read(source)?)?;
    Ok(target)
}
