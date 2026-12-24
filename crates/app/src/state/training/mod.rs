//! Making a LoRA from the user's own pictures: all trainings, and the one that is open with what
//! the user has changed in it.
//!
//! The backend keeps the trainings. What it adds by itself are the descriptions that a job wrote,
//! the stages of the runs, and which of them were kept. Everything else comes from the user.

mod flow;
mod import;
mod query;

use std::collections::{HashMap, HashSet};

use iced::widget::text_editor;
use lp_core::training::{Kept, Stage, Subject, TrainingSettings};
use lp_core::{JobId, Training, TrainingId};

pub use import::{Found, Import};
pub use query::{
    Blocked, Main, Row, Standing, prompt_of, summary, test_size, title, trained_with, version_name,
};

/// More rows of test pictures would take longer to make than most trainings.
pub const MOST_PROMPTS: usize = 4;
pub const RATES: [f64; 8] = [5e-5, 1e-4, 2e-4, 3e-4, 4e-4, 6e-4, 8e-4, 1e-3];
/// Pictures with a shorter side than this are marked.
pub const SMALL: u32 = 512;
const NAME_LENGTH: usize = 60;
const FIRST_NAME: &str = "My LoRA";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Pictures,
    Texts,
    Train,
    Compare,
}

impl Step {
    pub const ALL: [Self; 4] = [Self::Pictures, Self::Texts, Self::Train, Self::Compare];
}

#[derive(Debug, Clone)]
pub enum Message {
    New,
    Open(TrainingId),
    /// Back to the list.
    Close,
    Show(Step),
    /// The main button of the open step.
    Next,
    Name(String),

    PickFiles,
    Import(Vec<std::path::PathBuf>),
    /// Some of the files were read. The number says for which visit of a training.
    Imported(u64, Vec<Result<Found, String>>),
    /// Uses pictures of the library for this training, or for a new one.
    Take(Option<TrainingId>, Vec<JobId>),
    RemovePicture(String),
    CloseReport,

    Subject(Subject),
    Trigger(String),
    Text(String, text_editor::Action),

    Settings(TrainingSettings),
    Seed(String),
    ToggleAdvanced,
    /// Begins a new run, even if there is one that could go on.
    Start,
    Pause(JobId),
    GoOn(JobId),

    /// Compares the stages of this run.
    Run(JobId),
    TogglePrompts,
    Prompt(usize, String),
    AddPrompt,
    RemovePrompt(usize),
    UsualPrompts,
    /// Makes the test pictures that are missing.
    Test,
    /// Shows a test picture large, or all of them.
    Large(Option<JobId>),
    Compare(JobId),
    Keep(Stage),
    /// Leads to the Create page with a LoRA that was kept.
    Use(Stage),

    /// Time has passed since this change.
    Save(u64),
}

#[derive(Default)]
pub struct Trainings {
    /// As the backend knows them, newest first.
    pub list: Vec<Training>,
    pub open: Option<Open>,
    /// Ended while the user was not looking at them.
    pub news: HashSet<TrainingId>,
    paces: HashMap<JobId, Pace>,
    /// Closed before its id was known, with changes that are not saved yet.
    left: Option<Training>,
    /// Counts visits and changes, to recognise answers and timers that are outdated.
    count: u64,
}

impl Trainings {
    fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    pub fn get(&self, id: TrainingId) -> Option<&Training> {
        self.list.iter().find(|training| training.id == id)
    }

    fn put(&mut self, training: Training) {
        match self.list.iter_mut().find(|known| known.id == training.id) {
            Some(known) => *known = training,
            None => {
                self.list.push(training);
                self.list.sort_unstable_by_key(|training| std::cmp::Reverse(training.id));
            }
        }
    }

    fn free_name(&self) -> String {
        let names = (2..).map(|number| format!("{FIRST_NAME} {number}"));
        let mut names = std::iter::once(FIRST_NAME.to_owned()).chain(names);
        let is_free = |name: &String| !self.list.iter().any(|training| training.name == *name);
        names.find(is_free).unwrap_or_default()
    }

    /// Something was refused, so nothing that was asked for is on its way any more.
    pub(super) fn refused(&mut self) {
        if let Some(open) = &mut self.open {
            (open.keeping, open.creating) = (None, false);
        }
    }
}

/// How fast a run is.
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// Step and time when it was started or continued.
    from: (u32, i64),
    at: (u32, i64),
    /// Not paused since.
    lasts: bool,
}

impl Pace {
    /// `None` until enough is known.
    fn seconds_per_step(&self) -> Option<f32> {
        let (steps, seconds) = (self.at.0.saturating_sub(self.from.0), self.at.1 - self.from.1);
        (steps >= 5 && seconds >= 5).then(|| seconds as f32 / steps as f32)
    }
}

/// The training on the page.
pub struct Open {
    /// What the user sees, including changes that are not saved yet.
    pub now: Training,
    /// What was sent to the backend last.
    saved: Training,
    /// The descriptions as the backend had them last, by the file of their picture.
    known: HashMap<String, String>,
    /// It was sent for the first time, and its id has not arrived yet.
    creating: bool,
    visit: u64,
    /// The latest change that waits to be saved.
    change: u64,
    pub step: Step,
    /// One editor for each picture, by its file.
    pub texts: HashMap<String, text_editor::Content>,
    pub import: Import,
    pub seed: String,
    pub advanced: bool,
    /// The run whose stages are compared. `None` is the newest one.
    run: Option<JobId>,
    pub prompts_open: bool,
    /// The test picture that is shown large.
    pub large: Option<JobId>,
    /// On its way to the LoRAs.
    pub keeping: Option<Stage>,
}

fn texts_of(training: &Training) -> HashMap<String, String> {
    training.pictures.iter().map(|p| (p.file.clone(), p.text.clone())).collect()
}

impl Open {
    fn new(training: Training, step: Step, visit: u64) -> Self {
        let editor = |text: &str| text_editor::Content::with_text(text);
        Self {
            known: texts_of(&training),
            texts: training.pictures.iter().map(|p| (p.file.clone(), editor(&p.text))).collect(),
            seed: training.settings.seed.to_string(),
            saved: training.clone(),
            now: training,
            creating: false,
            visit,
            change: 0,
            step,
            import: Import::default(),
            advanced: false,
            run: None,
            prompts_open: false,
            large: None,
            keeping: None,
        }
    }

    /// What the backend should know, which is never without a name.
    fn wanted(&self) -> Training {
        let name = match self.now.name.trim() {
            "" => self.saved.name.clone(),
            name => name.to_owned(),
        };
        Training { name, ..self.now.clone() }
    }

    fn has_changes(&self) -> bool {
        let of_user = |t: &Training| Training { kept: vec![], stages: vec![], ..t.clone() };
        of_user(&self.wanted()) != of_user(&self.saved)
    }

    /// Takes over what only the backend knows. What the user has changed in the meantime stays,
    /// even if the change has not reached the backend yet.
    fn hear(&mut self, new: &Training) {
        for picture in &mut self.now.pictures {
            let text = |of: &Training| {
                of.pictures.iter().find(|p| p.file == picture.file).map(|p| p.text.clone())
            };
            let Some(news) = text(new) else { continue };
            let untouched = self.known.get(&picture.file) == Some(&picture.text)
                && text(&self.saved).as_ref() == Some(&picture.text);
            if !untouched || news == picture.text {
                continue;
            }
            self.texts.insert(picture.file.clone(), text_editor::Content::with_text(&news));
            let saved = self.saved.pictures.iter_mut().find(|p| p.file == picture.file);
            if let Some(saved) = saved {
                saved.text.clone_from(&news);
            }
            picture.text = news;
        }
        self.known = texts_of(new);
        for own in [&mut self.now, &mut self.saved] {
            (own.id, own.kept, own.stages) = (new.id, new.kept.clone(), new.stages.clone());
        }
        self.creating = false;
        if self.keeping.is_some_and(|stage| self.kept(stage).is_some()) {
            self.keeping = None;
        }
    }

    fn kept(&self, stage: Stage) -> Option<&Kept> {
        self.now.kept.iter().find(|kept| kept.stage == stage)
    }

    fn write(&mut self, file: &str, action: text_editor::Action) {
        let picture = self.now.pictures.iter_mut().find(|picture| picture.file == file);
        if let (Some(editor), Some(picture)) = (self.texts.get_mut(file), picture) {
            editor.perform(action);
            picture.text = editor.text().trim().to_owned();
        }
    }

    /// The test prompts as fields. As long as the user has written none, these are the usual ones.
    pub fn prompts(&self) -> Vec<String> {
        if self.now.prompts.is_empty() {
            self.now.subject.usual_prompts(&self.now.trigger)
        } else {
            self.now.prompts.clone()
        }
    }
}

/// One line without anything that a title or a prompt cannot hold.
fn one_line(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(NAME_LENGTH).collect()
}
