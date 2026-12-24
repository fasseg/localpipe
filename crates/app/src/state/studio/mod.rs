//! The 3D page: from words or a picture to a model in a game engine, in six steps.
//!
//! What is on the page is found again in the jobs, because each one names the file it was made
//! from. So nothing is lost when the app closes, and every older model can be continued.

pub mod asset;
mod flow;
pub mod models;
pub mod prepare;
mod query;
pub mod shape;
pub mod skeleton;

use std::path::PathBuf;
use std::time::Instant;

use lp_core::JobId;
use lp_core::movement::Act;
use lp_viewport::{Camera, Guess, Side, View};

use super::create::{self, Create, Source};
use models::Models;
use prepare::{Kind, Prepare};
pub use query::{Blocked, ModelNext};
use shape::Shape;
use skeleton::{Posed, Skeleton};

/// Pictures offered for the first step.
pub const MAX_PICTURES: u32 = 4;
/// Pictures of the same description that are shown together.
pub const BATCH: usize = 8;
/// Height of the line of a folded step.
pub const STEP_HEIGHT: f32 = 44.0;
/// Below this, the shorter side of a picture has too little detail.
const SMALL_SIDE: u32 = 512;
const TINY_SIDE: u32 = 64;
/// Longer pictures are mostly empty around the object, or show more than one thing.
const LONG: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Step {
    #[default]
    Picture,
    CutOut,
    Model,
    Prepare,
    /// Only for characters.
    Skeleton,
    Export,
}

impl Step {
    pub const ALL: [Self; 6] =
        [Self::Picture, Self::CutOut, Self::Model, Self::Prepare, Self::Skeleton, Self::Export];
}

/// Where the first picture comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum From {
    #[default]
    Words,
    Picture,
}

/// What was found in a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub size: (u32, u32),
    /// Has a background that is really transparent.
    pub transparent: bool,
    /// Something visible reaches the edge of the picture.
    pub cut_off: bool,
    /// Nothing is visible.
    pub empty: bool,
}

/// Why a picture is not a good start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsuitable {
    Tiny,
    Small,
    Long,
}

impl Seen {
    pub fn problem(&self) -> Option<Unsuitable> {
        let (short, long) = (self.size.0.min(self.size.1), self.size.0.max(self.size.1));
        match short {
            ..TINY_SIDE => Some(Unsuitable::Tiny),
            _ if long as f32 > short as f32 * LONG => Some(Unsuitable::Long),
            ..SMALL_SIDE => Some(Unsuitable::Small),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Pending,
    Known(Seen),
    /// The file is gone or damaged.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// Relative to the library.
    pub path: String,
    pub look: Look,
}

impl Input {
    fn new(path: String) -> Self {
        Self { path, look: Look::Pending }
    }

    pub fn seen(&self) -> Option<Seen> {
        match self.look {
            Look::Known(seen) => Some(seen),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Unfolds a step.
    Show(Step),
    /// Clears the page for another object.
    New,
    /// Puts a cut-out or model on the page, with everything that led to it.
    Open(JobId),
    /// The main button of the open step.
    Next,

    Kind(Kind),
    From(From),
    Words(create::Message),
    CancelPictures,
    /// Takes the picture of an earlier job.
    Pick(JobId),
    PickFile,
    ImportPath,
    Import(PathBuf),
    Imported(Result<(String, Source), String>),
    Inspected(String, Option<Seen>),
    /// Hides a failed job and shows what was there before.
    Dismiss(JobId),

    Shape(shape::Message),
    AnotherShape,
    AnotherTexture,
    /// Makes a draft with the seeds of a model that needed too much memory.
    DraftInstead(JobId),
    Prepare(prepare::Message),

    Skeleton(skeleton::Message),
    /// Where the joints of this model are.
    Guessed(PathBuf, Option<Guess>),
    /// Goes back from the finished character to its joints.
    MoveJoints,
    /// Shows the poses, or the movements of a kind.
    Acts(Option<&'static str>),
    Act(Act),
    /// Time for the next picture of something that moves.
    Frame(Instant),
    /// Whether the skeleton is exported too.
    WithSkeleton(bool),

    Camera(Camera),
    From3d(Side),
    Fit,
    View(View),
    ModelLoaded(PathBuf, Result<lp_viewport::Model, String>),
    /// Tries again to load the model on the stage.
    Reload,
}

pub struct Studio {
    pub step: Step,
    pub from: From,
    pub kind: Kind,
    /// The description in the first step.
    pub words: Create,
    /// The newest pictures belong together with this one.
    batch: Option<JobId>,
    /// What the object is called: its description or the name of its file.
    pub title: String,
    prompt: Option<String>,

    pub importing: bool,
    pub picture: Option<Input>,
    /// The picture that the model is made from.
    pub cut_out: Option<Input>,
    /// The version that the later steps work with.
    pub model: Option<JobId>,
    pub ready: Option<JobId>,
    /// The prepared version with a skeleton.
    pub rigged: Option<JobId>,
    /// The version on the stage.
    pub shown: Option<JobId>,
    /// Shows new results as soon as they are finished, until the user looks at something else.
    follow: bool,
    /// Leads on after the cut-out. Off while an older object is opened.
    lead: bool,
    /// A job was sent for this step, but the backend has not confirmed it yet.
    starting: Option<Step>,
    dismissed: Option<JobId>,

    pub shape: Shape,
    pub prepare: Prepare,
    pub skeleton: Skeleton,
    /// The joints of this model are being looked for.
    guessing: Option<PathBuf>,
    posed: Option<Posed>,
    /// The kind of movements that is listed below a character. `None` lists the poses.
    pub acts: Option<&'static str>,
    pub with_skeleton: bool,

    pub camera: Camera,
    pub view: View,
    pub models: Models,
    /// Stays on the stage while the next version of the same object is loading.
    last_drawn: Option<PathBuf>,
}

impl Default for Studio {
    fn default() -> Self {
        let kind = Kind::default();
        let words = Create {
            images: MAX_PICTURES,
            preset: Some(kind.preset().into()),
            ..Create::default()
        };
        Self {
            step: Step::default(),
            from: From::default(),
            kind,
            words,
            batch: None,
            title: String::new(),
            prompt: None,
            importing: false,
            picture: None,
            cut_out: None,
            model: None,
            ready: None,
            rigged: None,
            shown: None,
            follow: true,
            lead: false,
            starting: None,
            dismissed: None,
            shape: Shape::default(),
            prepare: Prepare::default(),
            skeleton: Skeleton::default(),
            guessing: None,
            posed: None,
            acts: None,
            with_skeleton: true,
            camera: Camera::default(),
            view: View::default(),
            models: Models::default(),
            last_drawn: None,
        }
    }
}

impl Studio {
    /// Forgets the object, but not how the user likes to work.
    fn clear(&mut self) {
        let old = std::mem::take(self);
        (self.words.images, self.words.chosen) = (old.words.images, old.words.chosen);
        self.models = old.models;
        self.view = View { level: 0, ..old.view };
        self.acts = old.acts;
        self.skeleton = Skeleton::default().like(&old.skeleton);
        self.set_kind(old.kind);
    }

    /// Starts again with another picture. The description and its other pictures stay.
    fn begin(&mut self, path: String, title: String, prompt: Option<String>) {
        (self.title, self.prompt) = (title, prompt);
        self.picture = Some(Input::new(path));
        (self.cut_out, self.model, self.shown) = (None, None, None);
        (self.ready, self.rigged, self.with_skeleton) = (None, None, true);
        (self.dismissed, self.starting) = (None, None);
        (self.follow, self.lead) = (true, true);
        self.shape = Shape { advanced: self.shape.advanced, ..Shape::default() };
        self.prepare = Prepare::usual(self.kind, &self.title);
        self.skeleton = Skeleton::default().like(&self.skeleton);
        self.look_afresh();
        self.step = Step::CutOut;
    }

    /// For another object.
    fn look_afresh(&mut self) {
        self.camera = Camera::default();
        self.view.level = 0;
        self.last_drawn = None;
    }

    fn set_kind(&mut self, kind: Kind) {
        self.kind = kind;
        self.words.preset = Some(kind.preset().into());
    }
}
