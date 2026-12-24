//! LoRAs that the user makes, for the demo: invented pictures of an invented person, descriptions,
//! runs that can be paused, and test pictures that get closer to the person with every stage.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use image::{ImageFormat, Rgb, RgbImage};
use lp_core::api::{Event, NoticeLevel, Progress};
use lp_core::training::{
    DESCRIBE, Entry, Kept, Stage, Subject, TEST, TRAIN, TrainingPicture, is_run,
};
use lp_core::{AddonKind, Job, JobId, JobSpec, JobStatus, ParamValue, Training, TrainingId};

use super::art::{encode, scene};
use super::figure::Thing;
use super::{Demo, VRAM_LOADED, now, object};
use crate::state::studio::prepare;

/// Ticks until the models are loaded.
const LOAD: u32 = 10;
/// Ticks for one description.
const READ: u32 = 5;
/// A run is much faster than in reality, so that all of it can be seen.
const STEPS_PER_TICK: u32 = 2;
/// Side of the pictures that are there from the start. They must not hold up the demo.
const SIDE: u32 = 640;
/// Tests are not optimised, and nobody looks at the files that they paint.
const PAINTED: u32 = if cfg!(test) { 96 } else { SIDE };

const NAME: &str = "Mira";
const TRIGGER: &str = "miraxo";
const SHOWN: [&str; 12] = [
    "a woman standing in front of misty hills, arms spread, seen from the front",
    "a woman in the last light of the day, full body",
    "a woman above a wide valley, calm expression, soft light",
    "a woman in front of blue mountains, morning light",
    "a woman under a low sun, wind in the grass",
    "a woman on a ridge at dusk, violet sky",
    "a woman in front of dark hills, arms spread",
    "a woman in hazy light, seen from the front",
    "a woman outdoors, warm evening sky behind her",
    "a woman in front of layered hills, full body",
    "a woman at dawn, pale sky, feet close together",
    "a woman in the fog, only the nearest hill is visible",
];

#[derive(Default)]
pub struct Trainings {
    pub list: Vec<Training>,
    last_id: TrainingId,
    /// The step that each run has reached.
    done: HashMap<JobId, u32>,
    /// What the running job has described until now.
    texts: Vec<Entry>,
}

pub fn number(job: &Job, name: &str) -> u32 {
    match job.spec.params.get(name) {
        Some(ParamValue::Int(value)) => u32::try_from(*value).unwrap_or(0),
        _ => 0,
    }
}

fn entries(job: &Job) -> Vec<Entry> {
    match job.spec.params.get("pictures") {
        Some(ParamValue::Text(text)) => serde_json::from_str(text).unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn hash(text: &str) -> u32 {
    text.bytes().fold(7, |hash, byte| hash.wrapping_mul(31) ^ u32::from(byte))
}

/// The stages that a run has saved when it is at `step`.
fn stages(run: &Job, step: u32) -> impl Iterator<Item = Stage> {
    let (steps, every) = (number(run, "steps"), number(run, "save_every").max(1));
    let id = run.id;
    let saved = move |at: &u32| at.is_multiple_of(every) || *at == steps;
    (1..=step).filter(saved).map(move |step| Stage { run: id, step })
}

fn example_file(index: usize) -> String {
    format!("inputs/mira-{:02}.png", index + 1)
}

/// What the training that is there from the start began with.
pub fn example() -> Training {
    let picture = |(index, text): (usize, &&str)| TrainingPicture {
        file: example_file(index),
        text: (*text).into(),
        size: (SIDE, SIDE),
    };
    Training {
        trigger: TRIGGER.into(),
        pictures: SHOWN.iter().enumerate().map(picture).collect(),
        ..Training::new(NAME.into())
    }
}

/// One of the pictures of [`example`]. `None` for all other files.
pub fn example_picture(file: &str, side: u32) -> Option<RgbImage> {
    let index = (0..SHOWN.len()).find(|index| example_file(*index) == file)?;
    Some(portrait(Subject::Character, hash(NAME), 0, 1.0, 40 + index as u32, side))
}

/// The more steps the LoRA was trained, the more the picture shows what it should.
pub fn test_picture(training: &Training, job: &Job, side: u32) -> RgbImage {
    let lora = job.spec.loras.first();
    let is_used =
        |stage: &&Stage| lora.is_some_and(|lora| lora.file == stage.lora_file(training.id));
    let used = training.stages.iter().find(is_used);
    let of_run = |stage: &&Stage| used.is_some_and(|used| used.run == stage.run);
    let last = training.stages.iter().filter(of_run).map(|stage| stage.step).max();
    let share = |stage: &Stage| stage.step as f32 / last.unwrap_or(1).max(1) as f32;
    let learned = used.map_or(0.0, |stage| (share(stage) * 1.4).min(1.0));
    let prompt = match job.spec.params.get("prompt") {
        Some(ParamValue::Text(prompt)) => prompt.as_str(),
        _ => "",
    };
    let place = hash(prompt) ^ number(job, "seed");
    portrait(training.subject, hash(&training.name), place, learned, place, side)
}

impl Demo {
    /// A training that has ended, with its test pictures.
    pub(super) fn add_example(&mut self) -> anyhow::Result<()> {
        let library = self.paths.library();
        for folder in ["inputs", "images"] {
            std::fs::create_dir_all(library.join(folder))?;
        }
        let save = |file: &Path, picture: &RgbImage| -> anyhow::Result<()> {
            Ok(std::fs::write(library.join(file), encode(picture, ImageFormat::Png)?)?)
        };
        self.trainings.last_id += 1;
        let mut training = Training { id: self.trainings.last_id, ..example() };
        at_once(&training.pictures, &|picture| {
            let image = example_picture(&picture.file, PAINTED).context("not an example")?;
            save(Path::new(&picture.file), &image)
        })?;
        let run = self.ended(training.train().context("the example is not complete")?);
        let steps = number(&run, "steps");
        training.stages = stages(&run, steps).collect();
        self.trainings.done.insert(run.id, steps);
        let tests = training.tests(run.id).into_iter();
        let mut tests: Vec<Job> = tests.map(|spec| self.ended(spec)).collect();
        for job in &mut tests {
            job.outputs = vec![PathBuf::from(format!("images/{}-test.png", job.id))];
        }
        at_once(&tests, &|job| save(&job.outputs[0], &test_picture(&training, job, PAINTED)))?;
        self.jobs.push(run);
        self.jobs.extend(tests);
        self.trainings.list.push(training);
        Ok(())
    }

    /// A job from before the demo was started.
    fn ended(&mut self, spec: JobSpec) -> Job {
        let id = self.next_id;
        self.next_id += 1;
        Job {
            id,
            spec,
            status: JobStatus::Succeeded,
            created_at: now(),
            started_at: Some(now()),
            finished_at: Some(now()),
            error: None,
            outputs: Vec::new(),
            favourite: false,
            in_queue: false,
        }
    }

    pub(super) fn save_training(&mut self, changed: Training) {
        let known = self.trainings.list.iter().find(|known| known.id == changed.id);
        if changed.id == 0 {
            self.trainings.last_id += 1;
            self.keep_training(Training { id: self.trainings.last_id, ..changed });
        } else if let Some(known) = known {
            let (kept, stages) = (known.kept.clone(), known.stages.clone());
            self.keep_training(Training { kept, stages, ..changed });
        }
    }

    fn keep_training(&mut self, training: Training) {
        self.trainings.list.retain(|known| known.id != training.id);
        self.trainings.list.insert(0, training.clone());
        self.trainings.list.sort_unstable_by_key(|training| std::cmp::Reverse(training.id));
        self.send(Event::Training(training));
    }

    fn training(&self, id: TrainingId) -> Option<&Training> {
        self.trainings.list.iter().find(|training| training.id == id)
    }

    pub(super) fn delete_training(&mut self, id: TrainingId) {
        self.trainings.list.retain(|training| training.id != id);
        self.send(Event::TrainingRemoved(id));
        let of_training = |job: &Job| job.spec.training == Some(id);
        let jobs: Vec<Job> = self.jobs.iter().filter(|job| of_training(job)).cloned().collect();
        for job in jobs.iter().filter(|job| !job.status.is_finished()) {
            self.finish(job.id, JobStatus::Cancelled, None, Vec::new());
        }
        let jobs: Vec<JobId> = jobs.iter().map(|job| job.id).collect();
        self.trainings.done.retain(|run, _| !jobs.contains(run));
        self.delete(&jobs);
    }

    pub(super) fn keep_stage(&mut self, id: TrainingId, stage: Stage, preview: Option<&Path>) {
        let Some(mut training) = self.training(id).cloned() else { return };
        if training.kept.iter().any(|kept| kept.stage == stage) {
            return self.shop.notice(NoticeLevel::Info, "This one is already among your LoRAs.");
        }
        let name = match training.kept.is_empty() {
            true => training.name.clone(),
            false => format!("{} {}", training.name, stage.step),
        };
        let preview = preview.map(|preview| self.paths.library().join(preview));
        let file = self.shop.keep(&name, training.trigger.trim(), stage.step, preview);
        training.kept.push(Kept { stage, file });
        self.keep_training(training);
        self.shop.notice(NoticeLevel::Info, &format!("\"{name}\" is now among your LoRAs."));
    }

    /// The user deleted a LoRA, which can then be kept again.
    pub(super) fn forget_kept(&mut self, kind: AddonKind, file: &str) {
        let is_it = |kept: &Kept| kind == AddonKind::Lora && kept.file == file;
        let trainings = self.trainings.list.iter();
        let changed: Vec<Training> =
            trainings.filter(|training| training.kept.iter().any(is_it)).cloned().collect();
        for mut training in changed {
            training.kept.retain(|kept| !is_it(kept));
            self.keep_training(training);
        }
    }

    /// Whether [`Demo::tick_training`] plays this job. Test pictures are made like all others.
    pub(super) fn is_training_work(job: &Job) -> bool {
        job.spec.training.is_some() && job.spec.workflow != TEST
    }

    /// `ticks` have passed since the job began or went on.
    pub(super) fn tick_training(&mut self, job: &Job, ticks: u32) {
        let progress = |stage: &str, step, nodes| {
            let stage = stage.into();
            Event::Progress(Progress { job: job.id, stage, step, nodes })
        };
        if ticks == 1 {
            self.trainings.texts.clear();
            self.send(progress("Load image model", None, (0, 4)));
        }
        if ticks < LOAD {
            return;
        }
        if ticks == LOAD {
            self.send_vram(VRAM_LOADED);
        }
        if job.spec.workflow == TRAIN {
            let steps = number(job, "steps");
            let done = self.trainings.done.entry(job.id).or_default();
            if ticks > LOAD {
                *done = (*done + STEPS_PER_TICK).min(steps);
            }
            let done = *done;
            self.send(progress("Train", Some((done, steps)), (3, 4)));
            if done == steps {
                self.finish(job.id, JobStatus::Succeeded, None, Vec::new());
            }
            return;
        }
        let asked = entries(job);
        let (count, passed) = (asked.len() as u32, ticks - LOAD);
        if !passed.is_multiple_of(READ) {
            return;
        }
        let done = passed / READ;
        if let Some(entry) = done.checked_sub(1).and_then(|index| asked.get(index as usize)) {
            let subject = job.spec.training.and_then(|id| self.training(id));
            let text = describe(subject.map(|training| training.subject), &entry.file);
            self.trainings.texts.push(Entry { file: entry.file.clone(), text: text.into() });
        }
        self.send(progress("Describe pictures", Some((done, count)), (1, 2)));
        if done >= count {
            self.finish(job.id, JobStatus::Succeeded, None, Vec::new());
        }
    }

    /// Call when a job has ended, whatever became of it.
    pub(super) fn training_job_ended(&mut self, job: &Job) {
        let owner = job.spec.training.and_then(|id| self.training(id));
        let Some(mut training) = owner.cloned() else { return };
        if job.spec.workflow == DESCRIBE {
            let answers = std::mem::take(&mut self.trainings.texts);
            if training.take_texts(&entries(job), &answers) {
                self.keep_training(training);
            }
        } else if is_run(job) {
            let done = self.trainings.done.get(&job.id).copied().unwrap_or(0);
            training.stages.retain(|stage| stage.run != job.id);
            training.stages.extend(stages(job, done));
            training.stages.sort_unstable();
            self.keep_training(training.clone());
            if job.status == JobStatus::Succeeded {
                for spec in training.tests(job.id) {
                    self.enqueue(spec);
                }
            }
        }
    }

    /// The picture of a test job. `None` for all others.
    pub(super) fn paint_test(&self, job: &Job, side: u32) -> Option<RgbImage> {
        let training = self.training(job.spec.training?).cloned().unwrap_or_else(example);
        // Larger ones would hold up the demo.
        Some(test_picture(&training, job, side.min(PAINTED)))
    }
}

/// Someone or something in front of invented hills. `learned` from 0 to 1 leads from what is
/// `usual` to what is `wanted`.
fn portrait(
    subject: Subject,
    wanted: u32,
    usual: u32,
    learned: f32,
    place: u32,
    side: u32,
) -> RgbImage {
    let behind = scene(place, side, side, 0.0);
    let mix = |a: &Rgb<u8>, b: &Rgb<u8>, share: f32| {
        Rgb(std::array::from_fn(|i| {
            let (a, b) = (f32::from(a.0[i]), f32::from(b.0[i]));
            (a + (b - a) * share) as u8
        }))
    };
    if subject == Subject::Style {
        // Few flat colours, as on a poster.
        let flat = |c: u8| (c / 43).saturating_mul(51);
        return RgbImage::from_fn(side, side, |x, y| {
            let pixel = behind.get_pixel(x, y);
            mix(pixel, &Rgb(pixel.0.map(flat)), learned)
        });
    }
    let kind = (subject == Subject::Character).then_some(prepare::Kind::Character);
    let picture = |seed| Thing::new(kind, seed).picture(side, side, 0.0);
    // All people have the same shape, so their clothes can change little by little.
    let front = match kind {
        Some(_) => {
            let (from, to) = (picture(usual), picture(wanted));
            RgbImage::from_fn(side, side, |x, y| {
                mix(from.get_pixel(x, y), to.get_pixel(x, y), learned)
            })
        }
        None => picture(if learned < 0.4 { usual } else { wanted }),
    };
    let front = object::cut_out(&front);
    RgbImage::from_fn(side, side, |x, y| {
        let [r, g, b, a] = front.get_pixel(x, y).0;
        if a > 0 { Rgb([r, g, b]) } else { *behind.get_pixel(x, y) }
    })
}

fn describe(subject: Option<Subject>, file: &str) -> &'static str {
    let texts: &[&str] = match subject.unwrap_or_default() {
        Subject::Character => &SHOWN,
        Subject::Object => &[
            "standing in the grass, seen from the front, soft light",
            "in front of misty hills, evening light",
            "on the ground, seen from the side, a valley behind it",
            "outdoors in the morning, long shadows",
        ],
        Subject::Style => &[
            "misty hills under a low sun, a wide valley",
            "dark mountains in the evening, orange sky",
            "a pale morning above layered hills",
            "a lake between hills, a small sun, blue haze",
        ],
    };
    texts[hash(file) as usize % texts.len()]
}

/// Does the same with all items, on several cores.
fn at_once<T: Sync>(
    items: &[T],
    work: &(dyn Fn(&T) -> anyhow::Result<()> + Sync),
) -> anyhow::Result<()> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = items.iter().map(|item| scope.spawn(move || work(item))).collect();
        threads.into_iter().try_for_each(|thread| match thread.join() {
            Ok(result) => result,
            Err(_) => anyhow::bail!("a picture could not be painted"),
        })
    })
}
