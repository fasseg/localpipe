//! Making a LoRA from the user's own pictures: what is trained, with which settings, and the jobs
//! for it. Trained is Z-Image, and the result is used with Z-Image-Turbo.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Job, JobId, JobSpec, LoraUse, ParamValue};

pub type TrainingId = i64;

/// Workflow that writes a description for every picture.
pub const DESCRIBE: &str = "describe_pictures";
/// Workflow that trains. One job of it is one run, which can be paused and continued.
pub const TRAIN: &str = "train_lora";
/// Models that each of the two needs, by their id in the catalogue.
pub const DESCRIBE_MODELS: [&str; 1] = ["qwen3-vl-8b-int8"];
pub const TRAIN_MODELS: [&str; 2] = ["z-image-base-int8", "z-image-turbo-int8"];
/// The answers of a [`DESCRIBE`] job, in the folder of its run: a list of [`Entry`].
pub const TEXTS_FILE: &str = "texts.json";
/// Workflow of the test pictures.
pub const TEST: &str = "text_to_image";
/// Folder below `models/loras` that leads to the stages of all trainings. The point keeps them out
/// of the list of LoRAs.
pub const STAGES_FOLDER: &str = ".trainings";

/// Fewer teach the model hardly anything but these very pictures.
pub const FEWEST_PICTURES: usize = 5;
/// From here on it usually becomes good.
pub const GOOD_PICTURES: usize = 10;
pub const MOST_PICTURES: usize = 100;
pub const SIZES: [u32; 3] = [512, 768, 1024];
pub const STEPS: std::ops::RangeInclusive<u32> = 100..=3000;
pub const RANKS: [u32; 4] = [8, 16, 32, 64];
/// Stages that a run saves, spread evenly.
const STAGES: u32 = 6;
/// Learned with this much noise on average, see `noise_level` in the node.
const SHIFT: f64 = 2.0;
const TEST_SIZE: i64 = 1024;
const TEST_STEPS: i64 = 8;

/// What the LoRA is about. It decides what the descriptions leave out: what is always the same
/// belongs to the trigger word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    #[default]
    Character,
    Object,
    Style,
}

impl Subject {
    pub const ALL: [Self; 3] = [Self::Character, Self::Object, Self::Style];

    /// The value of the workflow's parameter `subject`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Character => "character",
            Self::Object => "object",
            Self::Style => "style",
        }
    }

    /// What to try a new LoRA with: scenes that are hardly ever among the pictures.
    pub fn usual_prompts(self, trigger: &str) -> Vec<String> {
        let scenes = match self {
            Self::Character => ["reading a book in a cafe", "standing on a mountain in the rain"],
            Self::Object => ["on a wooden table in a kitchen", "in the grass, evening light"],
            Self::Style => {
                ["a lighthouse on a cliff above the sea", "an old man repairing a bicycle"]
            }
        };
        scenes.map(|scene| join(trigger, scene)).into()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrainingPicture {
    /// Relative to the library. A copy among its inputs, so that it stays when the user deletes the
    /// original.
    pub file: String,
    /// What it shows, without the trigger word.
    #[serde(default)]
    pub text: String,
    /// Width and height in pixels.
    pub size: (u32, u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrainingSettings {
    /// Every picture is scaled to about `size` x `size` pixels and keeps its shape.
    pub size: u32,
    pub steps: u32,
    pub rank: u32,
    pub learning_rate: f64,
    pub seed: u32,
}

impl TrainingSettings {
    /// About a quarter of an hour. Good for most things.
    pub const NORMAL: Self = Self { size: 512, steps: 600, rank: 16, learning_rate: 4e-4, seed: 1 };
    /// About three quarters of an hour. Finer detail.
    pub const THOROUGH: Self = Self { size: 768, steps: 900, ..Self::NORMAL };

    /// Values that the workflow accepts.
    pub fn sanitized(self) -> Self {
        let nearest = |values: &[u32], value: u32| {
            values.iter().copied().min_by_key(|known| known.abs_diff(value)).unwrap_or(value)
        };
        let rate = if self.learning_rate.is_finite() { self.learning_rate } else { 4e-4 };
        Self {
            size: nearest(&SIZES, self.size),
            steps: self.steps.clamp(*STEPS.start(), *STEPS.end()),
            rank: nearest(&RANKS, self.rank),
            learning_rate: rate.clamp(1e-5, 2e-3),
            seed: self.seed,
        }
    }

    /// Steps between two stages.
    pub fn save_every(&self) -> u32 {
        self.steps.div_ceil(STAGES).max(1)
    }

    /// How long one step takes, measured on a Radeon RX 7800 XT.
    pub fn seconds_per_step(&self) -> f32 {
        match self.size {
            ..=512 => 1.3,
            ..=768 => 2.9,
            _ => 5.7,
        }
    }

    pub fn seconds(&self) -> f32 {
        self.seconds_per_step() * self.steps as f32
    }
}

impl Default for TrainingSettings {
    fn default() -> Self {
        Self::NORMAL
    }
}

/// A LoRA that was saved on the way of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Stage {
    /// The job that made it.
    pub run: JobId,
    pub step: u32,
}

impl Stage {
    /// Name of the file in the folder of its run. The node in `python/nodes` uses the same.
    pub fn file_name(self) -> String {
        format!("step_{:05}.safetensors", self.step)
    }

    /// The step of a file, if it is a stage.
    pub fn step_of(file_name: &str) -> Option<u32> {
        let step = file_name.strip_prefix("step_")?.strip_suffix(".safetensors")?;
        (step.len() == 5).then(|| step.parse().ok()).flatten()
    }

    /// As in [`LoraUse::file`].
    pub fn lora_file(self, training: TrainingId) -> String {
        format!("{STAGES_FOLDER}/{training}/{}/{}", run_folder(self.run), self.file_name())
    }
}

/// Folder of a job of the workflows [`DESCRIBE`] and [`TRAIN`], below that of its training.
pub fn run_folder(run: JobId) -> String {
    format!("run-{run}")
}

/// A stage that the user took over into their LoRAs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub stage: Stage,
    /// As in [`LoraUse::file`].
    pub file: String,
}

/// Why a training cannot start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unready {
    /// How many are missing.
    Pictures(usize),
    /// How many have no description.
    Texts(usize),
    Trigger,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Training {
    /// 0 until it is saved for the first time.
    #[serde(default)]
    pub id: TrainingId,
    pub name: String,
    #[serde(default)]
    pub subject: Subject,
    /// A made-up word, which can be followed by what it is: "jaxel, a young man".
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub pictures: Vec<TrainingPicture>,
    #[serde(default)]
    pub settings: TrainingSettings,
    /// What the test pictures show. Empty means the usual ones.
    #[serde(default)]
    pub prompts: Vec<String>,
    #[serde(default)]
    pub kept: Vec<Kept>,
    /// What is on disk now, by run and step.
    #[serde(skip)]
    pub stages: Vec<Stage>,
}

/// One picture as the nodes get it.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    /// Relative to the library.
    pub file: String,
    pub text: String,
}

impl Training {
    pub fn new(name: String) -> Self {
        Self {
            id: 0,
            name,
            subject: Subject::default(),
            trigger: String::new(),
            pictures: vec![],
            settings: TrainingSettings::default(),
            prompts: vec![],
            kept: vec![],
            stages: vec![],
        }
    }

    pub fn unready(&self) -> Option<Unready> {
        let without_text = self.pictures.iter().filter(|p| p.text.trim().is_empty()).count();
        if self.pictures.len() < FEWEST_PICTURES {
            Some(Unready::Pictures(FEWEST_PICTURES - self.pictures.len()))
        } else if self.trigger.trim().is_empty() {
            Some(Unready::Trigger)
        } else if without_text > 0 {
            Some(Unready::Texts(without_text))
        } else {
            None
        }
    }

    /// The description that the model learns a picture with.
    pub fn full_text(&self, picture: &TrainingPicture) -> String {
        join(&self.trigger, &picture.text)
    }

    pub fn test_prompts(&self) -> Vec<String> {
        let own = self.prompts.iter().map(|prompt| prompt.trim().to_owned());
        let own: Vec<String> = own.filter(|prompt| !prompt.is_empty()).collect();
        if own.is_empty() { self.subject.usual_prompts(&self.trigger) } else { own }
    }

    fn spec(&self, workflow: &str, params: Vec<(&str, ParamValue)>) -> JobSpec {
        let params: BTreeMap<_, _> =
            params.into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
        JobSpec {
            workflow: workflow.into(),
            title: self.name.clone(),
            params,
            loras: vec![],
            low_memory: false,
            written_prompt: None,
            preset: None,
            agent: None,
            training: Some(self.id),
        }
    }

    /// Writes descriptions for the pictures that have none, or for `all`.
    pub fn describe(&self, all: bool) -> Option<JobSpec> {
        let wanted = self.pictures.iter().filter(|p| all || p.text.trim().is_empty());
        let entries: Vec<Entry> =
            wanted.map(|p| Entry { file: p.file.clone(), text: p.text.clone() }).collect();
        if entries.is_empty() {
            return None;
        }
        Some(self.spec(
            DESCRIBE,
            vec![
                ("pictures", ParamValue::Text(serde_json::to_string(&entries).ok()?)),
                ("subject", ParamValue::Text(self.subject.id().into())),
            ],
        ))
    }

    /// Takes over the answers of a [`describe`](Self::describe) job. What the user wrote in the
    /// meantime stays. `asked` is what the job began with.
    pub fn take_texts(&mut self, asked: &[Entry], answers: &[Entry]) -> bool {
        let mut changed = false;
        for answer in answers.iter().filter(|answer| !answer.text.trim().is_empty()) {
            let before = asked.iter().find(|entry| entry.file == answer.file);
            let same = |p: &&mut TrainingPicture| {
                p.file == answer.file && before.is_some_and(|before| before.text == p.text)
            };
            if let Some(picture) = self.pictures.iter_mut().find(same) {
                picture.text = answer.text.trim().to_owned();
                changed = true;
            }
        }
        changed
    }

    /// A new run with the settings and pictures of now. `None` while something is missing.
    pub fn train(&self) -> Option<JobSpec> {
        if self.unready().is_some() {
            return None;
        }
        let entry = |p: &TrainingPicture| Entry { file: p.file.clone(), text: self.full_text(p) };
        let entries: Vec<Entry> = self.pictures.iter().map(entry).collect();
        let settings = self.settings.clone().sanitized();
        let number = |value: u32| ParamValue::Int(value.into());
        Some(self.spec(
            TRAIN,
            vec![
                ("pictures", ParamValue::Text(serde_json::to_string(&entries).ok()?)),
                ("size", number(settings.size)),
                ("steps", number(settings.steps)),
                ("save_every", number(settings.save_every())),
                ("rank", number(settings.rank)),
                ("learning_rate", ParamValue::Float(settings.learning_rate)),
                ("shift", ParamValue::Float(SHIFT)),
                ("seed", number(settings.seed)),
            ],
        ))
    }

    /// Test pictures that show what each stage of a run has learned: the last one first, because it
    /// is usually wanted, and at the end the same pictures without the LoRA.
    pub fn tests(&self, run: JobId) -> Vec<JobSpec> {
        let mut stages: Vec<Stage> =
            self.stages.iter().copied().filter(|stage| stage.run == run).collect();
        stages.sort_unstable_by_key(|stage| std::cmp::Reverse(stage.step));
        let versions = stages.into_iter().map(Some).chain([None]);
        versions.flat_map(|stage| self.test(stage)).collect()
    }

    /// One picture for every test prompt. The seeds are always the same, so that only the LoRA
    /// makes the difference.
    pub fn test(&self, stage: Option<Stage>) -> Vec<JobSpec> {
        let prompts = self.test_prompts().into_iter().enumerate();
        prompts
            .map(|(index, prompt)| {
                let seed = i64::from(self.settings.seed) + index as i64;
                let lora = |stage: Stage| LoraUse { file: stage.lora_file(self.id), strength: 1.0 };
                let params = vec![
                    ("prompt", ParamValue::Text(prompt)),
                    ("width", ParamValue::Int(TEST_SIZE)),
                    ("height", ParamValue::Int(TEST_SIZE)),
                    ("batch", ParamValue::Int(1)),
                    ("steps", ParamValue::Int(TEST_STEPS)),
                    ("seed", ParamValue::Int(seed)),
                ];
                JobSpec { loras: stage.map(lora).into_iter().collect(), ..self.spec(TEST, params) }
            })
            .collect()
    }
}

/// Whether a job is a run of a training. A stopped one is paused, not lost.
pub fn is_run(job: &Job) -> bool {
    job.spec.training.is_some() && job.spec.workflow == TRAIN
}

/// Puts the trigger word before a text that does not have it yet.
fn join(trigger: &str, text: &str) -> String {
    let (trigger, text) = (trigger.trim().trim_end_matches(','), text.trim());
    let has_it = text.to_lowercase().contains(&trigger.to_lowercase());
    match (trigger, text) {
        ("", text) => text.into(),
        (trigger, "") => trigger.into(),
        (_, text) if has_it => text.into(),
        (trigger, text) => format!("{trigger}, {text}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn training(pictures: usize) -> Training {
        let picture = |i| TrainingPicture {
            file: format!("inputs/{i}.png"),
            text: format!("a man, picture {i}"),
            size: (1024, 1024),
        };
        Training {
            id: 3,
            trigger: "jaxel".into(),
            pictures: (0..pictures).map(picture).collect(),
            ..Training::new("Jaxel".into())
        }
    }

    fn text<'a>(spec: &'a JobSpec, name: &str) -> &'a str {
        match &spec.params[name] {
            ParamValue::Text(text) => text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_trigger_word_is_added_once() {
        let mut training = training(1);
        assert_eq!(training.full_text(&training.pictures[0]), "jaxel, a man, picture 0");
        training.pictures[0].text = "Jaxel in the rain".into();
        assert_eq!(training.full_text(&training.pictures[0]), "Jaxel in the rain");
        training.trigger = " jaxel, ".into();
        training.pictures[0].text = "in the rain".into();
        assert_eq!(training.full_text(&training.pictures[0]), "jaxel, in the rain");
        for subject in Subject::ALL {
            let prompts = subject.usual_prompts("jaxel");
            assert!(prompts.iter().all(|prompt| prompt.starts_with("jaxel, ")), "{prompts:?}");
        }
    }

    #[test]
    fn a_run_needs_pictures_a_trigger_word_and_descriptions() {
        assert_eq!(training(2).unready(), Some(Unready::Pictures(3)));
        let mut training = training(6);
        training.pictures[4].text = " ".into();
        assert_eq!((training.unready(), training.train()), (Some(Unready::Texts(1)), None));
        training.trigger.clear();
        assert_eq!(training.unready(), Some(Unready::Trigger));
    }

    #[test]
    fn a_run_holds_everything_it_was_started_with() {
        let training = training(6);
        let spec = training.train().unwrap();
        assert_eq!((spec.workflow.as_str(), spec.training), (TRAIN, Some(3)));
        let entries: Vec<Entry> = serde_json::from_str(text(&spec, "pictures")).unwrap();
        assert_eq!(entries.len(), 6);
        assert_eq!(entries[1].text, "jaxel, a man, picture 1");
        assert_eq!(spec.params["steps"], ParamValue::Int(600));
        assert_eq!(spec.params["save_every"], ParamValue::Int(100));
        assert_eq!(spec.params["learning_rate"], ParamValue::Float(4e-4));
    }

    #[test]
    fn settings_stay_in_their_range() {
        let wild =
            TrainingSettings { size: 700, steps: 1, rank: 1000, learning_rate: f64::NAN, seed: 0 };
        let expected =
            TrainingSettings { size: 768, steps: 100, rank: 64, learning_rate: 4e-4, seed: 0 };
        assert_eq!(wild.sanitized(), expected);
        for good in [TrainingSettings::NORMAL, TrainingSettings::THOROUGH] {
            assert_eq!(good.clone().sanitized(), good);
            assert!(good.steps.is_multiple_of(good.save_every()));
        }
    }

    #[test]
    fn descriptions_never_replace_what_the_user_wrote_meanwhile() {
        let mut training = training(3);
        training.pictures.iter_mut().for_each(|picture| picture.text.clear());
        let spec = training.describe(false).unwrap();
        let asked: Vec<Entry> = serde_json::from_str(text(&spec, "pictures")).unwrap();
        training.pictures[1].text = "my own".into();
        let answer =
            |i: usize| Entry { file: format!("inputs/{i}.png"), text: format!(" new {i}\n") };
        let empty = Entry { file: "inputs/2.png".into(), text: String::new() };
        assert!(training.take_texts(&asked, &[answer(0), answer(1), empty, answer(9)]));
        let texts: Vec<&str> = training.pictures.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["new 0", "my own", ""]);
        let left = training.describe(false).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Entry>>(text(&left, "pictures")).unwrap().len(), 1);
        assert!(training.describe(true).is_some());
    }

    #[test]
    fn test_pictures_differ_only_in_the_lora() {
        let mut training = training(6);
        training.stages = vec![
            Stage { run: 8, step: 100 },
            Stage { run: 9, step: 100 },
            Stage { run: 9, step: 200 },
        ];
        let specs = training.tests(9);
        assert_eq!(specs.len(), 3 * 2);
        assert_eq!(specs[0].loras[0].file, ".trainings/3/run-9/step_00200.safetensors");
        assert_eq!(specs[2].loras[0].file, ".trainings/3/run-9/step_00100.safetensors");
        assert!(specs[4].loras.is_empty());
        assert_eq!(specs[0].params, specs[4].params);
        assert_ne!(specs[0].params["seed"], specs[1].params["seed"]);
    }

    #[test]
    fn stages_are_recognised_by_their_name() {
        let stage = Stage { run: 9, step: 150 };
        assert_eq!(Stage::step_of(&stage.file_name()), Some(150));
        for other in ["state.pt", "step_1.safetensors", "step_00100.safetensors.part"] {
            assert_eq!(Stage::step_of(other), None);
        }
    }
}
